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
        text.contains(
            "first_pass acme/alpha: red last 0.33 1/3; all 0.33 1/3; escaped unknown; no verdict 0; top CHANGES role ui_ux (2)"
        ),
        "{text}"
    );
    assert!(text.contains("first_pass acme/beta: red last 0.50 1/2; all 0.50 1/2;"), "{text}");
    assert!(
        text.contains(
            "first_pass acme/gamma: red last 0.50 1/2; all 0.50 1/2; escaped unknown; no verdict 1; top CHANGES role ui_ux (1)"
        ),
        "{text}"
    );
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
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["repo"], "acme/alpha");
    assert_eq!(rows[0]["state"], "red");
    assert_eq!(rows[0]["top_role"], "ui_ux");
    assert_eq!(rows[0]["changes_by_role"]["ui_ux"], 2);
    assert_eq!(rows[2]["repo"], "acme/gamma");
    assert_eq!(rows[2]["no_verdict"], 1);
    assert_eq!(rows[2]["count"], 2);
    assert_eq!(v["first_pass"]["floor"], 0.9);
    assert_eq!(v["first_pass"]["malformed"], 1);
}

#[test]
fn mcp_health_has_first_pass_rows_only_with_a_verdict_file() {
    use std::io::Write;
    let health = |verdicts: &str| -> serde_json::Value {
        let mut child = Command::new(BIN)
            .args(["--mcp", "--demo"])
            .env("HOME", scratch("first-pass-home"))
            .env("FACTORY_VERDICTS", verdicts)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
            writeln!(
                stdin,
                r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"health","arguments":{{}}}}}}"#
            )
            .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let reply: serde_json::Value = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|r| r["id"] == 2)
            .expect("a reply to health");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let with = health(VERDICTS);
    assert_eq!(with["first_pass"]["rows"].as_array().map(Vec::len), Some(3));
    assert_eq!(with["first_pass"]["rows"][0]["state"], "red");
    let without = health("tests/fixtures/no_such_verdicts.jsonl");
    assert!(without.get("first_pass").is_none());
}

#[test]
fn mcp_health_reads_the_metrics_floor_and_the_default_without_it() {
    use std::io::Write;
    let health = |dir: &std::path::Path| -> serde_json::Value {
        let mut child = Command::new(BIN)
            .args(["--mcp", "--claude-code", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claude_code")])
            .current_dir(dir)
            .env("HOME", scratch("first-pass-home"))
            .env("FACTORY_VERDICTS", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_sixty.jsonl"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
            writeln!(
                stdin,
                r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"health","arguments":{{}}}}}}"#
            )
            .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let reply: serde_json::Value = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|r| r["id"] == 2)
            .expect("a reply to health");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    // A 0.6 row passes the floor when the metrics file sets first_pass good 0.5, but stays amber: no escaped data ...
    // MCP has no --file: it reads the default metrics file under the working directory, as --plain does without --file.
    let set_dir = scratch("mcp-floor-set");
    std::fs::create_dir_all(set_dir.join("runs/loop/metrics")).unwrap();
    std::fs::copy("tests/fixtures/metrics_floor_05.json", set_dir.join("runs/loop/metrics/latest.json")).unwrap();
    let set = health(&set_dir);
    assert_eq!(set["first_pass"]["floor"], 0.5);
    assert_eq!(set["first_pass"]["rows"][0]["last_rate"], 0.6);
    assert_eq!(set["first_pass"]["rows"][0]["state"], "amber");
    // ... and red with no metrics file: the owner floor 0.9.
    let unset_dir = scratch("mcp-floor-unset");
    let _ = std::fs::remove_file(unset_dir.join("runs/loop/metrics/latest.json"));
    let unset = health(&unset_dir);
    assert_eq!(unset["first_pass"]["floor"], 0.9);
    assert_eq!(unset["first_pass"]["rows"][0]["state"], "red");
}

#[test]
fn json_has_no_first_pass_key_without_a_verdict_file() {
    let out = run(&["--demo", "--json"], "tests/fixtures/no_such_verdicts.jsonl");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.get("first_pass").is_none());
}

const ESCAPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_escaped.jsonl");

#[test]
fn plain_shows_escaped_2_and_unknown_is_not_green() {
    let out = run(&["--plain", "--file", GOOD], ESCAPED);
    let text = String::from_utf8(out.stdout).unwrap();
    // Two Fixes-PR lines; PR 1 (old, no field) and PR 2 (null) count 0. All pass, escaped known: green.
    assert!(text.contains("first_pass acme/esc: green last 1.00 4/4; all 1.00 4/4; escaped 2 of 3;"), "{text}");
    // No PR with the field: unknown, and a full pass is not green.
    assert!(text.contains("first_pass acme/old: amber last 1.00 1/1; all 1.00 1/1; escaped unknown;"), "{text}");
}

#[test]
fn json_has_the_escaped_field() {
    let out = run(&["--demo", "--json"], ESCAPED);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = v["first_pass"]["rows"].as_array().expect("first_pass.rows");
    assert_eq!((rows[0]["repo"].as_str(), &rows[0]["escaped"]), (Some("acme/esc"), &serde_json::json!(2)));
    assert_eq!((rows[1]["escaped"].is_null(), rows[1]["state"].as_str()), (true, Some("amber")));
}
