//! `loopview --check --usage` on synthetic folders: HOME and the events file point into a temp dir, so the
//! owner's real data is never read.
use std::path::PathBuf;
use std::process::Command;

/// A fresh temp home with a Codex sessions folder and an empty events file.
fn home(tag: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("loopview-usage-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".codex/sessions/2026/12/04")).expect("sessions dir");
    std::fs::write(home.join("events.jsonl"), "").expect("events");
    home
}

fn run_usage(home: &PathBuf) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--check", "--usage"])
        .env("HOME", home)
        .env("LOOPVIEW_EVENTS", home.join("events.jsonl"))
        .output()
        .expect("run loopview");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Empty folders: no windows, no Codex db. The source lines still print, and exit is 0 (no data is not an error).
#[test]
fn empty_home_prints_no_data_and_both_source_lines() {
    let h = home("empty");
    let (ok, text) = run_usage(&h);
    assert!(ok, "exit must be 0 on no data: {text}");
    assert!(
        text.contains("window echo: 0/0 match (no data), target 100%: no data, same source, not independent"),
        "{text}"
    );
    assert!(text.contains("codex parse: no codex db"), "{text}");
    assert!(text.contains("hermes: same source, not independent"), "{text}");
    assert!(text.contains("claude-code: no independent source"), "{text}");
}

/// Two Codex sessions. t1 has tokens_used within 1 % of its count; t2 is 10 % above its count (outside 1 %).
/// Its rollout has one token_count window that the viewer shows and that the newest-snapshot scan also finds.
#[cfg(unix)]
#[test]
fn codex_parse_within_and_outside_one_percent_and_window_echo() {
    let h = home("codex");
    let day = h.join(".codex/sessions/2026/12/04");
    let rec =
        |ts: &str, kind: &str, payload: &str| format!(r#"{{"timestamp":"{ts}","type":"{kind}","payload":{payload}}}"#);
    let limits = r#"{"type":"token_count","rate_limits":{"plan_type":"plus","rate_limit_reached_type":null,"primary":{"used_percent":10.0,"window_minutes":300,"resets_at":4102444800},"secondary":null}}"#;
    let usage = |resp: &str| {
        rec(
            "2026-12-04T10:00:00Z",
            "token_usage_record",
            &format!(r#"{{"response_id":"{resp}","usage":{{"input_tokens":1000,"output_tokens":100}}}}"#),
        )
    };
    // Synthetic: loopview total 1100 for each session.
    let t1 = [
        rec("2026-12-04T09:59:00Z", "session_meta", r#"{"id":"t1"}"#),
        usage("r1"),
        rec("2026-12-04T10:00:01Z", "event_msg", limits),
    ];
    let t2 = [rec("2026-12-04T09:59:00Z", "session_meta", r#"{"id":"t2"}"#), usage("r2")];
    std::fs::write(day.join("rollout-t1.jsonl"), t1.join("\n") + "\n").expect("t1");
    std::fs::write(day.join("rollout-t2.jsonl"), t2.join("\n") + "\n").expect("t2");

    // Codex's own db: t1 tokens_used 1105 (0.45 % above), t2 tokens_used 1210 (about 10 % above loopview).
    let db = h.join(".codex/state_5.sqlite");
    let sql = "CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER NOT NULL DEFAULT 0); \
               INSERT INTO threads VALUES ('t1', 1105), ('t2', 1210);";
    let made = Command::new("sqlite3").arg(&db).arg(sql).status().expect("sqlite3 on PATH");
    assert!(made.success());

    let (ok, text) = run_usage(&h);
    assert!(ok, "a low number must not fail the run: {text}");
    assert!(
        text.contains("window echo: 1/1 match (100.0%), target 100%: on target, same source, not independent"),
        "{text}"
    );
    assert!(
        text.contains("codex parse: 1/2 sessions within 1% of Codex tokens_used (50.0%), same source, not independent"),
        "{text}"
    );
    // loopview 2200 over tokens_used 2315.
    assert!(text.contains("codex token ratio (loopview / tokens_used): 0.950, same source, not independent"), "{text}");
    assert!(text.contains("codex sessions with no db row: 0"), "{text}");
    // Fixture: the per-response sum is 2200 (both sessions have only per-response records), so it reads 100.0%.
    assert!(text.contains("codex per-response sum: 100.0% of the running total"), "{text}");
    let _ = std::fs::remove_dir_all(&h);
}

/// A db that is not sqlite is a parse error: exit 1, nothing read.
#[cfg(unix)]
#[test]
fn unreadable_codex_db_is_a_parse_error_exit_one() {
    let h = home("badb");
    std::fs::write(h.join(".codex/state_5.sqlite"), "not a database").expect("db");
    let (ok, _) = run_usage(&h);
    assert!(!ok, "an unreadable db must exit 1");
    let _ = std::fs::remove_dir_all(&h);
}
