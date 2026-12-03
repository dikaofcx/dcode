use anyhow::Result;
use async_trait::async_trait;
use clap::{CommandFactory, Parser, Subcommand};
use dcode_agent::{goal_path, Agent, SlashOutcome};
use dcode_client::{transport_from_config, ApiProtocol};
use dcode_core::{AgentEvent, Approval, Approver, Config};
use dcode_tools::ToolRegistry;
use sha2::{Digest, Sha256};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcCommand, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

// Piping into `head` must not panic on a closed stdout.
macro_rules! print {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = write!(std::io::stdout(), $($arg)*);
    }};
}
macro_rules! println {
    () => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout());
    }};
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

#[derive(Parser, Debug)]
#[command(
    name = "dcode",
    version,
    about = "dcode — coding agent by dikaofcx (t.me/dikaacode)"
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,

    /// Prompt to run. Omit for the interactive REPL.
    prompt: Vec<String>,

    #[arg(long, global = true, env = "DCODE_MODEL")]
    model: Option<String>,

    #[arg(long, global = true, env = "DCODE_BASE_URL")]
    base_url: Option<String>,

    #[arg(long, global = true)]
    api_key: Option<String>,

    /// Force the classic line REPL instead of the full-screen TUI.
    #[arg(long, global = true)]
    repl: bool,

    /// Skip approval prompts.
    #[arg(long, global = true)]
    yes: bool,

    /// Deny a tool by name. Repeatable.
    #[arg(long, global = true)]
    deny: Vec<String>,

    #[arg(long, global = true, default_value_t = 20)]
    max_steps: usize,

    #[arg(long, global = true, default_value_t = 200_000)]
    max_chars: usize,

    /// API wire protocol: openai, anthropic, google, or ollama.
    #[arg(long, global = true, env = "DCODE_PROTOCOL")]
    protocol: Option<String>,

    /// Plan first: ask the model for a plan before executing tools.
    #[arg(long, global = true)]
    plan: bool,

    /// Run commands inside bubblewrap with no network and workspace-only writes.
    #[arg(long, global = true)]
    sandbox: bool,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Full-screen terminal UI.
    Tui,
    /// List models from dcode provider config.
    Models,
    /// Show resolved dcode settings (no secrets).
    Config,
    /// Run scripted evaluation cases.
    Harness {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Run only cases whose name contains this text. Repeatable.
        #[arg(long)]
        filter: Vec<String>,
        /// Parallel workers.
        #[arg(long, default_value_t = 4)]
        jobs: usize,
        /// Retry failed cases N times.
        #[arg(long, default_value_t = 0)]
        retries: usize,
        /// Show only failures.
        #[arg(long)]
        only_failed: bool,
        /// Compare against a previous JSON report.
        #[arg(long)]
        baseline: Option<PathBuf>,
    },
    /// Benchmark startup RSS and time-to-first-prompt (native Rust).
    Bench {
        #[arg(long, default_value_t = 5)]
        sessions: usize,
        #[arg(long, default_value_t = 10)]
        runs: usize,
    },
    /// Local-only session usage summary (no network).
    Telemetry,
    /// Check toolchain, sandbox, browser, LSP and session health.
    Doctor,
    /// List LSP code actions for a position.
    Actions {
        path: String,
        line: u64,
        character: u64,
    },
    /// Rename a symbol through LSP and apply the returned workspace edit.
    Rename {
        path: String,
        line: u64,
        character: u64,
        new_name: String,
    },
    /// Apply a preferred LSP code action at a position.
    Fix {
        path: String,
        line: u64,
        character: u64,
        #[arg(long)]
        title: Option<String>,
    },
    /// Format a file through LSP and apply the edits.
    Fmt { path: String },
    /// Search workspace symbols through a configured LSP server.
    Symbols {
        query: String,
        #[arg(long)]
        server: Option<String>,
    },
    /// Build or refresh the workspace search index.
    Index {
        /// Print stats as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Bootstrap .dcode config, memory, skills and AGENTS.md.
    Init {
        /// Overwrite existing files.
        #[arg(long)]
        force: bool,
    },
    /// Print shell completions.
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Check or install the latest GitHub release.
    Update {
        /// Only check, do not download.
        #[arg(long)]
        check: bool,
        /// Reinstall even when the version is current.
        #[arg(long)]
        force: bool,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
        /// Target a specific tag instead of latest.
        #[arg(long)]
        tag: Option<String>,
    },
    /// Run prompts from a file in a non-interactive batch.
    Run {
        /// One prompt per line; blank lines and # comments are skipped.
        file: PathBuf,
        /// Write a JSON report here instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Stop at the first failure.
        #[arg(long)]
        stop_on_error: bool,
        /// Share and persist one session; optionally resume an ID or `latest`.
        #[arg(long, num_args = 0..=1, default_missing_value = "new", value_name = "ID|latest")]
        session: Option<String>,
        /// Resume a checkpointed batch by its report's batch_id.
        #[arg(long, value_name = "ID|latest", conflicts_with = "session")]
        resume_batch: Option<String>,
        /// Explicitly rerun a prompt interrupted before its result was saved.
        #[arg(long, requires = "resume_batch")]
        retry_interrupted: bool,
    },
    /// Review the current Git diff with the agent.
    Review {
        /// Git revision to diff against (default: HEAD).
        #[arg(long)]
        base: Option<String>,
    },
    /// List saved sessions in this workspace.
    Sessions,
    /// List or restore per-turn file checkpoints (safe, reversible rewind).
    Rewind {
        /// Checkpoint id or `latest`; omit to list.
        id: Option<String>,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// Show, set or clear the persistent goal used by the agent.
    Goal {
        /// Objective text. Omit to show the current goal.
        text: Vec<String>,
        /// Remove the stored goal.
        #[arg(long, conflicts_with = "text")]
        clear: bool,
    },
}

struct CliApprover;

#[async_trait]
impl Approver for CliApprover {
    async fn approve(&self, description: &str) -> bool {
        self.approve_command(description, None).await == Approval::Once
    }

    async fn approve_command(&self, description: &str, key: Option<&str>) -> Approval {
        print!("\nallow {description}? [y/N/a] ");
        let _ = io::stdout().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).is_err() {
            return Approval::Deny;
        }
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Approval::Once,
            "a" | "always" => Approval::Always(key.unwrap_or("*").to_string()),
            _ => Approval::Deny,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let workspace = std::env::current_dir()?;
    let settings = if matches!(
        args.command.as_ref(),
        Some(
            Command::Telemetry
                | Command::Doctor
                | Command::Index { .. }
                | Command::Init { .. }
                | Command::Completions { .. }
                | Command::Update { .. }
                | Command::Sessions
                | Command::Rewind { .. }
                | Command::Goal { .. }
        )
    ) {
        dcode_core::settings::Settings::default()
    } else {
        dcode_core::settings::load(&workspace)?
    };

    match &args.command {
        Some(Command::Models) => {
            for model in settings.model_names() {
                println!("{model}");
            }
        }
        Some(Command::Config) => {
            print_settings(&settings, args.model.as_deref());
        }
        Some(Command::Harness {
            file,
            out,
            filter,
            jobs,
            retries,
            only_failed,
            baseline,
        }) => {
            let suite = dcode_harness::load_suite(file)?;
            let mut config = make_config(&args, workspace, &settings)?;
            config.api_key = "harness".into();
            let options = dcode_harness::HarnessOptions {
                filters: filter.clone(),
                jobs: *jobs,
                retries: *retries,
                only_failed: *only_failed,
            };
            let report = dcode_harness::run_suite(suite, &config, &options).await?;
            println!(
                "harness: {}/{} passed ({:.1}%) in {}ms",
                report.passed, report.total, report.pass_rate, report.duration_ms
            );
            if let Some(path) = baseline {
                if let Ok(text) = std::fs::read_to_string(path) {
                    if let Ok(prior) = serde_json::from_str::<serde_json::Value>(&text) {
                        let rate = prior
                            .get("pass_rate")
                            .and_then(serde_json::Value::as_f64)
                            .unwrap_or(0.0);
                        println!(
                            "baseline: {:.1}% · delta {:+.1} pts",
                            rate,
                            report.pass_rate - rate
                        );
                    }
                }
            }
            for result in &report.results {
                let mark = if result.passed { "PASS" } else { "FAIL" };
                println!(
                    "  {mark} {} · {}ms · attempt {} {}",
                    result.name,
                    result.duration_ms,
                    result.attempts,
                    if result.reason.is_empty() {
                        String::new()
                    } else {
                        format!("· {}", result.reason)
                    }
                );
            }
            let json = serde_json::to_string_pretty(&report)?;
            if let Some(path) = out {
                std::fs::write(path, json)?;
            }
            if report.passed != report.total {
                std::process::exit(1);
            }
        }
        Some(Command::Bench { sessions, runs }) => {
            run_bench(*sessions, *runs)?;
        }
        Some(Command::Telemetry) => {
            let report = dcode_telemetry::summarize(&workspace)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Some(Command::Doctor) => {
            let report = dcode_doctor::check(&workspace);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Some(Command::Actions {
            path,
            line,
            character,
        }) => {
            let config = make_config(&args, workspace.clone(), &settings)?;
            let registry = ToolRegistry::new(workspace, config);
            println!(
                "{}",
                registry
                    .execute(
                        "lsp_code_actions",
                        &serde_json::json!({
                            "path": path,
                            "line": line,
                            "character": character
                        }),
                    )
                    .await?
            );
        }
        Some(Command::Rename {
            path,
            line,
            character,
            new_name,
        }) => {
            let config = make_config(&args, workspace.clone(), &settings)?;
            let registry = ToolRegistry::new(workspace, config);
            let result = registry
                .execute(
                    "lsp_rename",
                    &serde_json::json!({
                        "path": path,
                        "line": line,
                        "character": character,
                        "new_name": new_name
                    }),
                )
                .await?;
            let edit: serde_json::Value = serde_json::from_str(&result)?;
            println!(
                "{}",
                registry
                    .execute("apply_workspace_edit", &serde_json::json!({"edit": edit}))
                    .await?
            );
        }
        Some(Command::Fix {
            path,
            line,
            character,
            title,
        }) => {
            let config = make_config(&args, workspace.clone(), &settings)?;
            let registry = ToolRegistry::new(workspace, config);
            let mut payload = serde_json::json!({
                "path": path,
                "line": line,
                "character": character
            });
            if let Some(title) = title {
                payload["title"] = serde_json::json!(title);
            }
            println!(
                "{}",
                registry.execute("lsp_apply_code_action", &payload).await?
            );
        }
        Some(Command::Fmt { path }) => {
            let config = make_config(&args, workspace.clone(), &settings)?;
            let registry = ToolRegistry::new(workspace, config);
            println!(
                "{}",
                registry
                    .execute("lsp_formatting", &serde_json::json!({"path": path}))
                    .await?
            );
        }
        Some(Command::Symbols { query, server }) => {
            let config = make_config(&args, workspace.clone(), &settings)?;
            let registry = ToolRegistry::new(workspace, config);
            let mut payload = serde_json::json!({"query": query});
            if let Some(server) = server {
                payload["server"] = serde_json::json!(server);
            }
            println!(
                "{}",
                registry.execute("lsp_workspace_symbols", &payload).await?
            );
        }
        Some(Command::Index { json }) => {
            let mut index = dcode_index::WorkspaceIndex::load(&workspace)?
                .unwrap_or_else(|| dcode_index::WorkspaceIndex::new(&workspace));
            let stats = index.refresh()?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!(
                    "index: {} files · {} scanned · {} updated · {} reused · {} removed · {} terms",
                    stats.files,
                    stats.scanned,
                    stats.updated,
                    stats.reused,
                    stats.removed,
                    stats.terms
                );
                println!("path: {}", stats.path);
            }
        }
        Some(Command::Init { force }) => run_init(&workspace, *force)?,
        Some(Command::Completions { shell }) => {
            let mut command = Args::command();
            clap_complete::generate(*shell, &mut command, "dcode", &mut io::stdout());
        }
        Some(Command::Update {
            check,
            force,
            json,
            tag,
        }) => {
            if dcode_update::uses_android_source_update() {
                if tag.is_some() {
                    return Err(anyhow::anyhow!("Termux source updates follow the checkout's configured branch; select a source branch/tag manually before running `dcode update`"));
                }
                if *check {
                    let guidance = "Android/Termux source update mode. No Android or Linux release asset is selected. Run `dcode update` from a clean Dcode source checkout to fast-forward and rebuild.";
                    if *json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "platform": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
                                "update_mode": "source_rebuild",
                                "available": null,
                                "asset": null,
                                "message": guidance
                            })
                        );
                    } else {
                        println!("{guidance}");
                    }
                    return Ok(());
                }
                let report =
                    dcode_update::install_from_source_checkout(dcode_update::DEFAULT_REPO)?;
                if *json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!(
                        "rebuilt from source: {} -> {}",
                        report.current, report.installed
                    );
                    println!("binary: {}", report.binary);
                    if let Some(daemon) = report.daemon {
                        println!("daemon: {daemon}");
                    }
                }
                return Ok(());
            }
            let status = dcode_update::check(dcode_update::DEFAULT_REPO, tag.as_deref()).await?;
            if *json || *check {
                if *json {
                    println!("{}", serde_json::to_string_pretty(&status)?);
                } else {
                    println!(
                        "current {} · latest {} · {}",
                        status.current,
                        status.latest,
                        if status.available {
                            "update available"
                        } else if status.has_newer_release() {
                            "newer release has no installable asset for this target"
                        } else {
                            "up to date"
                        }
                    );
                    if status.available {
                        println!("run: dcode update");
                    }
                }
                return Ok(());
            }
            if !status.available && !*force {
                if status.has_newer_release() {
                    return Err(anyhow::anyhow!(
                        "newer release {} has no installable asset for this target",
                        status.latest
                    ));
                }
                println!("dcode {} is up to date", status.current);
                return Ok(());
            }
            let report =
                dcode_update::install(dcode_update::DEFAULT_REPO, tag.as_deref(), *force).await?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("updated {} -> {}", report.current, report.installed);
                println!("binary: {}", report.binary);
                if let Some(daemon) = report.daemon {
                    println!("daemon: {daemon}");
                }
            }
        }
        Some(Command::Run {
            file,
            out,
            stop_on_error,
            session,
            resume_batch,
            retry_interrupted,
        }) => {
            let config = make_config(&args, workspace, &settings)?;
            run_batch(
                config,
                file,
                out.as_deref(),
                *stop_on_error,
                session.as_deref(),
                resume_batch.as_deref(),
                *retry_interrupted,
            )
            .await?;
        }
        Some(Command::Review { base }) => {
            let config = make_config(&args, workspace, &settings)?;
            run_review(config, base.as_deref(), settings.clone()).await?;
        }
        Some(Command::Sessions) => {
            for name in Agent::list_sessions(&workspace)? {
                println!("{name}");
            }
        }
        Some(Command::Goal { text, clear }) => {
            let path = goal_path(&workspace)?;
            if *clear {
                match std::fs::remove_file(&path) {
                    Ok(()) => println!("goal cleared"),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        println!("no active goal")
                    }
                    Err(error) => return Err(error.into()),
                }
            } else if !text.is_empty() {
                let goal = text.join(" ");
                let goal = goal.trim();
                if goal.is_empty() {
                    println!("no active goal");
                } else if goal.chars().count() > 4_000 {
                    return Err(anyhow::anyhow!("goal too long · keep it under 4000 chars"));
                } else {
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    let path = goal_path(&workspace)?;
                    std::fs::write(path, format!("{goal}\n"))?;
                    println!("goal set · {goal}");
                }
            } else if let Ok(goal) = std::fs::read_to_string(&path) {
                let goal = goal.trim();
                if goal.is_empty() {
                    println!("no active goal");
                } else {
                    println!("{goal}");
                }
            } else {
                println!("no active goal · dcode goal <text> sets one");
            }
        }
        Some(Command::Rewind { id, json }) => {
            if let Some(id) = id {
                let report = dcode_core::rewind::restore(&workspace, id)?;
                if *json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "id": report.id,
                            "restored": report.restored,
                            "removed": report.removed,
                            "safety": report.safety,
                        })
                    );
                } else {
                    println!(
                        "rewound {} · {} restored · {} removed",
                        report.id, report.restored, report.removed
                    );
                    if let Some(safety) = report.safety {
                        println!("safety checkpoint: {safety} (dcode rewind {safety} to undo)");
                    }
                }
            } else {
                let points = dcode_core::rewind::list(&workspace)?;
                if *json {
                    let rows: Vec<_> = points
                        .into_iter()
                        .map(|p| {
                            serde_json::json!({
                                "id": p.id,
                                "created_at": p.created_at,
                                "files": p.files,
                                "complete": p.complete,
                                "prompt": p.prompt,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&rows)?);
                } else if points.is_empty() {
                    println!("no rewind points yet · mutate files in a turn to create one");
                } else {
                    for p in points {
                        println!(
                            "{} · {} file(s) · {}{}",
                            p.id,
                            p.files,
                            if p.complete { "" } else { "[incomplete] " },
                            p.prompt
                        );
                    }
                }
            }
        }
        Some(Command::Tui) => {
            let config = make_config(&args, workspace, &settings)?;
            run_tui(config, settings, ModelSwitchOverrides::from_args(&args)).await?;
        }
        None => {
            let config = make_config(&args, workspace, &settings)?;
            let model_overrides = ModelSwitchOverrides::from_args(&args);
            if args.repl || !args.prompt.is_empty() {
                run_cli(config, &args.prompt, settings, model_overrides).await?;
            } else {
                run_tui(config, settings, model_overrides).await?;
            }
        }
    }
    Ok(())
}

fn run_init(workspace: &std::path::Path, force: bool) -> Result<()> {
    let user_config = dcode_core::settings::ensure_user_config()?;
    println!("user config: {}", user_config.display());
    let dcode = workspace.join(".dcode");
    std::fs::create_dir_all(dcode.join("skills"))?;
    let files = [
        (
            dcode.join("config.json"),
            "{\n  \"auto_approve\": false,\n  \"save_sessions\": true\n}\n",
        ),
        (dcode.join("memory.md"), "# Project memory\n\n"),
        (
            dcode.join("skills").join("README.md"),
            "# Skills\n\nDrop `<name>.md` here and run `/skill <name>`.\n",
        ),
        (workspace.join("AGENTS.md"), "# Project instructions\n\n"),
    ];
    for (path, body) in files {
        if force || !path.exists() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, body)?;
            println!("wrote {}", path.display());
        } else {
            println!("kept {}", path.display());
        }
    }
    let ignore = workspace.join(".gitignore");
    let existing = std::fs::read_to_string(&ignore).unwrap_or_default();
    let entries = [
        ".dcode/sessions/",
        ".dcode/batches/",
        ".dcode/export.md",
        ".dcode/checkpoints/",
        ".dcode/updates/",
        ".dcode/index.json",
        ".dcode/processes/",
    ];
    let missing: Vec<&str> = entries
        .iter()
        .copied()
        .filter(|entry| !existing.lines().any(|line| line.trim() == *entry))
        .collect();
    if !missing.is_empty() {
        let mut next = existing;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        for entry in missing {
            next.push_str(entry);
            next.push('\n');
        }
        std::fs::write(ignore, next)?;
        println!("updated .gitignore");
    }
    Ok(())
}

fn resolve_vision_model(
    settings: &dcode_core::settings::Settings,
    primary_provider: Option<&str>,
    primary_base_url: &str,
    primary_protocol: &str,
    primary_api_key: &str,
) -> Result<Option<dcode_core::settings::ResolvedModel>> {
    let Some(reference) = settings.vision_model.as_deref() else {
        return Ok(None);
    };
    let mut vision = settings.resolve_model(reference);
    let vision_protocol = vision
        .protocol
        .clone()
        .unwrap_or_else(|| primary_protocol.to_string());
    vision_protocol.parse::<ApiProtocol>().map_err(|error| {
        anyhow::anyhow!("invalid vision API protocol '{vision_protocol}': {error}")
    })?;
    let same_provider = match (vision.provider.as_deref(), primary_provider) {
        (Some(vision_provider), Some(primary_provider)) => {
            vision_provider.eq_ignore_ascii_case(primary_provider)
        }
        (None, _) => true,
        _ => false,
    };
    if !same_provider {
        let provider_name = vision.provider.as_deref().unwrap_or_default();
        let provider_url = settings
            .providers
            .get(provider_name)
            .and_then(|provider| provider.base_url.as_ref())
            .filter(|url| !url.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("vision provider '{provider_name}' requires its own base_url")
            })?;
        vision.base_url = Some(provider_url.clone());
    } else if vision.base_url.is_none() {
        vision.base_url = Some(primary_base_url.to_string());
    }
    if vision.provider.is_none() || same_provider {
        vision.api_key = Some(primary_api_key.to_string());
    } else if let Some(provider_name) = vision.provider.as_deref() {
        let has_provider_credentials = settings
            .providers
            .get(provider_name)
            .is_some_and(|provider| provider.api_key.is_some() || provider.api_key_env.is_some());
        if !has_provider_credentials {
            vision.api_key = Some(String::new());
        }
    }
    vision.protocol = Some(vision_protocol);
    Ok(Some(vision))
}

fn resolve_base_url(
    explicit: Option<String>,
    configured: Option<String>,
    protocol: &str,
) -> String {
    explicit.or(configured).unwrap_or_else(|| {
        if protocol.eq_ignore_ascii_case("ollama") {
            "http://localhost:11434".to_owned()
        } else {
            "https://api.openai.com/v1".to_owned()
        }
    })
}

fn make_config(
    args: &Args,
    workspace: PathBuf,
    _settings: &dcode_core::settings::Settings,
) -> Result<Config> {
    let settings = dcode_core::settings::load(&workspace)?;
    let reference = args
        .model
        .clone()
        .or(settings.model.clone())
        .unwrap_or_else(|| "openai/gpt-4o-mini".into());
    let resolved = settings.resolve_model(&reference);
    let primary_provider = resolved.provider.clone();
    let model = resolved.model;
    let protocol = args
        .protocol
        .clone()
        .or(resolved.protocol.clone())
        .or(settings.protocol.clone())
        .unwrap_or_else(|| "openai".into());
    let base_url = resolve_base_url(args.base_url.clone(), resolved.base_url, &protocol);
    let api_key = choose_api_key(
        args.api_key.clone(),
        std::env::var("DCODE_API_KEY").ok(),
        std::env::var("OPENAI_API_KEY").ok(),
        resolved.api_key,
        &protocol,
    );
    let vision_model = resolve_vision_model(
        &settings,
        primary_provider.as_deref(),
        &base_url,
        &protocol,
        &api_key,
    )?;
    let mut instructions = settings.instructions.join("\n\n");
    let project = dcode_core::settings::project_instructions(&workspace);
    if !project.is_empty() {
        if !instructions.is_empty() {
            instructions.push_str("\n\n");
        }
        instructions.push_str(&project);
    }
    Ok(Config {
        model,
        base_url,
        api_key,
        workspace,
        auto_approve: args.yes || settings.auto_approve.unwrap_or(false),
        denied: args.deny.clone(),
        max_steps: settings.max_steps.unwrap_or(args.max_steps),
        max_chars: settings.max_chars.unwrap_or(args.max_chars),
        command_timeout_secs: settings.command_timeout_secs.unwrap_or(120),
        allow_commands: settings.allow_commands,
        instructions,
        persist_sessions: settings.save_sessions.unwrap_or(true),
        mcp_servers: settings.mcp_servers,
        lsp_servers: settings.lsp_servers,
        permissions: settings.permissions,
        hooks: settings.hooks,
        web_allow_hosts: settings.web_allow_hosts,
        summarize: settings.summarize.unwrap_or(true),
        protocol,
        vision_model,
        plan_mode: args.plan || settings.plan_mode.unwrap_or(false),
        sandbox_commands: args.sandbox || settings.sandbox_commands.unwrap_or(false),
    })
}

fn choose_api_key(
    cli_key: Option<String>,
    dcode_key: Option<String>,
    openai_key: Option<String>,
    resolved_key: Option<String>,
    protocol: &str,
) -> String {
    cli_key
        .or(dcode_key)
        .or(resolved_key.filter(|key| !key.is_empty()))
        .or_else(|| {
            protocol
                .eq_ignore_ascii_case("openai")
                .then_some(openai_key)
                .flatten()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod provider_key_tests {
    use super::choose_api_key;

    #[test]
    fn provider_key_is_not_overridden_by_global_openai_key_for_other_protocols() {
        assert_eq!(
            choose_api_key(
                None,
                None,
                Some("global-openai".into()),
                Some("provider-specific".into()),
                "anthropic",
            ),
            "provider-specific"
        );
        assert_eq!(
            choose_api_key(None, None, Some("global-openai".into()), None, "anthropic"),
            ""
        );
        assert_eq!(
            choose_api_key(None, None, Some("global-openai".into()), None, "openai"),
            "global-openai"
        );
    }
}

#[cfg(test)]
mod vision_model_config_tests {
    use super::resolve_vision_model;
    use dcode_core::settings::{ProviderConfig, Settings};

    #[test]
    fn vision_model_resolves_its_own_provider_settings() {
        let mut settings = Settings {
            vision_model: Some("vision/gemini-fast".into()),
            ..Settings::default()
        };
        settings.providers.insert(
            "vision".into(),
            ProviderConfig {
                base_url: Some("https://vision.example/v1".into()),
                api_key: Some("vision-key".into()),
                protocol: Some("google".into()),
                ..ProviderConfig::default()
            },
        );

        let vision = resolve_vision_model(
            &settings,
            Some("openai"),
            "https://primary.example/v1",
            "openai",
            "primary-key",
        )
        .unwrap()
        .unwrap();

        assert_eq!(vision.model, "gemini-fast");
        assert_eq!(vision.provider.as_deref(), Some("vision"));
        assert_eq!(
            vision.base_url.as_deref(),
            Some("https://vision.example/v1")
        );
        assert_eq!(vision.api_key.as_deref(), Some("vision-key"));
        assert_eq!(vision.protocol.as_deref(), Some("google"));
    }

    #[test]
    fn cross_provider_vision_does_not_inherit_primary_or_global_keys() {
        let mut settings = Settings {
            vision_model: Some("vision/model".into()),
            api_key: Some("global-key".into()),
            ..Settings::default()
        };
        settings.providers.insert(
            "vision".into(),
            ProviderConfig {
                protocol: Some("anthropic".into()),
                base_url: Some("https://vision.example/v1".into()),
                ..ProviderConfig::default()
            },
        );

        let vision = resolve_vision_model(
            &settings,
            Some("openai"),
            "https://primary.example/v1",
            "openai",
            "primary-key",
        )
        .unwrap()
        .unwrap();

        assert_eq!(vision.api_key.as_deref(), Some(""));
        assert_eq!(
            vision.base_url.as_deref(),
            Some("https://vision.example/v1")
        );
    }

    #[test]
    fn cross_provider_vision_requires_its_own_endpoint() {
        let mut settings = Settings {
            vision_model: Some("vision/model".into()),
            base_url: Some("https://global-primary.example/v1".into()),
            ..Settings::default()
        };
        settings.providers.insert(
            "vision".into(),
            ProviderConfig {
                api_key: Some("vision-secret".into()),
                ..ProviderConfig::default()
            },
        );
        let error = resolve_vision_model(
            &settings,
            Some("primary"),
            "https://primary.example/v1",
            "openai",
            "primary-key",
        )
        .unwrap_err();
        assert!(error.to_string().contains("requires its own base_url"));
        assert!(!error.to_string().contains("vision-secret"));
    }

    #[test]
    fn same_provider_vision_model_uses_primary_credentials_and_fallback_url() {
        let mut settings = Settings {
            vision_model: Some("openai/vision-model".into()),
            ..Settings::default()
        };
        settings.providers.insert(
            "openai".into(),
            ProviderConfig {
                api_key: Some("configured-key".into()),
                ..ProviderConfig::default()
            },
        );

        let vision = resolve_vision_model(
            &settings,
            Some("openai"),
            "https://primary.example/v1",
            "openai",
            "primary-key",
        )
        .unwrap()
        .unwrap();

        assert_eq!(vision.api_key.as_deref(), Some("primary-key"));
        assert_eq!(
            vision.base_url.as_deref(),
            Some("https://primary.example/v1")
        );
    }

    #[test]
    fn invalid_vision_protocol_is_rejected_and_unset_vision_stays_opt_in() {
        let mut settings = Settings::default();
        assert!(
            resolve_vision_model(&settings, None, "https://primary.example", "openai", "")
                .unwrap()
                .is_none()
        );

        settings.vision_model = Some("vision/model".into());
        settings.providers.insert(
            "vision".into(),
            ProviderConfig {
                protocol: Some("not-a-protocol".into()),
                ..ProviderConfig::default()
            },
        );
        assert!(
            resolve_vision_model(&settings, None, "https://primary.example", "openai", "").is_err()
        );
    }
}

fn redact_secrets(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if key.to_ascii_lowercase().contains("key")
                    || key.to_ascii_lowercase().contains("token")
                {
                    if !item.is_null() {
                        *item = serde_json::json!("[REDACTED]");
                    }
                } else {
                    redact_secrets(item);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_secrets(item);
            }
        }
        _ => {}
    }
}

fn print_settings(settings: &dcode_core::settings::Settings, requested: Option<&str>) {
    let mut value = serde_json::to_value(settings).unwrap_or_else(|_| serde_json::json!({}));
    redact_secrets(&mut value);
    println!(
        "{}",
        serde_json::to_string_pretty(&value).unwrap_or_default()
    );
    let reference = requested
        .map(str::to_owned)
        .or_else(|| settings.model.clone())
        .unwrap_or_else(|| "openai/gpt-4o-mini".into());
    let resolved = settings.resolve_model(&reference);
    println!(
        "requested: {reference}\nresolved model: {}\nresolved base url: {}\napi key source: {}",
        resolved.model,
        resolved.base_url.as_deref().unwrap_or("(unset)"),
        if resolved
            .api_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
        {
            "configured (value redacted)"
        } else {
            "(none)"
        }
    );
}

async fn run_batch(
    config: Config,
    file: &Path,
    out: Option<&Path>,
    stop_on_error: bool,
    session: Option<&str>,
    resume_batch: Option<&str>,
    retry_interrupted: bool,
) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    let prompts: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect();
    if prompts.is_empty() {
        return Err(anyhow::anyhow!("no prompts in {}", file.display()));
    }
    let source_path = file.canonicalize()?;
    let source = source_path.to_string_lossy().into_owned();
    let fingerprint = batch_fingerprint(&source, &text)?;
    if session.is_some() && resume_batch.is_some() {
        return Err(anyhow::anyhow!(
            "choose either --session or --resume-batch, not both"
        ));
    }
    if retry_interrupted && resume_batch.is_none() {
        return Err(anyhow::anyhow!(
            "--retry-interrupted requires --resume-batch"
        ));
    }
    if (session.is_some() || resume_batch.is_some()) && !config.persist_sessions {
        return Err(anyhow::anyhow!(
            "shared batch sessions require save_sessions=true"
        ));
    }
    let _report_path = ensure_report_output_safe(&config.workspace, out, &source_path)?;

    let resolved_batch_id = resume_batch
        .map(|id| resolve_batch_id(&config.workspace, id))
        .transpose()?;
    let mut _batch_lock = resolved_batch_id
        .as_deref()
        .map(|id| acquire_batch_lock(&config.workspace, id))
        .transpose()?;
    let mut batch_state = if let Some(id) = resolved_batch_id.as_deref() {
        let path = batch_state_path(&config.workspace, id)?;
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path)?).map_err(|error| {
                anyhow::anyhow!("invalid batch checkpoint {}: {error}", path.display())
            })?;
        validate_batch_state(
            &state,
            id,
            &source,
            &fingerprint,
            prompts.len(),
            retry_interrupted,
        )?;
        Some(state)
    } else {
        None
    };

    let mut shared_agent = if let Some(state) = batch_state.as_ref() {
        let session_id = state["session_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("batch checkpoint has no session_id"))?;
        let mut agent = cli_agent(config.clone());
        match agent.slash(&format!("/resume {session_id}")) {
            SlashOutcome::Handled(message) if message.starts_with("resumed ") => {}
            SlashOutcome::Handled(message) => {
                return Err(anyhow::anyhow!(
                    "cannot resume batch session {session_id}: {message}"
                ));
            }
            _ => return Err(anyhow::anyhow!("cannot resume batch session {session_id}")),
        }
        Some(agent)
    } else if let Some(session) = session {
        let mut agent = cli_agent(config.clone());
        if !session.eq_ignore_ascii_case("new") {
            match agent.slash(&format!("/resume {session}")) {
                SlashOutcome::Handled(message) if message.starts_with("resumed ") => {}
                SlashOutcome::Handled(message) => {
                    return Err(anyhow::anyhow!(
                        "cannot resume session {session}: {message}"
                    ));
                }
                _ => return Err(anyhow::anyhow!("cannot resume session {session}")),
            }
        }
        Some(agent)
    } else {
        None
    };
    let session_id = shared_agent
        .as_ref()
        .map(|agent| agent.session_id().to_string());

    if batch_state.is_none() {
        if let Some(session_id) = session_id.as_deref() {
            let id = new_batch_id();
            _batch_lock = Some(acquire_batch_lock(&config.workspace, &id)?);
            let state = serde_json::json!({
                "version": 1,
                "id": id,
                "session_id": session_id,
                "source": source,
                "fingerprint": fingerprint,
                "next_index": 0,
                "active_index": null,
                "results": []
            });
            save_batch_state(&config.workspace, &id, &state)?;
            eprintln!("batch checkpoint: {id} (resume with --resume-batch {id})");
            batch_state = Some(state);
        }
    }
    let mut run_results = batch_state
        .as_ref()
        .and_then(|state| state["results"].as_array())
        .cloned()
        .unwrap_or_default();
    let start_index = batch_state
        .as_ref()
        .and_then(|state| state["next_index"].as_u64())
        .unwrap_or(0) as usize;

    for (index, prompt) in prompts.iter().enumerate().skip(start_index) {
        if let Some(state) = batch_state.as_mut() {
            state["active_index"] = serde_json::json!(index);
            let id = state["id"].as_str().unwrap();
            save_batch_state(&config.workspace, id, state)?;
        }
        let result = if let Some(agent) = shared_agent.as_mut() {
            agent.run(prompt).await
        } else {
            let mut run_config = config.clone();
            run_config.persist_sessions = false;
            cli_agent(run_config).run(prompt).await
        };
        let stored_result = match result {
            Ok(text) => serde_json::json!({"ok": true, "text": text}),
            Err(error) => serde_json::json!({"ok": false, "error": error.to_string()}),
        };
        let failed = stored_result["ok"] == false;
        run_results.push(stored_result);
        if let Some(state) = batch_state.as_mut() {
            state["results"] = serde_json::json!(run_results);
            state["next_index"] = serde_json::json!(index + 1);
            state["active_index"] = serde_json::Value::Null;
            let id = state["id"].as_str().unwrap();
            save_batch_state(&config.workspace, id, state)?;
        }
        if failed && stop_on_error {
            break;
        }
    }

    let results: Vec<serde_json::Value> = run_results
        .iter()
        .enumerate()
        .map(|(index, result)| {
            if result["ok"] == true {
                serde_json::json!({
                    "prompt": prompts[index],
                    "ok": true,
                    "text": result["text"]
                })
            } else {
                serde_json::json!({
                    "prompt": prompts[index],
                    "ok": false,
                    "error": result["error"]
                })
            }
        })
        .collect();
    let failed = results
        .iter()
        .filter(|result| result["ok"] == false)
        .count();
    let mut report = serde_json::json!({
        "total": results.len(),
        "passed": results.len().saturating_sub(failed),
        "failed": failed,
        "results": results,
    });
    if let Some(session_id) = session_id {
        report["session_id"] = serde_json::json!(session_id);
    }
    if let Some(state) = batch_state {
        report["batch_id"] = state["id"].clone();
    }
    if resume_batch.is_some() {
        report["resumed_from"] = serde_json::json!(start_index);
    }
    let body = serde_json::to_string_pretty(&report)?;
    if let Some(path) = out {
        let report_path = ensure_report_output_safe(&config.workspace, Some(path), &source_path)?
            .ok_or_else(|| anyhow::anyhow!("report output path is missing"))?;
        write_report(&report_path, &body)?;
    } else {
        println!("{body}");
    }
    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn new_batch_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{nanos}-{}", std::process::id())
}

fn batch_state_path(workspace: &Path, id: &str) -> Result<PathBuf> {
    if !valid_batch_id(id) {
        return Err(anyhow::anyhow!("invalid batch ID"));
    }
    let path = batch_state_directory(workspace, false)?.join(format!("{id}.json"));
    verify_batch_file(&path, "checkpoint")?;
    Ok(path)
}

fn verify_batch_file(path: &Path, kind: &str) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(anyhow::anyhow!(
            "batch {kind} {} must not be a symlink",
            path.display()
        )),
        Ok(metadata) if !metadata.is_file() => Err(anyhow::anyhow!(
            "batch {kind} {} is not a regular file",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn batch_state_directory(workspace: &Path, create: bool) -> Result<PathBuf> {
    let root = workspace.canonicalize()?;
    if !root.is_dir() {
        return Err(anyhow::anyhow!("batch workspace is not a directory"));
    }
    let mut directory = root.clone();
    for component in [".dcode", "batches"] {
        directory.push(component);
        match std::fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(anyhow::anyhow!(
                    "batch state directory {} must not be a symlink",
                    directory.display()
                ));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(anyhow::anyhow!(
                    "batch state path {} is not a directory",
                    directory.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                match std::fs::create_dir(&directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        let metadata = std::fs::symlink_metadata(&directory)?;
        if metadata.file_type().is_symlink() {
            return Err(anyhow::anyhow!(
                "batch state directory {} must not be a symlink",
                directory.display()
            ));
        }
        if !metadata.is_dir() {
            return Err(anyhow::anyhow!(
                "batch state path {} is not a directory",
                directory.display()
            ));
        }
        if !directory.canonicalize()?.starts_with(&root) {
            return Err(anyhow::anyhow!(
                "batch state directory {} escapes the workspace",
                directory.display()
            ));
        }
    }
    Ok(directory)
}

#[derive(Debug)]
struct BatchLock {
    _file: std::fs::File,
}

fn acquire_batch_lock(workspace: &Path, id: &str) -> Result<BatchLock> {
    if !valid_batch_id(id) {
        return Err(anyhow::anyhow!("invalid batch ID"));
    }
    let mut lock_path = batch_state_directory(workspace, true)?.join(format!("{id}.json"));
    lock_path.set_extension("lock");
    verify_batch_file(&lock_path, "lock")?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => {
            anyhow::anyhow!("batch {id} is already running")
        }
        std::fs::TryLockError::Error(error) => anyhow::Error::from(error),
    })?;
    Ok(BatchLock { _file: file })
}

fn valid_batch_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn resolve_batch_id(workspace: &Path, requested: &str) -> Result<String> {
    if !requested.eq_ignore_ascii_case("latest") {
        batch_state_path(workspace, requested)?;
        return Ok(requested.to_string());
    }
    let dir = batch_state_directory(workspace, false)?;
    std::fs::read_dir(dir)?
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                return None;
            }
            let id = path.file_stem()?.to_str()?;
            valid_batch_id(id).then(|| id.to_string())
        })
        .max()
        .ok_or_else(|| anyhow::anyhow!("no batch checkpoints found"))
}

fn batch_fingerprint(source: &str, file_contents: &str) -> Result<String> {
    let payload = serde_json::to_vec(&(source, file_contents))?;
    let digest = Sha256::digest(payload);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn resolve_path(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let mut existing = normalized.clone();
    let mut suffix = Vec::new();
    while !existing.exists() {
        if std::fs::symlink_metadata(&existing).is_ok() {
            return Err(anyhow::anyhow!(
                "cannot resolve dangling symlink in path {}",
                existing.display()
            ));
        }
        let name = existing
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("cannot resolve path {}", normalized.display()))?;
        suffix.push(name.to_os_string());
        if !existing.pop() {
            return Err(anyhow::anyhow!(
                "cannot resolve path {}",
                normalized.display()
            ));
        }
    }
    let mut resolved = existing.canonicalize()?;
    for component in suffix.iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

fn ensure_report_output_safe(
    workspace: &Path,
    out: Option<&Path>,
    prompt_source: &Path,
) -> Result<Option<PathBuf>> {
    let Some(out) = out else { return Ok(None) };
    let output = resolve_path(out)?;
    if output == prompt_source {
        return Err(anyhow::anyhow!(
            "--out cannot overwrite the prompt file used by this batch"
        ));
    }
    for internal in ["sessions", "batches"] {
        let protected = resolve_path(&workspace.join(".dcode").join(internal))?;
        if output.starts_with(&protected) {
            return Err(anyhow::anyhow!(
                "--out cannot write inside .dcode/{internal} because it stores resumable state"
            ));
        }
    }
    Ok(Some(output))
}

fn replace_file_atomically(temporary: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

        let source = temporary
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let destination = destination
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let replaced = unsafe {
            MoveFileExW(
                source.as_ptr(),
                destination.as_ptr(),
                MOVEFILE_REPLACE_EXISTING,
            )
        };
        if replaced == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(temporary, destination)
    }
}

fn write_atomic_file(
    destination: &Path,
    temporary: &Path,
    contents: &[u8],
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        replace(temporary, destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

fn write_report(path: &Path, body: &str) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temporary = parent.join(format!(".dcode-report-{}.tmp", new_batch_id()));
    write_atomic_file(path, &temporary, body.as_bytes(), replace_file_atomically)
}

fn save_batch_state(workspace: &Path, id: &str, state: &serde_json::Value) -> Result<()> {
    if !valid_batch_id(id) {
        return Err(anyhow::anyhow!("invalid batch ID"));
    }
    let parent = batch_state_directory(workspace, true)?;
    let path = batch_state_path(workspace, id)?;
    let temporary = parent.join(format!(".{id}-{}.json.tmp", new_batch_id()));
    let contents = serde_json::to_vec_pretty(state)?;
    write_atomic_file(&path, &temporary, &contents, replace_file_atomically)
}

fn validate_batch_state(
    state: &serde_json::Value,
    id: &str,
    source: &str,
    fingerprint: &str,
    prompt_count: usize,
    retry_interrupted: bool,
) -> Result<()> {
    if state["version"] != 1 {
        return Err(anyhow::anyhow!("unsupported batch checkpoint version"));
    }
    if state["id"].as_str() != Some(id) {
        return Err(anyhow::anyhow!("batch checkpoint ID does not match"));
    }
    if state["source"].as_str() != Some(source)
        || state["fingerprint"].as_str() != Some(fingerprint)
    {
        return Err(anyhow::anyhow!(
            "prompt file changed or does not match this batch checkpoint"
        ));
    }
    let next_index = state["next_index"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("batch checkpoint has no valid next_index"))?
        as usize;
    let result_count = state["results"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("batch checkpoint has no results"))?
        .len();
    if next_index > prompt_count || result_count != next_index {
        return Err(anyhow::anyhow!("batch checkpoint progress is inconsistent"));
    }
    match state["active_index"].as_u64().map(|index| index as usize) {
        Some(index) if index == next_index && index < prompt_count => {
            if !retry_interrupted {
                return Err(anyhow::anyhow!(
                    "prompt {} was interrupted before its result was saved; use --retry-interrupted to run it again (side effects may repeat)",
                    index + 1
                ));
            }
        }
        Some(_) => {
            return Err(anyhow::anyhow!(
                "batch checkpoint active prompt is inconsistent"
            ))
        }
        None if retry_interrupted => {
            return Err(anyhow::anyhow!(
                "--retry-interrupted is only valid when a prompt was interrupted"
            ));
        }
        None => {}
    }
    if state["session_id"].as_str().is_none() {
        return Err(anyhow::anyhow!("batch checkpoint has no session_id"));
    }
    Ok(())
}

fn cli_agent(config: Config) -> Agent {
    let transport = transport_from_config(&config);
    let (tx, _rx) = mpsc::unbounded_channel();
    Agent::new(config, transport, Arc::new(CliApprover), tx)
}

async fn run_review(
    config: Config,
    base: Option<&str>,
    settings: dcode_core::settings::Settings,
) -> Result<()> {
    let base = base.unwrap_or("HEAD");
    if base.starts_with('-') {
        return Err(anyhow::anyhow!(
            "invalid base revision {base:?}: revisions must not start with '-'"
        ));
    }
    let output = ProcCommand::new("git")
        .args(["diff", base])
        .current_dir(&config.workspace)
        .output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow::anyhow!(
            "git diff against {base} failed: {}",
            stderr.trim()
        ));
    }
    let diff = String::from_utf8_lossy(&output.stdout).into_owned();
    if diff.trim().is_empty() {
        println!("no changes to review against {base}");
        return Ok(());
    }
    let prompt = format!(
        "Review this git diff against {base}. Prioritize correctness, regressions, security and missing tests. Cite file:line and keep the review actionable.\n\n{}",
        dcode_core::cap(&diff, 80_000)
    );
    run_cli(config, &[prompt], settings, ModelSwitchOverrides::default()).await
}

async fn run_cli(
    config: Config,
    prompt_args: &[String],
    settings: dcode_core::settings::Settings,
    model_overrides: ModelSwitchOverrides,
) -> Result<()> {
    let base = config.clone();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let transport = transport_from_config(&config);
    let mut agent = Agent::new(config, transport, Arc::new(CliApprover), tx);
    agent.set_models(settings.model_names());
    let printer = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            print_event(event);
        }
    });

    let mut inputs: Vec<String> = if prompt_args.is_empty() {
        Vec::new()
    } else {
        vec![prompt_args.join(" ")]
    };
    let interactive = inputs.is_empty();
    if interactive {
        println!("dcode · dikaofcx · t.me/dikaacode  (/help · empty line quits)");
    }

    loop {
        if interactive {
            print!("\ndcode> ");
            let _ = io::stdout().flush();
            let mut line = String::new();
            if io::stdin().lock().read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            inputs = vec![line.trim().to_string()];
        }
        for prompt in inputs.drain(..) {
            let slash = agent.slash(&prompt);
            let consumed = apply_slash(
                slash,
                &mut agent,
                &settings,
                &base,
                &model_overrides,
                |text| println!("{text}"),
            )
            .await?;
            if consumed {
                if interactive && matches!(prompt.as_str(), "/quit" | "/exit") {
                    return Ok(());
                }
                continue;
            }
            if let Err(e) = agent.run(&prompt).await {
                report_agent_error(e, interactive)?;
            }
        }
        if !interactive {
            break;
        }
    }

    drop(agent);
    let _ = printer.await;
    Ok(())
}

fn report_agent_error(error: anyhow::Error, interactive: bool) -> Result<()> {
    if interactive {
        eprintln!("error: {error}");
        Ok(())
    } else {
        Err(error)
    }
}

/// Shared slash-command dispatcher. Returns true when the input was consumed.
async fn apply_slash<F: Fn(String)>(
    outcome: SlashOutcome,
    agent: &mut Agent,
    settings: &dcode_core::settings::Settings,
    base: &Config,
    model_overrides: &ModelSwitchOverrides,
    notify: F,
) -> Result<bool> {
    use SlashOutcome::*;
    match outcome {
        NotSlash => Ok(false),
        Handled(text) => {
            notify(text);
            Ok(true)
        }
        Model(reference) => {
            let selected = resolve_model_switch(&reference, settings, model_overrides)?;
            agent.set_model(
                &selected.model,
                &selected.base_url,
                &selected.api_key,
                selected.protocol,
            );
            notify(format!("model → {}", selected.model));
            Ok(true)
        }
        Config => {
            let mut value = serde_json::to_value(settings)?;
            redact_secrets(&mut value);
            let mut text = serde_json::to_string_pretty(&value)?;
            text.push_str(&format!(
                "\nactive model: {}\nbase url: {}",
                agent.model(),
                agent.base_url()
            ));
            notify(text);
            Ok(true)
        }
        Harness(path) => {
            let path = if path.is_empty() {
                PathBuf::from("examples/cases.json")
            } else {
                PathBuf::from(path)
            };
            match dcode_harness::load_suite(&path) {
                Ok(suite) => {
                    let mut config = base.clone();
                    config.api_key = "harness".into();
                    let options = dcode_harness::HarnessOptions {
                        jobs: 4,
                        ..Default::default()
                    };
                    match dcode_harness::run_suite(suite, &config, &options).await {
                        Ok(report) => {
                            let mut text = format!(
                                "harness: {}/{} passed ({:.1}%) in {}ms",
                                report.passed, report.total, report.pass_rate, report.duration_ms
                            );
                            for result in &report.results {
                                text.push_str(&format!(
                                    "\n  {} {} · {}ms {}",
                                    if result.passed { "PASS" } else { "FAIL" },
                                    result.name,
                                    result.duration_ms,
                                    if result.reason.is_empty() {
                                        String::new()
                                    } else {
                                        format!("· {}", result.reason)
                                    }
                                ));
                            }
                            notify(text);
                        }
                        Err(e) => notify(format!("harness error: {e}")),
                    }
                }
                Err(e) => notify(format!("harness error: {e}")),
            }
            Ok(true)
        }
        Retry(prompt) => {
            notify(format!("retry: {prompt}"));
            match agent.run(&prompt).await {
                Ok(text) => notify(text),
                Err(e) => notify(format!("error: {e}")),
            }
            Ok(true)
        }
        Theme(name) => {
            let name = if name.is_empty() {
                "dark".to_string()
            } else {
                name
            };
            notify(format!("theme → {name}"));
            Ok(true)
        }
        Quit => {
            notify("bye".into());
            Ok(true)
        }
    }
}

#[derive(Clone, Default)]
struct ModelSwitchOverrides {
    base_url: Option<String>,
    api_key: Option<String>,
    protocol: Option<String>,
}

impl ModelSwitchOverrides {
    fn from_args(args: &Args) -> Self {
        Self {
            base_url: args.base_url.clone(),
            api_key: args.api_key.clone(),
            protocol: args.protocol.clone(),
        }
    }
}

struct ResolvedModelSwitch {
    model: String,
    base_url: String,
    api_key: String,
    protocol: ApiProtocol,
}

fn resolve_model_switch(
    reference: &str,
    settings: &dcode_core::settings::Settings,
    overrides: &ModelSwitchOverrides,
) -> Result<ResolvedModelSwitch> {
    resolve_model_switch_with_keys(
        reference,
        settings,
        overrides,
        std::env::var("DCODE_API_KEY").ok(),
        std::env::var("OPENAI_API_KEY").ok(),
    )
}

fn resolve_model_switch_with_keys(
    reference: &str,
    settings: &dcode_core::settings::Settings,
    overrides: &ModelSwitchOverrides,
    dcode_api_key: Option<String>,
    openai_api_key: Option<String>,
) -> Result<ResolvedModelSwitch> {
    let resolved = settings.resolve_model(reference);
    let protocol_name = overrides
        .protocol
        .clone()
        .or(resolved.protocol.clone())
        .or(settings.protocol.clone())
        .unwrap_or_else(|| "openai".into());
    let protocol = protocol_name.parse::<ApiProtocol>()?;
    let base_url = resolve_base_url(
        overrides.base_url.clone(),
        resolved.base_url.clone(),
        &protocol_name,
    );
    let api_key = choose_api_key(
        overrides.api_key.clone(),
        dcode_api_key,
        openai_api_key,
        resolved.api_key,
        &protocol_name,
    );
    Ok(ResolvedModelSwitch {
        model: resolved.model,
        base_url,
        api_key,
        protocol,
    })
}

fn slash_runs_agent_prompt(outcome: &SlashOutcome) -> bool {
    matches!(outcome, SlashOutcome::NotSlash | SlashOutcome::Retry(_))
}

#[cfg(test)]
mod slash_dispatch_tests {
    use super::{report_agent_error, slash_runs_agent_prompt, SlashOutcome};

    #[test]
    fn only_unhandled_and_retry_slashes_run_agent_prompts() {
        assert!(slash_runs_agent_prompt(&SlashOutcome::NotSlash));
        assert!(slash_runs_agent_prompt(&SlashOutcome::Retry(
            "last request".into()
        )));
        assert!(!slash_runs_agent_prompt(&SlashOutcome::Handled(
            "ready".into()
        )));
        assert!(!slash_runs_agent_prompt(&SlashOutcome::Model(
            "openai/test".into()
        )));
    }

    #[test]
    fn one_shot_agent_errors_propagate_but_interactive_errors_do_not() {
        assert!(report_agent_error(anyhow::anyhow!("offline"), true).is_ok());
        let error = report_agent_error(anyhow::anyhow!("offline"), false).unwrap_err();
        assert_eq!(error.to_string(), "offline");
    }
}

#[cfg(test)]
mod model_switch_tests {
    use super::{resolve_base_url, resolve_model_switch_with_keys, ModelSwitchOverrides};
    use dcode_client::ApiProtocol;
    use dcode_core::settings::{ProviderConfig, Settings};

    #[test]
    fn ollama_defaults_to_local_endpoint_unless_an_endpoint_is_configured() {
        assert_eq!(
            resolve_base_url(None, None, "ollama"),
            "http://localhost:11434"
        );
        assert_eq!(
            resolve_base_url(None, Some("http://custom:11434".into()), "ollama"),
            "http://custom:11434"
        );
        assert_eq!(
            resolve_base_url(Some("http://cli:11434".into()), None, "ollama"),
            "http://cli:11434"
        );

        let settings = Settings {
            protocol: Some("ollama".into()),
            ..Settings::default()
        };
        let selected = resolve_model_switch_with_keys(
            "qwen2.5-coder:7b",
            &settings,
            &ModelSwitchOverrides::default(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(selected.protocol, ApiProtocol::Ollama);
        assert_eq!(selected.base_url, "http://localhost:11434");
    }

    #[test]
    fn switching_provider_resolves_its_protocol_endpoint_and_key() {
        let mut settings = Settings::default();
        settings.providers.insert(
            "vendor".into(),
            ProviderConfig {
                base_url: Some("https://vendor.example/v1".into()),
                api_key: Some("vendor-key".into()),
                protocol: Some("anthropic".into()),
                models: vec!["sonnet".into()],
                ..ProviderConfig::default()
            },
        );

        let selected = resolve_model_switch_with_keys(
            "vendor/sonnet",
            &settings,
            &ModelSwitchOverrides::default(),
            None,
            None,
        )
        .unwrap();

        assert_eq!(selected.model, "sonnet");
        assert_eq!(selected.protocol, ApiProtocol::Anthropic);
        assert_eq!(selected.base_url, "https://vendor.example/v1");
        assert_eq!(selected.api_key, "vendor-key");
    }

    #[test]
    fn missing_provider_key_does_not_reuse_a_previous_provider_credential() {
        let mut settings = Settings {
            base_url: Some("https://shared.example/v1".into()),
            ..Settings::default()
        };
        settings.providers.insert(
            "vendor".into(),
            ProviderConfig {
                protocol: Some("anthropic".into()),
                models: vec!["public".into()],
                ..ProviderConfig::default()
            },
        );

        let selected = resolve_model_switch_with_keys(
            "vendor/public",
            &settings,
            &ModelSwitchOverrides::default(),
            None,
            None,
        )
        .unwrap();

        assert_eq!(selected.base_url, "https://shared.example/v1");
        assert!(selected.api_key.is_empty());
        assert_eq!(selected.protocol, ApiProtocol::Anthropic);
    }

    #[test]
    fn command_line_model_overrides_remain_effective_after_switching() {
        let mut settings = Settings::default();
        settings.providers.insert(
            "vendor".into(),
            ProviderConfig {
                base_url: Some("https://provider.example/v1".into()),
                api_key: Some("provider-key".into()),
                protocol: Some("anthropic".into()),
                models: vec!["model".into()],
                ..ProviderConfig::default()
            },
        );
        let overrides = ModelSwitchOverrides {
            base_url: Some("https://cli.example/v1".into()),
            api_key: Some("cli-key".into()),
            protocol: Some("google".into()),
        };

        let selected =
            resolve_model_switch_with_keys("vendor/model", &settings, &overrides, None, None)
                .unwrap();

        assert_eq!(selected.base_url, "https://cli.example/v1");
        assert_eq!(selected.api_key, "cli-key");
        assert_eq!(selected.protocol, ApiProtocol::Google);
    }
}

async fn run_tui(
    config: Config,
    settings: dcode_core::settings::Settings,
    model_overrides: ModelSwitchOverrides,
) -> Result<()> {
    let base = config.clone();
    let workspace = config.workspace.clone();
    let model = config.model.clone();
    let theme = settings.theme.clone();
    let sessions = Agent::list_sessions(&workspace)?;
    let (tx, rx) = mpsc::unbounded_channel();
    let (approval_tx, approval_rx) = mpsc::unbounded_channel();
    let approver = Arc::new(dcode_tui::TuiApprover::new(tx.clone(), approval_rx));
    let transport = transport_from_config(&config);
    let agent = Agent::new(config, transport, approver, tx.clone());
    let cancel = agent.canceller();
    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<String>();

    tokio::spawn(async move {
        let mut agent = agent;
        agent.set_models(settings.model_names());
        let worker_tx = tx.clone();
        while let Some(input) = command_rx.recv().await {
            let outcome = agent.slash(&input);
            let local_only = !slash_runs_agent_prompt(&outcome);
            if let SlashOutcome::Theme(name) = &outcome {
                let _ = worker_tx.send(AgentEvent::Theme(name.clone()));
            }
            let consumed = match apply_slash(
                outcome,
                &mut agent,
                &settings,
                &base,
                &model_overrides,
                |text| {
                    let _ = worker_tx.send(AgentEvent::Notice(text));
                },
            )
            .await
            {
                Ok(consumed) => consumed,
                Err(error) => {
                    let _ = worker_tx.send(AgentEvent::Error(error.to_string()));
                    continue;
                }
            };
            if consumed {
                if local_only {
                    let _ = worker_tx.send(AgentEvent::Done(String::new()));
                }
                continue;
            }
            if let Err(e) = agent.run(&input).await {
                let _ = worker_tx.send(AgentEvent::Error(e.to_string()));
            }
        }
    });

    dcode_tui::run(
        rx,
        command_tx,
        approval_tx,
        cancel,
        model,
        sessions,
        workspace.to_string_lossy().to_string(),
        theme,
    )
    .await
}

fn rss_kb(pid: u32) -> u64 {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(0)
}

fn run_bench(sessions: usize, runs: usize) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut children = Vec::new();
    let mut values = Vec::new();
    for _ in 0..sessions.max(1) {
        let child = ProcCommand::new(&exe)
            .arg("--repl")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while rss_kb(child.id()) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(60));
        values.push(rss_kb(child.id()));
        children.push(child);
    }
    let first = values[0] as f64 / 1024.0;
    let increments: Vec<f64> = values
        .iter()
        .skip(1)
        .zip(values.iter())
        .map(|(now, before)| (*now as f64 - *before as f64) / 1024.0)
        .collect();
    for mut child in children {
        drop(child.stdin.take());
        let _ = child.wait();
    }

    let mut samples = Vec::new();
    for _ in 0..runs.max(1) {
        let mut child = ProcCommand::new(&exe)
            .arg("--repl")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = child.stdout.take().unwrap();
        let started = Instant::now();
        let mut buffer = [0u8; 512];
        let mut seen = Vec::new();
        while started.elapsed() < Duration::from_secs(5) {
            let count = stdout.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            seen.extend_from_slice(&buffer[..count]);
            if seen.windows(7).any(|w| w == b"dcode> ") {
                break;
            }
        }
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        drop(child.stdin.take());
        let _ = child.wait();
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = samples[samples.len() / 2];
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;

    println!("headless first session: {first:.1} MB");
    println!(
        "each additional: {:.1} MB mean",
        if increments.is_empty() {
            0.0
        } else {
            increments.iter().sum::<f64>() / increments.len() as f64
        }
    );
    println!("time to first prompt: median {median:.1} ms · mean {mean:.1} ms");
    println!(
        "samples: {:?}",
        samples.iter().map(|s| s.round() as u64).collect::<Vec<_>>()
    );
    Ok(())
}

fn print_event(event: AgentEvent) {
    match event {
        AgentEvent::Delta(text) => {
            print!("{text}");
            let _ = io::stdout().flush();
        }
        AgentEvent::Step(n) => eprintln!("\n[step {n}]"),
        AgentEvent::ToolStart { name, args } => eprintln!("  · {name} {args}"),
        AgentEvent::ToolEnd { name, output, ok } => {
            let first = output.lines().next().unwrap_or("");
            eprintln!(
                "    [{}] {name}: {}",
                if ok { "ok" } else { "failed" },
                first
            );
        }
        AgentEvent::ApprovalRequired { description, .. } => eprintln!("\napproval: {description}"),
        AgentEvent::Usage(usage) => eprintln!(
            "  tokens {}/{} · calls {}",
            usage.prompt_tokens, usage.completion_tokens, usage.calls
        ),
        AgentEvent::Notice(text) => println!("{text}"),
        AgentEvent::ModelChanged(model) => eprintln!("model → {model}"),
        AgentEvent::Theme(name) => eprintln!("theme → {name}"),
        AgentEvent::Done(_) => println!(),
        AgentEvent::Error(message) => eprintln!("error: {message}"),
    }
}

#[cfg(test)]
mod batch_state_tests {
    use super::*;

    fn sample_state(active_index: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "id": "batch-123",
            "session_id": "session-123",
            "source": "/workspace/prompts.txt",
            "fingerprint": "fingerprint-123",
            "next_index": 1,
            "active_index": active_index,
            "results": [{"ok": true, "text": "done"}]
        })
    }

    #[test]
    fn atomic_write_preserves_existing_data_when_replacement_fails() {
        let root = std::env::temp_dir().join(format!(
            "dcode_atomic_replace_failure_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".dcode/batches")).unwrap();

        for relative in ["report.json", ".dcode/batches/batch-123.json"] {
            let destination = root.join(relative);
            let temporary = destination.with_extension("tmp");
            std::fs::write(&destination, "previous contents").unwrap();

            let error =
                write_atomic_file(&destination, &temporary, b"replacement contents", |_, _| {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "injected replacement failure",
                    ))
                })
                .unwrap_err();

            assert!(error.to_string().contains("injected replacement failure"));
            assert_eq!(
                std::fs::read_to_string(&destination).unwrap(),
                "previous contents"
            );
            assert!(
                !temporary.exists(),
                "failed writes must clean up the temp file"
            );
        }

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn batch_fingerprint_is_stable_and_changes_with_file_contents() {
        let file_contents = "first task\n# note\nsecond task\n";
        assert_eq!(
            batch_fingerprint("/workspace/prompts.txt", file_contents).unwrap(),
            batch_fingerprint("/workspace/prompts.txt", file_contents).unwrap()
        );
        assert_ne!(
            batch_fingerprint("/workspace/prompts.txt", file_contents).unwrap(),
            batch_fingerprint("/workspace/prompts.txt", "first task\nsecond task\n").unwrap()
        );
    }

    #[test]
    fn batch_ids_cannot_escape_checkpoint_directory() {
        let root = std::env::temp_dir().join(format!("dcode_batch_id_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert!(batch_state_path(&root, "../outside").is_err());
        assert!(batch_state_path(&root, "").is_err());
        assert!(batch_state_path(&root, "batch-123").is_ok());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn latest_batch_id_selects_the_newest_checkpoint() {
        let root = std::env::temp_dir().join(format!("dcode_batch_latest_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for id in ["100-1", "200-1"] {
            let path = batch_state_path(&root, id).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"{}").unwrap();
        }
        assert_eq!(resolve_batch_id(&root, "latest").unwrap(), "200-1");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn batch_lock_rejects_a_second_runner_and_releases_on_drop() {
        let root = std::env::temp_dir().join(format!("dcode_batch_lock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let first = acquire_batch_lock(&root, "batch-123").unwrap();
        assert!(acquire_batch_lock(&root, "batch-123")
            .unwrap_err()
            .to_string()
            .contains("already running"));
        drop(first);
        let second = acquire_batch_lock(&root, "batch-123").unwrap();
        drop(second);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn report_output_cannot_overwrite_internal_state() {
        let root = std::env::temp_dir().join(format!("dcode_batch_output_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".dcode/batches")).unwrap();
        std::fs::create_dir_all(root.join(".dcode/sessions")).unwrap();
        let prompt = root.join("prompts.txt");
        std::fs::write(&prompt, "task\n").unwrap();
        let prompt = prompt.canonicalize().unwrap();
        assert!(ensure_report_output_safe(&root, Some(&root.join("report.json")), &prompt).is_ok());
        assert!(ensure_report_output_safe(&root, Some(&prompt), &prompt).is_err());
        assert!(ensure_report_output_safe(
            &root,
            Some(&root.join(".dcode/batches/batch.json")),
            &prompt
        )
        .is_err());
        assert!(ensure_report_output_safe(
            &root,
            Some(&root.join(".dcode/sessions/session.json")),
            &prompt
        )
        .is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn atomic_report_write_does_not_truncate_hard_linked_checkpoint() {
        let root =
            std::env::temp_dir().join(format!("dcode_batch_hardlink_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let checkpoint = root.join(".dcode/batches/batch.json");
        std::fs::create_dir_all(checkpoint.parent().unwrap()).unwrap();
        std::fs::write(&checkpoint, "checkpoint").unwrap();
        let report = root.join("report.json");
        std::fs::hard_link(&checkpoint, &report).unwrap();

        let prompt = root.join("prompts.txt");
        std::fs::write(&prompt, "task\n").unwrap();
        let prompt = prompt.canonicalize().unwrap();
        let safe_report = ensure_report_output_safe(&root, Some(&report), &prompt)
            .unwrap()
            .unwrap();
        write_report(&safe_report, "report").unwrap();

        assert_eq!(std::fs::read_to_string(checkpoint).unwrap(), "checkpoint");
        assert_eq!(std::fs::read_to_string(report).unwrap(), "report");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn interrupted_batch_requires_explicit_retry_and_matches_input() {
        let state = sample_state(serde_json::json!(1));
        let error = validate_batch_state(
            &state,
            "batch-123",
            "/workspace/prompts.txt",
            "fingerprint-123",
            2,
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("--retry-interrupted"));
        validate_batch_state(
            &state,
            "batch-123",
            "/workspace/prompts.txt",
            "fingerprint-123",
            2,
            true,
        )
        .unwrap();
        assert!(validate_batch_state(
            &state,
            "batch-123",
            "/workspace/prompts.txt",
            "different-fingerprint",
            2,
            true,
        )
        .is_err());
    }

    #[test]
    fn batch_checkpoint_round_trips_without_leaving_temp_file() {
        let root = std::env::temp_dir().join(format!("dcode_batch_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let state = sample_state(serde_json::Value::Null);
        save_batch_state(&root, "batch-123", &state).unwrap();
        save_batch_state(&root, "batch-123", &state).unwrap();
        let path = batch_state_path(&root, "batch-123").unwrap();
        let restored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(restored, state);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn batch_state_storage_rejects_symlinked_metadata_directories() {
        use std::os::unix::fs::symlink;

        for component in [".dcode", "batches"] {
            let root = std::env::temp_dir().join(format!(
                "dcode_batch_symlink_{}_{}",
                component,
                std::process::id()
            ));
            let outside = root.with_extension("outside");
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&outside);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            if component == ".dcode" {
                symlink(&outside, root.join(".dcode")).unwrap();
            } else {
                std::fs::create_dir_all(root.join(".dcode")).unwrap();
                symlink(&outside, root.join(".dcode/batches")).unwrap();
            }

            assert!(batch_state_path(&root, "batch-123").is_err());
            assert!(acquire_batch_lock(&root, "batch-123").is_err());
            assert!(
                save_batch_state(&root, "batch-123", &sample_state(serde_json::Value::Null))
                    .is_err()
            );
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&outside);
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_checkpoint_does_not_follow_temporary_file_symlink() {
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("dcode_batch_temp_symlink_{}", std::process::id()));
        let outside = root.with_extension("outside");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(root.join(".dcode/batches")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let victim = outside.join("victim.txt");
        let original = "must remain unchanged\n";
        std::fs::write(&victim, original).unwrap();
        let predictable_temp = root.join(".dcode/batches/batch-123.json.tmp");
        symlink(&victim, &predictable_temp).unwrap();

        save_batch_state(&root, "batch-123", &sample_state(serde_json::Value::Null)).unwrap();

        assert_eq!(std::fs::read_to_string(victim).unwrap(), original);
        assert!(predictable_temp
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(batch_state_path(&root, "batch-123").unwrap().is_file());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn batch_checkpoint_and_lock_reject_symlink_files() {
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("dcode_batch_file_symlink_{}", std::process::id()));
        let outside = root.with_extension("outside");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(root.join(".dcode/batches")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let victim = outside.join("victim.txt");
        let original = "must remain unchanged\n";
        std::fs::write(&victim, original).unwrap();
        let checkpoint = root.join(".dcode/batches/batch-123.json");
        symlink(&victim, &checkpoint).unwrap();

        assert!(batch_state_path(&root, "batch-123").is_err());
        assert!(
            save_batch_state(&root, "batch-123", &sample_state(serde_json::Value::Null)).is_err()
        );
        std::fs::remove_file(&checkpoint).unwrap();
        let lock = root.join(".dcode/batches/batch-123.lock");
        symlink(&victim, &lock).unwrap();
        assert!(acquire_batch_lock(&root, "batch-123").is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), original);

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
