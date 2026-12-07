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

/// Epoch seconds now. Health tests build rows relative to it, because the binary judges health by the real clock.
fn epoch_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_secs() as i64
}

/// Invented sessions for health, relative to `now`. `h-run` runs (alive), `h-stall` runs with no activity for 700 s
/// (stalled), `h-end` ended 30 s ago with the orphan-reap reason (gone, reaped), `h-old` idled for 9000 s (`-`).
/// The paths are invented.
fn health_rows(now: i64) -> String {
    format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, last_activity_at, end_reason, model, billing_provider, message_count, tool_call_count, cwd, git_branch, git_repo_root)
VALUES ('h-run', 'cli', {a}, NULL, {b}, NULL, 'claude-test-1', 'acme', 3, 0, '/invented/work/repo-x', 'feature-x', '/invented/work/repo-x'),
       ('h-stall', 'cli', {c}, NULL, {d}, NULL, 'claude-test-1', 'acme', 9, 0, NULL, NULL, NULL),
       ('h-end', 'cli', {e}, {f}, {f}, 'startup_orphan_reap', 'claude-test-1', 'acme', 2, 0, NULL, NULL, NULL),
       ('h-old', 'cli', {g}, NULL, {g}, NULL, 'claude-test-1', 'acme', 2, 0, NULL, NULL, NULL);
INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens, output_tokens)
VALUES ('h-run', 'claude-test-1', 'acme', 1, 1), ('h-stall', 'claude-test-1', 'acme', 1, 1),
       ('h-end', 'claude-test-1', 'acme', 1, 1), ('h-old', 'claude-test-1', 'acme', 1, 1);",
        a = now - 100,
        b = now - 60,
        c = now - 2000,
        d = now - 700,
        e = now - 500,
        f = now - 30,
        g = now - 9000,
    )
}

#[test]
fn running_ended_and_stalled_subagents_get_alive_gone_and_stalled() {
    let now = epoch_now();
    let db = build_db("health", &health_rows(now));
    let mut all = hermes::read_db(&db).expect("db reads").sessions;
    loopview::procs::set_health(&mut all, Some(&[]), &Default::default(), None, now);
    assert_eq!(session(&all, "h-run").health, Some("alive"));
    assert_eq!(session(&all, "h-stall").health, Some("stalled"));
    assert_eq!(session(&all, "h-end").health, Some("gone"));
    assert_eq!(session(&all, "h-old").health, None, "idle past the recent window shows `-`");
}

#[test]
fn an_ended_session_is_gone_on_its_end_time_inside_the_since_window() {
    // Last activity 7250 s old, ended 7100 s old: the window time is the end (7100 s), inside 2 h. Health must be gone.
    let now = epoch_now();
    let rows = format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, last_activity_at, end_reason, model, billing_provider, message_count, tool_call_count)
        VALUES ('w-end', 'cli', {s}, {e}, {a}, 'agent_close', 'claude-test-1', 'acme', 2, 0);
        INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens, output_tokens)
        VALUES ('w-end', 'claude-test-1', 'acme', 1, 1);",
        s = now - 9000,
        e = now - 7100,
        a = now - 7250,
    );
    let db = build_db("window-end", &rows);
    let out = Command::new(BIN)
        .args(["--hermes"])
        .arg(&db)
        .args(["--json", "--since", "2h"])
        .output()
        .expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let rows = v["sessions"].as_array().expect("sessions");
    let row = rows.iter().find(|r| r["id"] == "w-end").expect("the window keeps the ended session");
    assert_eq!(row["health"], "gone");
}

#[test]
fn a_session_with_no_time_is_no_data_not_null() {
    let mut s = loopview::claude::Session {
        id: "t-none".into(),
        source: loopview::claude::Source::Hermes,
        ..Default::default()
    };
    loopview::hermes::set_health(&mut s, epoch_now());
    assert_eq!(s.health, Some("no data"));
}

#[test]
fn an_ended_session_reports_reaped_in_the_json() {
    let db = build_db("reaped", &health_rows(epoch_now()));
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--json").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let rows = v["sessions"].as_array().expect("sessions");
    let by_id = |id: &str| rows.iter().find(|r| r["id"] == id).expect("row").clone();
    assert_eq!(by_id("h-end")["end_reason"], "reaped", "startup_orphan_reap is the reaped code");
    assert_eq!(by_id("h-end")["health"], "gone");
    assert_eq!(by_id("h-run")["end_reason"], serde_json::Value::Null, "a running session has no end reason");
}

#[test]
fn cwd_branch_and_repo_come_from_the_db_and_turns_from_message_count() {
    let db = build_db("paths", &health_rows(epoch_now()));
    let all = hermes::read_db(&db).expect("db reads").sessions;
    let run = session(&all, "h-run");
    assert_eq!(run.cwd.as_deref(), Some("/invented/work/repo-x"));
    assert_eq!(run.branch.as_deref(), Some("feature-x"));
    assert_eq!(run.repo.as_deref(), Some("repo-x"));
    assert_eq!(run.turns, 3, "turns is message_count");
    assert_eq!(session(&all, "h-stall").cwd, None, "a NULL cwd stays empty");
}

#[test]
fn old_schema_without_the_new_columns_loads_and_shows_no_data() {
    // Only the columns every Hermes db had: no display_name, message_count, cwd, git_*, last_activity_at, end_reason.
    const OLD: &str = "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL, parent_session_id TEXT,
        started_at REAL NOT NULL, ended_at REAL, model TEXT, billing_provider TEXT, tool_call_count INTEGER DEFAULT 0);
        CREATE TABLE session_model_usage (session_id TEXT NOT NULL, model TEXT NOT NULL, billing_provider TEXT NOT NULL DEFAULT '',
        input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0, cache_read_tokens INTEGER NOT NULL DEFAULT 0,
        cache_write_tokens INTEGER NOT NULL DEFAULT 0);";
    let now = epoch_now();
    let dir = std::env::temp_dir().join(format!("loopview-hermes-oldschema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let rows = format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, tool_call_count)
        VALUES ('o-run', 'cli', {}, NULL, 'claude-test-1', 'acme', 1);
        INSERT INTO session_model_usage (session_id, model, billing_provider, input_tokens) VALUES ('o-run', 'claude-test-1', 'acme', 5);",
        now - 100
    );
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(format!("{OLD}\n{rows}").as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let mut all = hermes::read_db(&db).expect("old db still loads").sessions;
    loopview::procs::set_health(&mut all, Some(&[]), &Default::default(), None, now);
    let s = session(&all, "o-run");
    assert_eq!(s.health, Some("no data"));
    assert_eq!(
        (s.title.as_deref(), s.cwd.as_deref(), s.branch.as_deref(), s.repo.as_deref()),
        (None, None, None, None)
    );
    assert_eq!(s.turns, 0);
    assert_eq!(s.tokens_in, 5);
}

// Invented rows with times relative to now, so each health state is set by the real clock.
const HEALTH_ROWS: &str = "
INSERT INTO sessions (id, source, started_at, ended_at, last_activity_at, model, billing_provider)
VALUES ('h-alive', 'cli', strftime('%s','now') - 300, NULL, strftime('%s','now') - 30, 'claude-test-1', 'acme'),
       ('h-stalled', 'cli', strftime('%s','now') - 3000, NULL, strftime('%s','now') - 1500, 'claude-test-1', 'acme'),
       ('h-gone', 'cli', strftime('%s','now') - 900, strftime('%s','now') - 800, NULL, 'claude-test-1', 'acme'),
       ('h-old', 'cli', strftime('%s','now') - 20000, NULL, NULL, 'claude-test-1', 'acme');
";

fn plain_line<'a>(out: &'a str, id: &str) -> &'a str {
    out.lines().find(|l| l.starts_with(id)).unwrap_or_else(|| panic!("no line for {id} in\n{out}"))
}

#[test]
fn plain_session_lines_show_health_after_peak() {
    let db = build_db("plain-health", HEALTH_ROWS);
    let out = Command::new(BIN)
        .current_dir(db.parent().unwrap())
        .args(["--hermes"])
        .arg(&db)
        .arg("--plain")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(plain_line(&text, "h-alive").contains(" peak - health alive"), "{text}");
    assert!(plain_line(&text, "h-stalled").contains(" health stalled"), "{text}");
    assert!(plain_line(&text, "h-gone").contains(" health gone"), "{text}");
    assert!(plain_line(&text, "h-old").contains(" health -"), "{text}");
}

#[test]
fn plain_without_metrics_says_no_data_and_skips_queue_noise() {
    let db = build_db("plain-nodata", HEALTH_ROWS);
    let out = Command::new(BIN)
        .current_dir(db.parent().unwrap())
        .args(["--hermes"])
        .arg(&db)
        .arg("--plain")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Overall health: no data, no metrics file.\n"), "{text}");
    assert!(!text.contains("green"), "{text}");
    assert!(!text.contains("queue data missing"), "{text}");
    assert!(plain_line(&text, "h-alive").contains(" health alive"), "{text}");
}

#[test]
fn plain_with_missing_queue_flag_file_still_reports_it() {
    let db = build_db("plain-queue-flag", HEALTH_ROWS);
    let missing = db.parent().unwrap().join("no-such-queue.json");
    let out = Command::new(BIN)
        .current_dir(db.parent().unwrap())
        .args(["--hermes"])
        .arg(&db)
        .args(["--plain", "--queue"])
        .arg(&missing)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(&format!("queue data missing: {}", missing.display())), "{text}");
}

/// Hermes stores no per-call prompt size: the peak is unknown, never 0. `--plain` prints `peak -`.
#[test]
fn hermes_plain_peak_is_unknown_not_zero() {
    let db = build_db("peak-plain", ROWS);
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--plain").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    for id in ["s-a", "s-b", "s-c", "s-d"] {
        assert!(plain_line(&text, id).contains(" peak - health"), "{text}");
        assert!(!plain_line(&text, id).contains(" peak 0 "), "{text}");
    }
}

/// 338 sessions and no metrics file: the default `--plain` is 15 lines or fewer, ids cut to 12, and
/// `--limit 50` still prints 50 rows with full ids.
#[test]
fn plain_without_metrics_is_short_and_limit_keeps_rows() {
    let vals: Vec<String> = (0..338)
        .map(|i| {
            format!(
                "('{i:064}', 'cli', {}.0, {}.0, 'claude-test-{}', 'acme', NULL, 2, 0)",
                1700000000 + i,
                1700000010 + i,
                i % 3
            )
        })
        .collect();
    let rows = format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, model, billing_provider, parent_session_id, message_count, tool_call_count) VALUES {};",
        vals.join(",\n")
    );
    let db = build_db("short-plain", &rows);
    let run = |extra: &[&str]| {
        let out = Command::new(BIN)
            .current_dir(db.parent().unwrap())
            .args(["--hermes"])
            .arg(&db)
            .arg("--plain")
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let short = run(&[]);
    assert!(short.lines().count() <= 15, "{short}");
    assert_eq!(short.lines().next(), Some("Overall health: no data, no metrics file."), "{short}");
    assert!(short.contains("Agent sessions: 338\n"), "{short}");
    assert!(short.contains("models: claude-test-0=113 claude-test-1=113 claude-test-2=112\n"), "{short}");
    let rows_of = |t: &str| -> Vec<String> { t.lines().filter(|l| l.contains(" turns ")).map(String::from).collect() };
    let short_rows = rows_of(&short);
    assert_eq!(short_rows.len(), 10, "{short}");
    assert!(short_rows.iter().all(|l| l.split(' ').next().unwrap().len() == 12), "{short}");
    let limited = run(&["--limit", "50"]);
    let limited_rows = rows_of(&limited);
    assert_eq!(limited_rows.len(), 50, "{limited}");
    assert!(limited_rows.iter().all(|l| l.split(' ').next().unwrap().len() == 64), "{limited}");
}

/// `--json` gives null for an unknown Hermes peak, not 0.
#[test]
fn hermes_json_peak_is_null() {
    let db = build_db("peak-json", ROWS);
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--json").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let rows = v["sessions"].as_array().expect("sessions");
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r["peak_prompt_tokens"] == serde_json::Value::Null), "{v}");
}

/// Tool results for `s-a`: one failed (`error` text), two not. The third is plain text, which is not counted.
const TOOL_ROWS: &str = r#"
INSERT INTO messages (session_id, role, content, timestamp)
VALUES ('s-a', 'tool', '{"ok": true}', 1700000001.0),
       ('s-a', 'tool', '{"error": "Skill not found"}', 1700000002.0),
       ('s-a', 'tool', 'plain text result', 1700000003.0);
"#;

#[test]
fn a_failed_tool_result_counts_into_errors() {
    let db = build_db("errors", &format!("{ROWS}{TOOL_ROWS}"));
    let i = hermes::read_db(&db).expect("db reads");
    assert_eq!(session(&i.sessions, "s-a").tool_errors, Some(1));
    assert_eq!(session(&i.sessions, "s-b").tool_errors, Some(0));
}

#[test]
fn each_failed_shape_counts_once_and_a_null_error_does_not() {
    let rows = r#"
INSERT INTO messages (session_id, role, content, timestamp)
VALUES ('s-c', 'tool', '{"output": "x", "error": null}', 1.0),
       ('s-c', 'tool', '{"success": false}', 2.0),
       ('s-c', 'tool', '{"status": "blocked"}', 3.0),
       ('s-c', 'tool', '{"success": true, "status": "ok"}', 4.0),
       ('s-c', 'assistant', '{"error": "not a tool result"}', 5.0);
"#;
    let db = build_db("errshapes", &format!("{ROWS}{rows}"));
    let i = hermes::read_db(&db).expect("db reads");
    assert_eq!(session(&i.sessions, "s-c").tool_errors, Some(2));
}

#[test]
fn hermes_plain_errors_show_the_count() {
    let db = build_db("errplain", &format!("{ROWS}{TOOL_ROWS}"));
    let out = Command::new(BIN).args(["--hermes", db.to_str().unwrap(), "--plain"]).output().expect("loopview runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().find(|l| l.contains("s-a")).expect("s-a line");
    assert!(line.contains("errors 1"), "line: {line}");
}

/// A Hermes db with no `messages` table has no tool results: `errors` is unknown (`-` and null), never 0.
#[test]
fn hermes_without_messages_table_errors_is_unknown_not_zero() {
    let db = build_db("nomsgs", &format!("DROP TABLE messages;\n{ROWS}"));
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--plain").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    for id in ["s-a", "s-b", "s-c", "s-d"] {
        assert!(plain_line(&text, id).contains(" errors - "), "{text}");
        assert!(!plain_line(&text, id).contains(" errors 0 "), "{text}");
    }
    let out = Command::new(BIN).args(["--hermes"]).arg(&db).arg("--json").output().expect("loopview runs");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    let rows = v["sessions"].as_array().expect("sessions");
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r["errors"] == serde_json::Value::Null), "{v}");
}

/// Tool rows for `s-a` (three `Read`, one `Bash`, one unnamed row) and `s-b` (one `Edit`). Tool names are invented.
const TOOL_CALL_ROWS: &str = r#"
INSERT INTO messages (session_id, role, content, tool_name, timestamp)
VALUES ('s-a', 'tool', '{"ok": true}', 'Read', 1.0),
       ('s-a', 'tool', '{"ok": true}', 'Read', 2.0),
       ('s-a', 'tool', '{"ok": true}', 'Read', 3.0),
       ('s-a', 'tool', '{"ok": true}', 'Bash', 4.0),
       ('s-a', 'tool', '{"ok": true}', NULL, 5.0),
       ('s-b', 'tool', '{"ok": true}', 'Edit', 6.0),
       ('s-b', 'assistant', '{"ok": true}', 'Write', 7.0);
"#;

/// `top_tools` source: the tool rows of each session, counted per name. Fails on main, which never fills `tools`.
#[test]
fn hermes_tool_rows_fill_tools_by_count() {
    let db = build_db("toolcounts", &format!("{ROWS}{TOOL_CALL_ROWS}"));
    let i = hermes::read_db(&db).expect("db reads");
    let a = &session(&i.sessions, "s-a").tools;
    assert_eq!(a.get("Read"), Some(&3));
    assert_eq!(a.get("Bash"), Some(&1));
    assert_eq!(a.len(), 2, "a NULL tool_name is not a tool");
    assert_eq!(session(&i.sessions, "s-b").tools.get("Edit"), Some(&1));
    assert!(!session(&i.sessions, "s-b").tools.contains_key("Write"), "only role tool counts");
    assert!(session(&i.sessions, "s-c").tools.is_empty());
}

/// An older db has a `messages` table with no `tool_name` column: the read still works, with no tools.
#[test]
fn hermes_messages_without_tool_name_still_reads() {
    let db = build_db("notoolname", &format!("DROP TABLE messages;\nCREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, timestamp REAL);\n{ROWS}"));
    let i = hermes::read_db(&db).expect("db reads without messages.tool_name");
    assert!(!i.sessions.is_empty());
    assert!(session(&i.sessions, "s-a").tools.is_empty());
}

/// `tool_calls` is the count of all tool rows (NULL names too), not the stale `tool_call_count` (1 here).
#[test]
fn hermes_tool_calls_count_every_tool_row() {
    let rows = "INSERT INTO sessions (id, source, started_at, model, billing_provider, tool_call_count)
        VALUES ('t-rows', 'cli', 1700000000.0, 'claude-test-1', 'acme', 1),
               ('t-none', 'cli', 1700000100.0, 'claude-test-1', 'acme', 5);
        INSERT INTO messages (session_id, role, content, tool_name, timestamp)
        VALUES ('t-rows', 'tool', '{}', 'Read', 1.0), ('t-rows', 'tool', '{}', 'Bash', 2.0),
               ('t-rows', 'tool', '{}', 'Bash', 3.0), ('t-rows', 'tool', '{}', NULL, 4.0);";
    let db = build_db("toolrowscount", rows);
    let i = hermes::read_db(&db).expect("db reads");
    let s = session(&i.sessions, "t-rows");
    assert_eq!(s.tool_calls, 4, "tool rows, not tool_call_count");
    assert_eq!(s.tools.get("Bash"), Some(&2));
    assert_eq!(s.tools.values().sum::<u64>(), 3, "a NULL name is counted in tool_calls only");
    assert_eq!(session(&i.sessions, "t-none").tool_calls, 0, "no tool rows gives 0, not the counter");
}

/// An older db without `messages.tool_name` keeps `tool_call_count` as `tool_calls`.
#[test]
fn hermes_without_tool_name_keeps_the_counter() {
    let db = build_db("notoolname2", &format!("DROP TABLE messages;\nCREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, timestamp REAL);\n{ROWS}"));
    let i = hermes::read_db(&db).expect("db reads without messages.tool_name");
    assert_eq!(session(&i.sessions, "s-a").tool_calls, 2, "tool_call_count");
    assert_eq!(session(&i.sessions, "s-b").tool_calls, 3, "tool_call_count");
}

/// A tool name is untrusted text: a control char is removed before it is stored.
#[test]
fn hermes_tool_names_are_cleaned_before_use() {
    let rows = "INSERT INTO messages (session_id, role, content, tool_name, timestamp)\n\
                VALUES ('s-a', 'tool', '{}', 'Re' || char(27) || '[31mad', 1.0);";
    let db = build_db("toolclean", &format!("{ROWS}{rows}"));
    let i = hermes::read_db(&db).expect("db reads");
    let tools = &session(&i.sessions, "s-a").tools;
    assert!(tools.keys().all(|k| !k.chars().any(|c| c.is_control())), "{tools:?}");
    assert_eq!(tools.values().sum::<u64>(), 1);
}

/// A db with only the `title` column (no `display_name`) shows its title.
#[test]
fn a_title_only_db_gives_its_title() {
    const TITLE_ONLY: &str = "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL,
        parent_session_id TEXT, started_at REAL NOT NULL, ended_at REAL, model TEXT, billing_provider TEXT,
        tool_call_count INTEGER DEFAULT 0, title TEXT);
        CREATE TABLE session_model_usage (session_id TEXT NOT NULL, model TEXT NOT NULL,
        billing_provider TEXT NOT NULL DEFAULT '', input_tokens INTEGER NOT NULL DEFAULT 0,
        output_tokens INTEGER NOT NULL DEFAULT 0, cache_read_tokens INTEGER NOT NULL DEFAULT 0,
        cache_write_tokens INTEGER NOT NULL DEFAULT 0);";
    let rows = "INSERT INTO sessions (id, source, started_at, model, billing_provider, title)
        VALUES ('t-one', 'cli', 1700000000.0, 'claude-test-1', 'acme', 'Fix the parser'),
               ('t-none', 'cli', 1700000100.0, 'claude-test-1', 'acme', '');";
    let dir = std::env::temp_dir().join(format!("loopview-hermes-titleonly-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("state.db");
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    child.stdin.take().unwrap().write_all(format!("{TITLE_ONLY}\n{rows}").as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let i = hermes::read_db(&db).expect("title-only db loads");
    assert_eq!(session(&i.sessions, "t-one").title.as_deref(), Some("Fix the parser"));
    assert_eq!(session(&i.sessions, "t-none").title, None, "an empty title stays empty");
}
