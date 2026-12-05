//! `rate_limit_accounts` and the per-window `account` and `plan` of `--json`, on the invented Codex limits fixture.
//! The source gives no account key, so the account is null and the one entry is the unknown-account entry.
use std::process::Command;

use serde_json::Value;

#[test]
fn codex_limits_give_one_unknown_account_entry_and_keep_the_source_key() {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--json", "--codex", "tests/fixtures/codex_limits"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let accounts = doc["rate_limit_accounts"].as_array().expect("rate_limit_accounts list");
    assert_eq!(accounts.len(), 1, "{doc}");
    let e = &accounts[0];
    assert_eq!(
        (&e["provider"], &e["tool"], &e["account"], &e["plan_type"]),
        (&"openai".into(), &"codex".into(), &Value::Null, &"plus".into())
    );
    assert_eq!(e["primary"]["account"], Value::Null);
    assert_eq!(e["primary"]["plan"], "plus");
    // The source key is unchanged: the newest snapshot of the source, as before.
    assert_eq!(doc["rate_limits"]["codex"]["plan_type"], "plus");
    assert_eq!(doc["rate_limits"]["codex"]["primary"]["used_percent"], 42.0);
    assert!(doc["rate_limits"].get("account").is_none());
}
