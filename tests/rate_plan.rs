//! The per-window `plan` of `--json` on the invented Codex limits fixture: the Codex `plan_type` on both windows.
use std::process::Command;

use serde_json::Value;

#[test]
fn codex_plan_is_on_both_windows_and_the_source_key_is_unchanged() {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--json", "--codex", "tests/fixtures/codex_limits"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let codex = &doc["rate_limits"]["codex"];
    assert_eq!(codex["primary"]["plan"], "plus");
    assert_eq!(codex["secondary"]["plan"], "plus");
    assert_eq!(codex["plan_type"], "plus");
    assert_eq!(codex["primary"]["used_percent"], 42.0);
    assert_eq!(doc["rate_limits"]["claude"], Value::Null);
    assert!(doc.get("rate_limit_accounts").is_none());
}
