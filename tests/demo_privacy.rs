//! `--demo` never reads real agent data or the user's config. HOME points at a fake folder holding one fake source of
//! each kind (Codex, Claude Code, Hermes db, hook events file, actions.toml), each with its own marker. No `--demo`
//! mode may print a marker. The control (no `--demo`, same HOME) must print each marker, so each fake is really read.
//! The Hermes fake needs the sqlite3 command, so it is built on Unix only; the other fakes run everywhere.
//! A silent read cannot show in output. The watch test proves that a demo run creates no events folder, and the
//! gating itself is unit-tested in src/main.rs (`events_file(true)` is None).
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use loopview::actions::{self, Load};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const CODEX_MARKER: &str = "/fake-real-marker-7d2e";
const CLAUDE_MARKER: &str = "/fake-claude-marker-9a41";
const HERMES_MARKER: &str = "/fake-hermes-marker-3c08";
const EVENTS_MARKER: &str = "fake-events-marker-5b77";
const ACTIONS_MARKER: &str = "fake-action-marker-6e90";
const ALERT_MARKER: &str = "fake-alert-marker-2f81";
const MARKERS: [&str; 6] = [CODEX_MARKER, CLAUDE_MARKER, HERMES_MARKER, EVENTS_MARKER, ACTIONS_MARKER, ALERT_MARKER];
const DEMO_USAGE: &str = "usage check: no demo data\n";
const SESSION: &str = "fake-claude-0001";

/// A fake home with one fake source of each kind. Each source holds its own marker.
fn fake_home(name: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("privacy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    // Codex: a session whose cwd is the marker.
    let day = home.join(".codex/sessions/2026/12/05");
    std::fs::create_dir_all(&day).unwrap();
    let session = format!(
        "{{\"timestamp\": \"2026-12-05T10:00:00.000Z\", \"type\": \"session_meta\", \"payload\": {{\"id\": \"fake-real-0001\", \"cwd\": \"{CODEX_MARKER}\", \"source\": \"cli\"}}}}\n\
         {{\"timestamp\": \"2026-12-05T10:00:01.000Z\", \"type\": \"turn_context\", \"payload\": {{\"model\": \"model-x\", \"cwd\": \"{CODEX_MARKER}\"}}}}\n\
         {{\"timestamp\": \"2026-12-05T10:00:02.000Z\", \"type\": \"token_usage_record\", \"payload\": {{\"response_id\": \"resp-fake\", \"usage\": {{\"input_tokens\": 20, \"output_tokens\": 2}}}}}}\n"
    );
    std::fs::write(day.join("rollout-fake.jsonl"), session).unwrap();
    // Claude Code: one transcript whose cwd is the marker.
    let claude = home.join(".claude/projects/fake-proj");
    std::fs::create_dir_all(&claude).unwrap();
    let line = format!(
        "{{\"type\":\"assistant\",\"sessionId\":\"{SESSION}\",\"timestamp\":\"2026-12-05T10:00:00Z\",\"cwd\":\"{CLAUDE_MARKER}\",\"requestId\":\"req_f0\",\"uuid\":\"msg_f0\",\"parentUuid\":null,\"isSidechain\":false,\"message\":{{\"id\":\"msg_f0\",\"model\":\"claude-sonnet-4-5\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"tf0\",\"name\":\"Bash\",\"input\":{{}}}}],\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}},\"version\":\"2.1.334\"}}\n"
    );
    std::fs::write(claude.join("fake-claude-0001.jsonl"), line).unwrap();
    // Hook events file (LOOPVIEW_EVENTS points here): one PermissionDenied line for the Claude session. Its count shows
    // in --json as `permission_denials: 1`, which only a read of this file gives.
    let events = format!(
        "{{\"time\": 1796000000, \"event\": \"PermissionDenied\", \"session\": \"{SESSION}\", \"tool\": \"{EVENTS_MARKER}\"}}\n"
    );
    std::fs::write(home.join("events.jsonl"), events).unwrap();
    // actions.toml: the action name is the marker, and the [alerts] key is an unknown event name that holds the alert
    // marker. An unknown event name makes the whole file Invalid, and its error text shows the alert marker.
    let config = home.join(".config/loopview");
    std::fs::create_dir_all(&config).unwrap();
    let toml = format!(
        "[actions.{ACTIONS_MARKER}]\ncommand = [\"/usr/bin/true\"]\n\n[alerts]\n{ALERT_MARKER} = [\"/usr/bin/true\"]\n"
    );
    std::fs::write(config.join("actions.toml"), toml).unwrap();
    home
}

/// The fake Hermes db with the marker as a session cwd. Unix only: it needs the sqlite3 command, as tests/hermes.rs does.
#[cfg(unix)]
fn fake_hermes_db(home: &Path) -> Option<PathBuf> {
    let db = home.join("hermes-state.db");
    let _ = std::fs::remove_file(&db);
    let rows = format!(
        "INSERT INTO sessions (id, source, started_at, ended_at, model, cwd) VALUES ('fake-hermes-0001', 'cli', 1796000000.0, NULL, '{HERMES_MARKER}', '{HERMES_MARKER}');\n"
    );
    let mut child = Command::new("sqlite3").arg(&db).stdin(Stdio::piped()).spawn().expect("sqlite3 on PATH");
    let schema = include_str!("fixtures/hermes/schema.sql");
    child.stdin.take().unwrap().write_all(format!("{schema}\n{rows}").as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "sqlite3 built the fake hermes db");
    Some(db)
}

#[cfg(not(unix))]
fn fake_hermes_db(_home: &Path) -> Option<PathBuf> {
    None
}

/// Runs loopview with HOME under `home`, feeds `stdin`, and returns stdout + stderr and the exit success.
fn run(home: &Path, args: &[&str], stdin: &str) -> (String, bool) {
    let mut child = spawn(home, args, &home.join("events.jsonl"));
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (text, out.status.success())
}

/// Like `run`, but kills the process after `secs` (for `--watch`, which does not end) and returns what it printed.
fn run_for(home: &Path, args: &[&str], secs: u64) -> String {
    let mut child = spawn(home, args, &home.join("events.jsonl"));
    child.stdin.take().unwrap();
    std::thread::sleep(Duration::from_secs(secs));
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// Starts loopview with HOME and the XDG folders under `home`. Clears the env vars that name other sources, and
/// sets LOOPVIEW_EVENTS to `events`.
fn spawn(home: &Path, args: &[&str], events: &Path) -> Child {
    let tmp = home.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("LOOPVIEW_ACTIONS_CONFIG")
        .env("LOOPVIEW_EVENTS", events)
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn assert_no_marker(text: &str, what: &str) {
    for marker in MARKERS {
        assert!(!text.contains(marker), "{what} printed the fake marker {marker}: {text}");
    }
}

#[test]
fn demo_check_usage_prints_only_the_demo_line() {
    let home = fake_home("usage");
    let (text, ok) = run(&home, &["--demo", "--check", "--usage"], "");
    assert!(ok, "exit must be 0: {text}");
    assert_eq!(text, DEMO_USAGE, "the usage check must not read the fake real session");
}

#[test]
fn real_usage_check_reads_the_fake_session() {
    // Control: without --demo the fake session is read, so the test above proves something.
    let home = fake_home("control");
    let (text, _) = run(&home, &["--check", "--usage"], "");
    assert_ne!(text, DEMO_USAGE, "control must read the fake session");
}

#[test]
fn control_reads_each_fake_source() {
    // Control, no --demo, same fake HOME. Each source needs its own assert, so a dead fake fails here.
    let home = fake_home("control-sources");
    // The check reads actions.toml; its error shows the alert marker (the file is Invalid on the [alerts] key).
    let (check, _) = run(&home, &["--check"], "");
    assert!(check.contains(ALERT_MARKER), "control --check must read actions.toml: {check}");
    let db = fake_hermes_db(&home).map(|p| p.display().to_string());
    let mut args: Vec<&str> = vec!["--json", "--claude-code", "--codex"];
    if let Some(db) = &db {
        args.push("--hermes");
        args.push(db);
    }
    let (json, _) = run(&home, &args, "");
    assert!(json.contains(CLAUDE_MARKER), "control must read the Claude Code transcript: {json}");
    assert!(json.contains(CODEX_MARKER), "control must read the Codex session: {json}");
    assert!(json.contains("\"permission_denials\":1"), "control must read the events file: {json}");
    if db.is_some() {
        assert!(json.contains(HERMES_MARKER), "control must read the Hermes db: {json}");
    }
}

#[test]
fn demo_config_loader_ignores_the_users_actions_file() {
    // The TUI cannot run in a test, so test the loader it calls: with demo the file is not read at all.
    let home = fake_home("loader");
    let path = home.join(".config/loopview/actions.toml");
    assert!(matches!(actions::load_config(&path, true), Load::Off), "demo must not read actions.toml");
    assert!(matches!(actions::load_config(&path, false), Load::Invalid(msg) if msg.contains(ALERT_MARKER)));
}

#[test]
fn demo_watch_creates_no_events_folder() {
    // A demo run must not read or create the hook events folder. Its folder is missing here, so a create shows.
    let home = fake_home("no-events-dir");
    let events = home.join("no-such-dir/events.jsonl");
    let mut child = spawn(&home, &["--demo", "--watch", "--json"], &events);
    std::thread::sleep(Duration::from_secs(2));
    let _ = child.kill();
    let _ = child.wait_with_output();
    assert!(!events.parent().unwrap().exists(), "demo --watch created the events folder");
}

/// A session id from demo/sessions.json (health `alive`). A hook line for it must not reach a demo run.
const DEMO_ID: &str = "7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47";

/// The first object in `v` (depth first) whose `id` is `id`.
fn find_session<'a>(v: &'a serde_json::Value, id: &str) -> Option<&'a serde_json::Value> {
    match v {
        serde_json::Value::Object(m) if m.get("id").and_then(|x| x.as_str()) == Some(id) => Some(v),
        serde_json::Value::Object(m) => m.values().find_map(|x| find_session(x, id)),
        serde_json::Value::Array(a) => a.iter().find_map(|x| find_session(x, id)),
        _ => None,
    }
}

#[test]
fn a_demo_run_ignores_hook_events_for_its_sessions() {
    // A PermissionDenied hook line for a demo session, in LOOPVIEW_EVENTS and in the default events path under HOME.
    // A demo run must show the demo values: no permission denial, and the demo health.
    let home = fake_home("demo-hooks");
    let line = format!(
        "{{\"time\": 1796000000, \"event\": \"PermissionDenied\", \"session\": \"{DEMO_ID}\", \"tool\": \"Bash\"}}\n"
    );
    std::fs::write(home.join("events.jsonl"), &line).unwrap();
    std::fs::create_dir_all(home.join("state/loopview")).unwrap();
    std::fs::write(home.join("state/loopview/events.jsonl"), &line).unwrap();

    let (json, ok) = run(&home, &["--demo", "--json"], "");
    assert!(ok, "demo --json must run: {json}");
    let v: serde_json::Value = serde_json::from_str(&json).expect("demo --json is JSON");
    let s = find_session(&v, DEMO_ID).expect("the demo session is in --json");
    assert!(s["permission_denials"].is_null(), "demo --json read the hook line: {s}");
    assert_eq!(s["health"], "alive", "demo --json health must be the demo value: {s}");

    let call = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"get_session\",\"arguments\":{{\"id\":\"{DEMO_ID}\"}}}}}}\n"
    );
    let (mcp, _) = run(&home, &["--demo", "--mcp"], &call);
    let reply: serde_json::Value = serde_json::from_str(mcp.lines().next().unwrap_or("")).expect("an MCP reply");
    let text = reply["result"]["content"][0]["text"].as_str().expect("MCP text");
    let inner: serde_json::Value = serde_json::from_str(text).expect("MCP text is JSON");
    let s = find_session(&inner, DEMO_ID).expect("the demo session is in get_session");
    assert!(s["permission_denials"].is_null(), "demo --mcp read the hook line: {s}");
    assert_eq!(s["health"], "alive", "demo --mcp health must be the demo value: {s}");
}

#[test]
fn every_demo_mode_leaves_the_fake_sources_out() {
    let home = fake_home("modes");
    let call = |id: u32, name: &str, args: &str| {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/call\",\"params\":{{\"name\":\"{name}\",\"arguments\":{args}}}}}\n")
    };
    let mcp = [
        call(1, "list_sessions", "{}"),
        call(2, "get_session", "{\"id\":\"7f\"}"),
        call(3, "health", "{}"),
        call(4, "recent_errors", "{}"),
    ]
    .concat();
    let modes: [(&[&str], &str); 5] = [
        (&["--demo", "--json"], ""),
        (&["--demo", "--plain"], ""),
        (&["--demo", "--check"], ""),
        (&["--demo", "--check", "--usage"], ""),
        (&["--demo", "--mcp"], &mcp),
    ];
    for (args, stdin) in modes {
        let (text, _) = run(&home, args, stdin);
        assert_no_marker(&text, &format!("{args:?}"));
    }
    let watch = run_for(&home, &["--demo", "--watch", "--json"], 3);
    assert_no_marker(&watch, "--demo --watch --json");
    // `--hermes` conflicts with `--demo` in clap, so a demo run with a Hermes db is refused: no read, and no marker.
    if let Some(db) = fake_hermes_db(&home) {
        let db = db.display().to_string();
        let (text, ok) = run(&home, &["--demo", "--hermes", &db, "--json"], "");
        assert!(!ok, "--demo with --hermes must be refused: {text}");
        assert_no_marker(&text, "--demo --hermes");
    }
}
