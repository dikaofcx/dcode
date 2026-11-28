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
    assert!(text.contains("10/10"), "harness output: {text}");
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
    let out = bin()
        .arg("init")
        .current_dir(&root)
        .output()
        .expect("run init");
    assert!(out.status.success());
    assert!(root.join(".dcode/config.json").exists());
    assert!(root.join(".dcode/memory.md").exists());
    assert!(root.join("AGENTS.md").exists());
    assert!(std::fs::read_to_string(root.join(".gitignore"))
        .unwrap()
        .contains(".dcode/batches/"));
    let _ = std::fs::remove_dir_all(&root);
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
