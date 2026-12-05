//! `--demo` runs on its own clock: the demo times move to the run's start, so the data age, the sessions and the MCP
//! tools all read as current. The clock is pinned with LOOPVIEW_DEMO_NOW here, so the outputs are the same on every run.
use std::io::Write;
use std::process::{Command, Stdio};

use loopview::claude::{demo_sessions, DEMO_NOW};
use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const SESSIONS: &str = include_str!("../demo/sessions.json");

fn demo(args: &[&str]) -> String {
    let out =
        Command::new(BIN).env("LOOPVIEW_DEMO_NOW", DEMO_NOW.to_string()).arg("--demo").args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn demo_plain_age_is_zero_and_shows_no_fix_line() {
    let plain = demo(&["--plain"]);
    assert!(plain.contains("Data age: 0 h\n"), "{plain}");
    assert!(!plain.contains("older than 24 h"), "{plain}");
}

#[test]
fn demo_json_age_matches_the_plain_age() {
    let json: Value = serde_json::from_str(&demo(&["--json"])).unwrap();
    assert_eq!(json["data_age_s"], 0, "{json}");
}

#[test]
fn demo_sessions_move_with_the_clock_and_keep_their_spacing() {
    let base = demo_sessions(SESSIONS, DEMO_NOW);
    let moved = demo_sessions(SESSIONS, DEMO_NOW + 7200);
    assert_eq!(base.len(), moved.len());
    for (a, b) in base.iter().zip(&moved) {
        assert_eq!(b.last_record.map(|t| t - 7200), a.last_record, "{}", a.id);
        assert_eq!(b.first_record.map(|t| t - 7200), a.first_record, "{}", a.id);
    }
}

#[test]
fn demo_context_percent_and_time_are_set_together() {
    for s in demo_sessions(SESSIONS, DEMO_NOW) {
        assert_eq!(s.context_pct.is_some(), s.context_time.is_some(), "{}", s.id);
    }
}

#[test]
fn demo_recent_errors_lists_the_sessions_with_errors() {
    // The MCP window is the wall clock's 2 h, so this run is not pinned: the demo clock is its start.
    let mut child =
        Command::new(BIN).args(["--mcp", "--demo"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "recent_errors", "arguments": {"limit": 50}}});
    writeln!(child.stdin.take().unwrap(), "{line}").unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let body: Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(body["total"].as_u64().unwrap() > 0, "{body}");
    let ids: Vec<&str> = body["sessions"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
    assert!(ids.contains(&"7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47"), "{ids:?}");
}
