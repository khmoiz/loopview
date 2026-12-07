//! `loopview --check --hermes`: ended sessions give one count line, not one line each. Synthetic db, invented rows.
#![cfg(unix)]
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const SCHEMA: &str = include_str!("fixtures/hermes/schema.sql");

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Three ended sessions and one running session with recent activity.
fn build_db(tag: &str) -> PathBuf {
    let t = now();
    let rows = format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, message_count, tool_call_count, last_activity_at) VALUES \
         ('e-1', 'cli', {a}.0, {b}.0, 'claude-test-1', 'acme', 2, 0, {b}.0), \
         ('e-2', 'cli', {c}.0, {d}.0, 'claude-test-1', 'acme', 2, 0, {d}.0), \
         ('e-3', 'cli', {e}.0, {f}.0, 'gpt-test-1', 'globex', 2, 0, {f}.0), \
         ('r-1', 'cli', {g}.0, NULL, 'gpt-test-1', 'globex', 4, 1, {h}.0), \
         ('n-1', 'cli', {g}.0, NULL, 'gpt-test-1', 'globex', 1, 0, NULL);",
        a = t - 5000,
        b = t - 4000,
        c = t - 3000,
        d = t - 2500,
        e = t - 2000,
        f = t - 1500,
        g = t - 60,
        h = t - 30,
    );
    let dir = std::env::temp_dir().join(format!("loopview-check-gone-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(format!("{SCHEMA}\n{rows}\n").as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "sqlite3 built the synthetic db");
    db
}

fn check_hermes(db: &PathBuf) -> (Option<i32>, String) {
    let out = Command::new(BIN)
        .env("LOOPVIEW_ACTIONS_CONFIG", "tests/fixtures/no_such_actions.toml")
        .env("LOOPVIEW_ACTIONS_LOG", concat!(env!("CARGO_TARGET_TMPDIR"), "/check-gone-actions.log"))
        .args(["--check", "--hermes"])
        .arg(db)
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn ended_sessions_give_one_count_line_and_running_keeps_its_line() {
    let db = build_db("count");
    let (code, out) = check_hermes(&db);
    assert_eq!(code, Some(0), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("hermes:"), "summary first:\n{out}");
    assert!(lines.contains(&"sessions gone: 3"), "{out}");
    assert_eq!(lines.iter().filter(|l| l.starts_with("session ")).count(), 1, "{out}");
    assert!(lines.iter().any(|l| l.starts_with("session r-1") && l.ends_with(": alive")), "{out}");
    assert!(!out.contains(": gone"), "no per-session gone line:\n{out}");
    assert!(lines.contains(&"sessions no data: 1"), "a no-data session is counted, never dropped:\n{out}");
}
