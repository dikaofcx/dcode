use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_dcode"))
}

#[test]
fn version_reports_brand_and_semver() {
    let out = bin().arg("--version").output().expect("run dcode");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("dcode "));
    assert!(text.trim().split('.').count() == 3);
}

#[test]
fn harness_examples_pass() {
    let root = env!("CARGO_MANIFEST_DIR");
    let out = bin()
        .args(["harness", "--file", "examples/cases.json", "--jobs", "2"])
        .current_dir(root)
        .output()
        .expect("run harness");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("11/11"), "harness output: {text}");
}

#[test]
fn run_help_documents_shared_session_mode() {
    let out = bin()
        .args(["run", "--help"])
        .output()
        .expect("show run help");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("--session"), "run help: {text}");
    assert!(text.contains("latest"), "run help: {text}");
    assert!(text.contains("--resume-batch"), "run help: {text}");
    assert!(text.contains("--retry-interrupted"), "run help: {text}");
}

#[test]
fn init_scaffolds_workspace() {
    let root = std::env::temp_dir().join(format!("dcode_init_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(".gitignore"), ".dcode/sessions/\n").unwrap();
    let config_home = root.join("home");
    let out = bin()
        .arg("init")
        .env("DCODE_HOME", &config_home)
        .current_dir(&root)
        .output()
        .expect("run init");
    assert!(out.status.success());
    assert!(root.join(".dcode/config.json").exists());
    assert!(config_home.join("dcode.json").exists());
    assert_eq!(
        std::fs::read_to_string(config_home.join("dcode.json")).unwrap(),
        include_str!("../examples/dcode.json")
    );
    assert!(root.join(".dcode/memory.md").exists());
    assert!(root.join("AGENTS.md").exists());
    assert!(std::fs::read_to_string(root.join(".gitignore"))
        .unwrap()
        .contains(".dcode/batches/"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn init_force_recovers_corrupt_project_config() {
    let root = std::env::temp_dir().join(format!("dcode_init_force_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".dcode")).unwrap();
    std::fs::write(root.join(".dcode/config.json"), "{invalid json").unwrap();
    let config_home = root.join("home");
    let out = bin()
        .args(["init", "--force"])
        .env("DCODE_HOME", &config_home)
        .current_dir(&root)
        .output()
        .expect("run init --force");
    assert!(
        out.status.success(),
        "init --force failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".dcode/config.json")).unwrap(),
        "{\n  \"auto_approve\": false,\n  \"save_sessions\": true\n}\n"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn completions_render_for_bash() {
    let out = bin()
        .args(["completions", "bash"])
        .output()
        .expect("run completions");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("_dcode"));
}

#[test]
fn completions_work_with_corrupt_project_config() {
    let root =
        std::env::temp_dir().join(format!("dcode_completions_corrupt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".dcode")).unwrap();
    std::fs::write(root.join(".dcode/config.json"), "{invalid json").unwrap();
    let out = bin()
        .args(["completions", "bash"])
        .env("DCODE_HOME", root.join("home"))
        .current_dir(&root)
        .output()
        .expect("run completions with corrupt project config");
    assert!(
        out.status.success(),
        "completions failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("_dcode"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_invalid_base_ref_fails_and_shows_git_stderr() {
    let root = std::env::temp_dir().join(format!("dcode_review_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .unwrap();
    assert!(init.success());
    let out = bin()
        .args(["review", "--base", "missing-ref-for-regression-test"])
        .current_dir(&root)
        .output()
        .expect("run review with invalid ref");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("git diff against missing-ref-for-regression-test failed"),
        "{stderr}"
    );
    assert!(stderr.contains("unknown revision"), "{stderr}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_rejects_git_option_injection_without_modifying_target() {
    let root = std::env::temp_dir().join(format!(
        "dcode_review_option_injection_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&workspace)
        .status()
        .unwrap();
    assert!(init.success());

    let target = root.join("protected.txt");
    let original = "preserve this file\n";
    std::fs::write(&target, original).unwrap();
    let malicious_base = format!("--output={}", target.display());
    let base_arg = format!("--base={malicious_base}");
    let out = bin()
        .args(["review", base_arg.as_str()])
        .current_dir(&workspace)
        .output()
        .expect("run review with option-like base");

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid base revision"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), original);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn models_and_config_use_dcode_settings_and_redact_secrets() {
    let root = std::env::temp_dir().join(format!("dcode_models_{}", std::process::id()));
    let home = root.join("config");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(home.as_path()).unwrap();
    std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
    std::fs::write(home.join("dcode.json"), r#"{
      "model":"acme/secret-model",
      "providers":{"acme":{"base_url":"https://example.test/v1","api_key":"TOP_SECRET","models":["secret-model"]}}
    }"#).unwrap();
    let models = bin()
        .arg("models")
        .env("DCODE_HOME", &home)
        .current_dir(&workspace)
        .output()
        .unwrap();
    assert!(models.status.success());
    assert_eq!(
        String::from_utf8_lossy(&models.stdout).trim(),
        "acme/secret-model"
    );
    let config = bin()
        .arg("config")
        .env("DCODE_HOME", &home)
        .current_dir(&workspace)
        .output()
        .unwrap();
    assert!(config.status.success());
    let text = String::from_utf8_lossy(&config.stdout);
    assert!(text.contains("[REDACTED]"), "{text}");
    assert!(!text.contains("TOP_SECRET"), "secret leaked: {text}");
    assert!(text.contains("https://example.test/v1"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn goal_over_limit_returns_failure_and_does_not_write() {
    let root = std::env::temp_dir().join(format!("dcode_goal_limit_{}", std::process::id()));
    let workspace = root.join("workspace");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&workspace).unwrap();
    let text = "x".repeat(4_001);
    let out = bin()
        .arg("goal")
        .arg(text)
        .env("DCODE_HOME", root.join("home"))
        .current_dir(&workspace)
        .output()
        .expect("run over-limit goal");

    assert!(!out.status.success(), "over-limit goal exited successfully");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("goal too long"), "{stderr}");
    assert!(!workspace.join(".dcode/goal.md").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn goal_limit_counts_unicode_characters_not_utf8_bytes() {
    let root = std::env::temp_dir().join(format!("dcode_goal_unicode_{}", std::process::id()));
    let workspace = root.join("workspace");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&workspace).unwrap();
    let text = "🦊".repeat(1_500);
    let out = bin()
        .arg("goal")
        .arg(&text)
        .env("DCODE_HOME", root.join("home"))
        .current_dir(&workspace)
        .output()
        .expect("run Unicode goal");

    assert!(
        out.status.success(),
        "valid Unicode goal rejected: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(workspace.join(".dcode/goal.md")).unwrap(),
        format!("{text}\n")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn goal_refuses_symlinked_storage_without_modifying_targets() {
    use std::os::unix::fs::symlink;

    let root = std::env::temp_dir().join(format!("dcode_goal_symlink_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let workspace = root.join("workspace");
    let outside = root.join("outside");
    std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let outside_goal = outside.join("goal.md");
    std::fs::write(&outside_goal, "preserve this goal\n").unwrap();
    let goal_link = workspace.join(".dcode/goal.md");
    symlink(&outside_goal, &goal_link).unwrap();
    let out = bin()
        .args(["goal", "overwrite attempt"])
        .current_dir(&workspace)
        .output()
        .expect("run goal against symlinked file");
    assert!(!out.status.success(), "symlinked goal file was accepted");
    assert_eq!(
        std::fs::read_to_string(&outside_goal).unwrap(),
        "preserve this goal\n"
    );
    assert!(std::fs::symlink_metadata(&goal_link)
        .unwrap()
        .file_type()
        .is_symlink());

    std::fs::remove_file(&goal_link).unwrap();
    std::fs::remove_dir(workspace.join(".dcode")).unwrap();
    symlink(&outside, workspace.join(".dcode")).unwrap();
    let out = bin()
        .args(["goal", "overwrite attempt"])
        .current_dir(&workspace)
        .output()
        .expect("run goal against symlinked storage directory");
    assert!(
        !out.status.success(),
        "symlinked .dcode directory was accepted"
    );
    assert_eq!(
        std::fs::read_to_string(&outside_goal).unwrap(),
        "preserve this goal\n"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn goal_clear_rejects_text_and_preserves_existing_goal() {
    let root =
        std::env::temp_dir().join(format!("dcode_goal_clear_conflict_{}", std::process::id()));
    let workspace = root.join("workspace");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
    let goal_path = workspace.join(".dcode/goal.md");
    let original = "existing goal\n";
    std::fs::write(&goal_path, original).unwrap();

    let out = bin()
        .args(["goal", "Ship the release", "--clear"])
        .env("DCODE_HOME", root.join("home"))
        .current_dir(&workspace)
        .output()
        .expect("run conflicting goal command");
    let exists = goal_path.exists();
    let remaining = std::fs::read_to_string(&goal_path).ok();
    let _ = std::fs::remove_dir_all(&root);

    assert!(
        !out.status.success(),
        "conflicting goal input should be rejected; stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(remaining.as_deref(), Some(original));
    assert!(exists, "existing goal was deleted by conflicting input");
}
