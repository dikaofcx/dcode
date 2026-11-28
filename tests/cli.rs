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
