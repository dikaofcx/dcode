use anyhow::Result;
use async_trait::async_trait;
use clap::{CommandFactory, Parser, Subcommand};
use dcode_agent::{Agent, SlashOutcome};
use dcode_client::{ApiProtocol, HttpTransport};
use dcode_core::opencode::OpenCode;
use dcode_core::{AgentEvent, Approval, Approver, Config};
use dcode_tools::ToolRegistry;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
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

    /// API wire protocol: openai, anthropic, or google.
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
    /// List models from OpenCode config.
    Models,
    /// Show resolved OpenCode settings (no secrets).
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
    },
    /// Review the current Git diff with the agent.
    Review {
        /// Git revision to diff against (default: HEAD).
        #[arg(long)]
        base: Option<String>,
    },
    /// List saved sessions in this workspace.
    Sessions,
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
    let opencode = dcode_core::opencode::load()?;

    match &args.command {
        Some(Command::Models) => {
            let config = dcode_core::opencode::require(opencode)?;
            for model in config.all_models() {
                println!("{model}");
            }
        }
        Some(Command::Config) => {
            let config = dcode_core::opencode::require(opencode)?;
            println!("{}", dcode_core::opencode::describe(&config)?);
            let reference = args
                .model
                .clone()
                .unwrap_or_else(|| format!("{}/{}", config.default_provider, config.default_model));
            let (model, base, key) = config.resolve(&reference);
            println!("requested: {reference}");
            println!("resolved model: {model}");
            println!(
                "resolved base url: {}",
                if base.is_empty() { "(unset)" } else { &base }
            );
            println!(
                "api key source: {}",
                if key.is_empty() {
                    "(none)"
                } else {
                    "opencode config"
                }
            );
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
            let mut config = make_config(&args, workspace, &opencode)?;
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
            let config = make_config(&args, workspace.clone(), &opencode)?;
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
            let config = make_config(&args, workspace.clone(), &opencode)?;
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
            let config = make_config(&args, workspace.clone(), &opencode)?;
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
            let config = make_config(&args, workspace.clone(), &opencode)?;
            let registry = ToolRegistry::new(workspace, config);
            println!(
                "{}",
                registry
                    .execute("lsp_formatting", &serde_json::json!({"path": path}))
                    .await?
            );
        }
        Some(Command::Symbols { query, server }) => {
            let config = make_config(&args, workspace.clone(), &opencode)?;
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
                    "index: {} files · {} updated · {} reused · {} removed · {} terms",
                    stats.files, stats.updated, stats.reused, stats.removed, stats.terms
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
        }) => {
            let config = make_config(&args, workspace, &opencode)?;
            run_batch(
                config,
                file,
                out.as_deref(),
                *stop_on_error,
                session.as_deref(),
            )
            .await?;
        }
        Some(Command::Review { base }) => {
            let config = make_config(&args, workspace, &opencode)?;
            run_review(config, base.as_deref(), opencode.clone()).await?;
        }
        Some(Command::Sessions) => {
            for name in Agent::list_sessions(&workspace)? {
                println!("{name}");
            }
        }
        Some(Command::Tui) => {
            let config = make_config(&args, workspace, &opencode)?;
            run_tui(config, opencode).await?;
        }
        None => {
            let config = make_config(&args, workspace, &opencode)?;
            if args.repl || !args.prompt.is_empty() {
                run_cli(config, &args.prompt, opencode).await?;
            } else {
                run_tui(config, opencode).await?;
            }
        }
    }
    Ok(())
}

fn run_init(workspace: &std::path::Path, force: bool) -> Result<()> {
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
    let marker = ".dcode/sessions/";
    let existing = std::fs::read_to_string(&ignore).unwrap_or_default();
    if !existing.contains(marker) {
        let mut next = existing;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(".dcode/sessions/\n.dcode/export.md\n.dcode/checkpoints/\n.dcode/updates/\n.dcode/index.json\n.dcode/processes/\n");
        std::fs::write(ignore, next)?;
        println!("updated .gitignore");
    }
    Ok(())
}

fn make_config(
    args: &Args,
    workspace: PathBuf,
    opencode: &Option<dcode_core::opencode::OpenCode>,
) -> Result<Config> {
    let reference = args
        .model
        .clone()
        .or_else(|| std::env::var("DCODE_MODEL").ok())
        .or_else(|| {
            opencode
                .as_ref()
                .map(|o| format!("{}/{}", o.default_provider, o.default_model))
        })
        .unwrap_or_else(|| "gpt-4o-mini".into());

    let (model, config_base, config_key) = opencode
        .as_ref()
        .map(|o| o.resolve(&reference))
        .unwrap_or_else(|| (reference.clone(), String::new(), String::new()));

    let base_url = args
        .base_url
        .clone()
        .or_else(|| std::env::var("DCODE_BASE_URL").ok())
        .or_else(|| (!config_base.is_empty()).then_some(config_base))
        .unwrap_or_else(|| "https://api.openai.com/v1".into());

    let api_key = args
        .api_key
        .clone()
        .or_else(|| std::env::var("DCODE_API_KEY").ok())
        .or_else(|| std::env::var("OPENAI_API_KEY").ok())
        .or_else(|| (!config_key.is_empty()).then_some(config_key))
        .unwrap_or_default();

    let settings = dcode_core::settings::load(&workspace)?;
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
        protocol: args
            .protocol
            .clone()
            .or(settings.protocol)
            .unwrap_or_else(|| "openai".into()),
        plan_mode: args.plan || settings.plan_mode.unwrap_or(false),
        sandbox_commands: args.sandbox || settings.sandbox_commands.unwrap_or(false),
    })
}

async fn run_batch(
    config: Config,
    file: &std::path::Path,
    out: Option<&std::path::Path>,
    stop_on_error: bool,
    session: Option<&str>,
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
    let mut results = Vec::new();
    let mut failed = 0usize;
    let mut shared_agent = if let Some(session) = session {
        if !config.persist_sessions {
            return Err(anyhow::anyhow!(
                "shared batch sessions require save_sessions=true"
            ));
        }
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
    for prompt in prompts {
        let result = if let Some(agent) = shared_agent.as_mut() {
            agent.run(&prompt).await
        } else {
            let mut run_config = config.clone();
            run_config.persist_sessions = false;
            cli_agent(run_config).run(&prompt).await
        };
        match result {
            Ok(text) => {
                results.push(serde_json::json!({"prompt": prompt, "ok": true, "text": text}))
            }
            Err(error) => {
                failed += 1;
                results.push(
                    serde_json::json!({"prompt": prompt, "ok": false, "error": error.to_string()}),
                );
                if stop_on_error {
                    break;
                }
            }
        }
    }
    let mut report = serde_json::json!({
        "total": results.len(),
        "passed": results.len().saturating_sub(failed),
        "failed": failed,
        "results": results,
    });
    if let Some(session_id) = session_id {
        report["session_id"] = serde_json::json!(session_id);
    }
    let body = serde_json::to_string_pretty(&report)?;
    match out {
        Some(path) => std::fs::write(path, body)?,
        None => println!("{body}"),
    }
    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn cli_agent(config: Config) -> Agent {
    let protocol = config.protocol.parse::<ApiProtocol>().unwrap_or_default();
    let transport = Box::new(HttpTransport::with_protocol(
        config.base_url.clone(),
        config.api_key.clone(),
        config.model.clone(),
        protocol,
    ));
    let (tx, _rx) = mpsc::unbounded_channel();
    Agent::new(config, transport, Arc::new(CliApprover), tx)
}

async fn run_review(config: Config, base: Option<&str>, opencode: Option<OpenCode>) -> Result<()> {
    let base = base.unwrap_or("HEAD");
    let output = ProcCommand::new("git")
        .args(["diff", base])
        .current_dir(&config.workspace)
        .output()?;
    let diff = String::from_utf8_lossy(&output.stdout).into_owned();
    if diff.trim().is_empty() {
        println!("no changes to review against {base}");
        return Ok(());
    }
    let prompt = format!(
        "Review this git diff against {base}. Prioritize correctness, regressions, security and missing tests. Cite file:line and keep the review actionable.\n\n{}",
        dcode_core::cap(&diff, 80_000)
    );
    run_cli(config, &[prompt], opencode).await
}

async fn run_cli(config: Config, prompt_args: &[String], opencode: Option<OpenCode>) -> Result<()> {
    let base = config.clone();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let protocol = config.protocol.parse::<ApiProtocol>().unwrap_or_default();
    let transport = Box::new(HttpTransport::with_protocol(
        config.base_url.clone(),
        config.api_key.clone(),
        config.model.clone(),
        protocol,
    ));
    let mut agent = Agent::new(config, transport, Arc::new(CliApprover), tx);
    let models = opencode
        .as_ref()
        .map(|o| o.all_models())
        .unwrap_or_default();
    agent.set_models(models);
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
            let consumed = apply_slash(slash, &mut agent, &opencode, &base, |text| {
                println!("{text}")
            })
            .await?;
            if consumed {
                if interactive && matches!(prompt.as_str(), "/quit" | "/exit") {
                    return Ok(());
                }
                continue;
            }
            if let Err(e) = agent.run(&prompt).await {
                eprintln!("error: {e}");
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

/// Shared slash-command dispatcher. Returns true when the input was consumed.
async fn apply_slash<F: Fn(String)>(
    outcome: SlashOutcome,
    agent: &mut Agent,
    opencode: &Option<OpenCode>,
    base: &Config,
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
            let (model, url, key) = opencode
                .as_ref()
                .map(|o| o.resolve(&reference))
                .unwrap_or_else(|| (reference.clone(), String::new(), String::new()));
            agent.set_model(&model, &url, &key);
            notify(format!("model → {model}"));
            Ok(true)
        }
        Config => {
            let mut text = match opencode {
                Some(o) => dcode_core::opencode::describe(o)?,
                None => "no opencode config found".into(),
            };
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

async fn run_tui(config: Config, opencode: Option<OpenCode>) -> Result<()> {
    let base = config.clone();
    let workspace = config.workspace.clone();
    let model = config.model.clone();
    let sessions = Agent::list_sessions(&workspace)?;
    let (tx, rx) = mpsc::unbounded_channel();
    let (approval_tx, approval_rx) = mpsc::unbounded_channel();
    let approver = Arc::new(dcode_tui::TuiApprover::new(tx.clone(), approval_rx));
    let protocol = config.protocol.parse::<ApiProtocol>().unwrap_or_default();
    let transport = Box::new(HttpTransport::with_protocol(
        config.base_url.clone(),
        config.api_key.clone(),
        config.model.clone(),
        protocol,
    ));
    let agent = Agent::new(config, transport, approver, tx.clone());
    let cancel = agent.canceller();
    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<String>();

    tokio::spawn(async move {
        let mut agent = agent;
        let models = opencode
            .as_ref()
            .map(|o| o.all_models())
            .unwrap_or_default();
        agent.set_models(models);
        let worker_tx = tx.clone();
        while let Some(input) = command_rx.recv().await {
            let outcome = agent.slash(&input);
            if let SlashOutcome::Theme(name) = &outcome {
                let _ = worker_tx.send(AgentEvent::Theme(name.clone()));
            }
            let consumed = apply_slash(outcome, &mut agent, &opencode, &base, |text| {
                let _ = worker_tx.send(AgentEvent::Notice(text));
            })
            .await
            .unwrap_or(false);
            if consumed {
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
