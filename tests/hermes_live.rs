//! `--watch --hermes` and `--mcp --hermes` on a synthetic Hermes db built in a temp folder per test. The schema is
//! copied from the real db; the rows are invented. Unix only: the tests drive the sqlite3 command, which the Windows
//! runners do not ship.
#![cfg(unix)]
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

/// Starts `--watch --json --hermes DB` in `cwd`. Stdout and stderr go to one file, so their order is kept.
fn start_watch(cwd: &Path, db_arg: &Path, out: &Path) -> Kill {
    let f = std::fs::File::create(out).unwrap();
    Kill(
        Command::new(BIN)
            .args(["--watch", "--json", "--hermes"])
            .arg(db_arg)
            .current_dir(cwd)
            .env("HOME", cwd)
            .env("XDG_STATE_HOME", cwd)
            .stdout(f.try_clone().unwrap())
            .stderr(f)
            .spawn()
            .unwrap(),
    )
}

/// The output file text once `found` holds, or None at `until`. Polls the file every 20 ms.
fn wait_text(out: &Path, until: Instant, found: impl Fn(&str) -> bool) -> Option<String> {
    loop {
        let text = std::fs::read_to_string(out).unwrap_or_default();
        if found(&text) {
            return Some(text);
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn started_for(text: &str, prefix: &str) -> Option<Value> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["event"] == "session_started" && v["session"].as_str().is_some_and(|s| s.starts_with(prefix)))
}

/// Writes one new row per second until the watch reports a `session_started` for it, under one 20 s deadline.
/// The watch takes its baseline read after it starts, so a row written before that read is baseline, not news.
fn insert_until_started(db: &Path, out: &Path, prefix: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut n = 0;
    loop {
        assert!(Instant::now() < deadline, "no session_started for {prefix} before the deadline");
        sqlite(
            db,
            &format!("INSERT INTO sessions (id, source, started_at, model, billing_provider) VALUES ('{prefix}{n}', 'cli', 1700000000.0, 'gpt-test-1', 'globex');"),
        );
        n += 1;
        let slice = (Instant::now() + Duration::from_secs(1)).min(deadline);
        if let Some(text) = wait_text(out, slice, |t| started_for(t, prefix).is_some()) {
            return started_for(&text, prefix).unwrap();
        }
    }
}

#[test]
fn a_new_row_gives_one_session_started_event() {
    let (dir, db) = build_db("watch", "");
    let out = dir.join("out.txt");
    let _watch = start_watch(&dir, &db, &out);
    let event = insert_until_started(&db, &out, "s-new-");
    assert_eq!(event["source"], json!("hermes"));
}

#[test]
fn a_relative_db_path_gives_the_same_event() {
    let (dir, db) = build_db("relative", "");
    let out = dir.join("out.txt");
    // The watch runs in the db's folder and gets the bare name `state.db`.
    let _watch = start_watch(&dir, Path::new("state.db"), &out);
    let event = insert_until_started(&db, &out, "rel-");
    assert_eq!(event["source"], json!("hermes"));
}

#[test]
fn a_symlinked_db_path_gives_the_same_event() {
    let (dir, db) = build_db("symlink", "");
    let links = dir.join("links");
    std::fs::create_dir_all(&links).unwrap();
    // The link sits in another folder: the watch must follow it to the real file's folder.
    symlink(&db, links.join("state.db")).unwrap();
    let out = dir.join("out.txt");
    let _watch = start_watch(&dir, &links.join("state.db"), &out);
    let event = insert_until_started(&db, &out, "sym-");
    assert_eq!(event["source"], json!("hermes"));
}

#[test]
fn a_bad_db_warns_once_not_on_every_write() {
    let (dir, db) = build_db("warn", "");
    let out = dir.join("out.txt");
    let _watch = start_watch(&dir, &db, &out);
    insert_until_started(&db, &out, "w-");
    // Three failing writes. Reads can merge, so the count of warnings is the check, not the count of reads.
    for _ in 0..3 {
        std::fs::write(&db, b"not a database\n").unwrap();
    }
    let until = Instant::now() + Duration::from_secs(20);
    wait_text(&out, until, |t| t.contains("cannot read Hermes db")).expect("the first warning prints");
    // Recover: a new db with one row. The watch reports it, so every failing read before it is in the file.
    std::fs::remove_file(&db).unwrap();
    // The WAL and shared-memory files belong to the old db: remove them too, or sqlite3 rejects the new db.
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{side}", db.display()));
    }
    sqlite(
        &db,
        &format!("{SCHEMA}\nINSERT INTO sessions (id, source, started_at) VALUES ('w-after', 'cli', 1700000000.0);"),
    );
    let until = Instant::now() + Duration::from_secs(20);
    let text = wait_text(&out, until, |t| started_for(t, "w-after").is_some()).expect("recovery event");
    assert_eq!(text.matches("cannot read Hermes db").count(), 1, "{text}");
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
