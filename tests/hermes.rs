//! Hermes state DB ingest on a synthetic db built in a temp dir. The schema is copied from the real db; the rows are invented.
//! Unix only: the tests drive the sqlite3 command, which the Windows runners do not ship.
#![cfg(unix)]
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use loopview::claude::Source;
use loopview::hermes;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const SCHEMA: &str = include_str!("fixtures/hermes/schema.sql");

/// Invented rows. Two providers (acme, globex), one blank provider with a claude model, one unknown model,
/// and one subagent (`s-sub`) whose parent is `s-a`.
const ROWS: &str = "
INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, parent_session_id, message_count, tool_call_count)
VALUES ('s-a', 'cli', 1700000000.0, 1700000100.0, 'claude-test-1', 'acme', NULL, 4, 2),
       ('s-b', 'cli', 1700000200.0, NULL, 'gpt-test-1', 'globex', NULL, 6, 3),
       ('s-c', 'cli', 1700000300.0, 1700000400.0, 'claude-test-2', '', NULL, 2, 0),
       ('s-d', 'cli', 1700000500.0, 1700000600.0, 'unknown-model', NULL, NULL, 2, 0),
       ('s-sub', 'cli', 1700000050.0, 1700000070.0, 'claude-test-1', 'acme', 's-a', 1, 0);
INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)
VALUES ('s-a', 'claude-test-1', 'acme', 100, 10, 5, 1),
       ('s-b', 'gpt-test-1', 'globex', 300, 30, 0, 0),
       ('s-c', 'claude-test-2', '', 40, 4, 0, 0),
       ('s-d', 'unknown-model', '', 7, 1, 0, 0),
       ('s-sub', 'claude-test-1', 'acme', 50, 5, 0, 0);
";

/// Builds the synthetic db in its own temp folder. `rows` is SQL run after the schema.
fn build_db(tag: &str, rows: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-hermes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(format!("{SCHEMA}\n{rows}").as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "sqlite3 built the synthetic db");
    db
}

fn session<'a>(sessions: &'a [loopview::claude::Session], id: &str) -> &'a loopview::claude::Session {
    sessions.iter().find(|s| s.id == id).expect("session in the synthetic db")
}

#[test]
fn two_providers_give_two_provider_totals() {
    let db = build_db("totals", ROWS);
    let i = hermes::read_db(&db).expect("db reads");
    // Each row counts once: acme holds s-a and s-sub, globex holds s-b.
    let total =
        |p: &str| -> u64 { i.sessions.iter().filter(|s| s.provider.as_deref() == Some(p)).map(|s| s.tokens_in).sum() };
    // Tokens are input plus cache read plus cache write (see hermes.rs).
    assert_eq!(total("acme"), 156);
    assert_eq!(total("globex"), 300);
    assert!(i.sessions.iter().all(|s| s.source == Source::Hermes));
}

#[test]
fn blank_provider_with_a_claude_model_maps_to_anthropic() {
    let db = build_db("blank", ROWS);
    let i = hermes::read_db(&db).expect("db reads");
    assert_eq!(session(&i.sessions, "s-c").provider.as_deref(), Some("anthropic"));
}

#[test]
fn unknown_model_with_no_provider_keeps_provider_null() {
    let db = build_db("unknown", ROWS);
    let i = hermes::read_db(&db).expect("db reads");
    assert_eq!(session(&i.sessions, "s-d").provider, None);
}

#[test]
fn subagent_keeps_its_own_row_and_is_not_summed_into_the_parent() {
    let db = build_db("sub", ROWS);
    let i = hermes::read_db(&db).expect("db reads");
    let parent = session(&i.sessions, "s-a");
    let sub = session(&i.sessions, "s-sub");
    assert_eq!(sub.parent_id.as_deref(), Some("s-a"));
    assert_eq!(sub.tokens_in, 50);
    assert_eq!(parent.tokens_in, 106, "the parent holds only its own usage rows");
    assert_eq!(parent.parent_id, None);
}

#[test]
fn hermes_keeps_the_four_kinds_apart_per_session() {
    let db = build_db("kinds", ROWS);
    let i = hermes::read_db(&db).expect("db reads");
    // s-a: input 100, cache read 5, cache write 1, output 10. Its tokens_in is the sum of the three input kinds.
    let a = session(&i.sessions, "s-a");
    assert_eq!(
        (a.input_tokens, a.cache_read_tokens, a.cache_write_tokens, a.output_tokens),
        (Some(100), Some(5), Some(1), Some(10))
    );
    assert_eq!((a.tokens_in, a.tokens_out), (106, 10));
    assert_eq!(a.input_tokens.unwrap() + a.cache_read_tokens.unwrap() + a.cache_write_tokens.unwrap(), a.tokens_in);
    // s-b has no cache: the kinds are known and zero, not null.
    let b = session(&i.sessions, "s-b");
    assert_eq!(
        (b.input_tokens, b.cache_read_tokens, b.cache_write_tokens, b.output_tokens),
        (Some(300), Some(0), Some(0), Some(30))
    );
}

#[test]
fn missing_db_gives_one_clear_stderr_line_and_no_crash() {
    let out = Command::new(BIN)
        .args(["--hermes", "/nonexistent/loopview-test/state.db", "--json"])
        .output()
        .expect("loopview runs");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(lines[0].starts_with("loopview:") && lines[0].contains("Hermes"), "{err}");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn json_names_the_hermes_tool_and_provider() {
    let db = build_db("json", ROWS);
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--json").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let rows = v["sessions"].as_array().expect("sessions");
    let a = rows.iter().find(|r| r["id"] == "s-a").expect("s-a");
    assert_eq!((a["source"].as_str(), a["provider"].as_str()), (Some("hermes"), Some("acme")));
}

#[test]
fn missing_sqlite3_gives_one_clear_stderr_line_and_no_crash() {
    let db = build_db("nosqlite", ROWS);
    // An empty folder as PATH: the sqlite3 command cannot be found.
    let empty = db.parent().unwrap().join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let out = Command::new(BIN)
        .env("PATH", &empty)
        .args(["--hermes"])
        .arg(&db)
        .arg("--json")
        .output()
        .expect("loopview runs");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines, ["loopview: --hermes needs the sqlite3 command on PATH"], "{err}");
    assert_eq!(out.status.code(), Some(0));
}

/// Reasoning is a subset of output (Hermes `usage_pricing.py`: output read as is, reasoning from its details, and
/// its CLI labels it `label_reasoning_subset`). loopview adds it to nothing: output stays 100.
#[test]
fn reasoning_tokens_are_inside_output_and_not_added() {
    let rows = "INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, message_count, tool_call_count) \
                VALUES ('s-r', 'cli', 1700000000.0, 1700000010.0, 'gpt-test-1', 'globex', 1, 0);\
                INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens, output_tokens, reasoning_tokens) \
                VALUES ('s-r', 'gpt-test-1', 'globex', 10, 100, 40);";
    let db = build_db("reasoning", rows);
    let i = hermes::read_db(&db).expect("db reads");
    let r = session(&i.sessions, "s-r");
    assert_eq!((r.output_tokens, r.tokens_out), (Some(100), 100), "reasoning 40 must not be added to output 100");
}
