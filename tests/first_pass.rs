//! First-pass rows from the review gate's verdict file. Invented fixtures; HOME and FACTORY_VERDICTS point to temp folders.
use std::path::PathBuf;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const GOOD: &str = "tests/fixtures/metrics_good.json";
const VERDICTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_synthetic.jsonl");

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str], verdicts: &str) -> std::process::Output {
    let home = scratch("first-pass-home");
    Command::new(BIN)
        .env("HOME", &home)
        .env("FACTORY_VERDICTS", verdicts)
        .env("LOOPVIEW_ACTIONS_CONFIG", "tests/fixtures/no_such_actions.toml")
        .env("LOOPVIEW_ACTIONS_LOG", scratch("first-pass-actions.log"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn plain_has_one_row_per_repo_with_rates_and_top_role() {
    let out = run(&["--plain", "--file", GOOD], VERDICTS);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("first_pass acme/alpha: red last 0.33 1/3; all 0.33 1/3; top CHANGES role ui_ux (2)"),
        "{text}"
    );
    assert!(text.contains("first_pass acme/beta: red last 0.50 1/2; all 0.50 1/2;"), "{text}");
    assert!(text.contains("first_pass lines skipped: 1"), "{text}");
    assert!(text.contains("First pass data age:"), "{text}");
}

#[test]
fn plain_escapes_a_hostile_role_name() {
    let out = run(&["--plain", "--file", GOOD], VERDICTS);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains('\u{1b}'), "raw ESC in plain output");
    assert!(text.contains(r"top CHANGES role ui\u{1b}[31mevil (1)"), "{text}");
}

#[test]
fn missing_verdict_file_prints_as_on_main() {
    let with_missing = run(&["--plain", "--file", GOOD], "tests/fixtures/no_such_verdicts.jsonl");
    let text = String::from_utf8(with_missing.stdout).unwrap();
    assert_eq!(with_missing.status.code(), Some(0));
    assert!(!text.contains("First pass"), "{text}");
    assert!(text.starts_with("Overall health: red."), "{text}");
}

#[test]
fn json_has_first_pass_rows_with_red_state() {
    let out = run(&["--demo", "--json"], VERDICTS);
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = v["first_pass"]["rows"].as_array().expect("first_pass.rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["repo"], "acme/alpha");
    assert_eq!(rows[0]["state"], "red");
    assert_eq!(rows[0]["top_role"], "ui_ux");
    assert_eq!(rows[0]["changes_by_role"]["ui_ux"], 2);
    assert_eq!(v["first_pass"]["floor"], 0.9);
    assert_eq!(v["first_pass"]["malformed"], 1);
}

#[test]
fn json_has_no_first_pass_key_without_a_verdict_file() {
    let out = run(&["--demo", "--json"], "tests/fixtures/no_such_verdicts.jsonl");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.get("first_pass").is_none());
}
