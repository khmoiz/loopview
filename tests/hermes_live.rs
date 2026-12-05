//! `--watch --hermes` and `--mcp --hermes` on a synthetic Hermes db built in a temp folder per test. The schema is
//! copied from the real db; the rows are invented. Unix only: the tests drive the sqlite3 command, which the Windows
//! runners do not ship.
#![cfg(unix)]
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const SCHEMA: &str = include_str!("fixtures/hermes/schema.sql");

/// Invented rows: one with a provider (acme), one with a blank provider and a claude model (anthropic).
const ROWS: &str = "
INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, message_count, tool_call_count)
VALUES ('s-a', 'cli', 1700000000.0, 1700000100.0, 'claude-test-1', 'acme', 4, 2),
       ('s-c', 'cli', 1700000300.0, 1700000400.0, 'claude-test-2', '', 2, 0);
INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)
VALUES ('s-a', 'claude-test-1', 'acme', 100, 10, 5, 1),
       ('s-c', 'claude-test-2', '', 40, 4, 0, 0);
";

/// Builds the synthetic db in its own temp folder. `rows` is SQL run after the schema.
fn build_db(tag: &str, rows: &str) -> (PathBuf, PathBuf) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hermes-live-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    sqlite(&db, &format!("{SCHEMA}\n{rows}"));
    (dir, db)
}

/// Runs SQL against the db with the sqlite3 command (a writer, as Hermes is).
fn sqlite(db: &Path, sql: &str) {
    let mut child = Command::new("sqlite3").arg(db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "sqlite3 ran the SQL");
}

/// Kills the watch when the test ends, also on a panic: a child left running keeps the test's stderr open.
struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_new_row_gives_one_session_started_event() {
    let (home, db) = build_db("watch", "");
    let mut child = Kill(
        Command::new(BIN)
            .args(["--watch", "--json", "--hermes"])
            .arg(&db)
            .env("HOME", &home)
            .env("XDG_STATE_HOME", &home)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let out = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    // The watch takes its baseline read after it starts. A row written before that read is baseline, not news, so
    // write a new row each second until one event arrives, under one deadline. Each row gets its own id.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut event = None;
    let mut n = 0;
    while event.is_none() {
        assert!(Instant::now() < deadline, "no session_started before the deadline");
        sqlite(&db, &format!("INSERT INTO sessions (id, source, started_at, model, billing_provider) VALUES ('s-new-{n}', 'cli', 1700000000.0, 'gpt-test-1', 'globex');"));
        n += 1;
        let slice = (Instant::now() + Duration::from_secs(1)).min(deadline);
        while Instant::now() < slice {
            let Ok(line) = rx.recv_timeout(slice.saturating_duration_since(Instant::now())) else { break };
            let v: Value = serde_json::from_str(&line).expect("json line");
            if v["event"] == "session_started" {
                event = Some(v);
                break;
            }
        }
    }
    let event = event.expect("set by the loop");
    assert!(event["session"].as_str().is_some_and(|s| s.starts_with("s-new-")), "{event}");
    assert_eq!(event["source"], json!("hermes"));
}

#[test]
fn list_sessions_returns_the_hermes_sessions_with_provider_and_source() {
    let (_dir, db) = build_db("mcp", ROWS);
    let mut child = Command::new(BIN)
        .args(["--mcp", "--hermes"])
        .arg(&db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "list_sessions", "arguments": {"source": "hermes"}}});
    writeln!(child.stdin.take().unwrap(), "{call}").unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().expect("tool text");
    let body: Value = serde_json::from_str(text).expect("tool json");
    assert_eq!(body["total"], json!(2), "{body}");
    let by_id = |id: &str| body["sessions"].as_array().unwrap().iter().find(|s| s["id"] == id).cloned().expect(id);
    assert_eq!(by_id("s-a")["source"], json!("hermes"));
    assert_eq!(by_id("s-a")["provider"], json!("acme"));
    assert_eq!(by_id("s-c")["provider"], json!("anthropic"), "blank billing provider, claude model");
}

#[test]
fn a_db_path_that_is_not_utf8_gives_one_clear_line() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hermes-live-utf8-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join(std::ffi::OsStr::from_bytes(b"state-\xff.db"));
    let out = Command::new(BIN).args(["--plain", "--hermes"]).arg(&db).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = err.lines().collect();
    assert_eq!(lines.len(), 1, "one stderr line: {err}");
    assert!(lines[0].contains("not valid UTF-8"), "{err}");
}
