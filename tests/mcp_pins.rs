//! MCP `list_sessions` with pins: pinned sessions first, a `pinned` bool on each row, and a pin never brings an
//! out-of-scope session into view. Synthetic fixtures only (tests/fixtures/claude_code). The pins file is written
//! to a temp folder through LOOPVIEW_ACTIONS_LOG, whose folder also holds pins.toml.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const CALLER: &str = "d0000001-0000-4000-8000-000000000001";
const OTHER: &str = "a0000319-0000-4000-8000-000000000319";
const THIRD: &str = "c00000ba-0000-4000-8000-0000000000ba";
const FOURTH: &str = "b0000334-0000-4000-8000-000000000334";

fn state_dir(name: &str, pins: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-mcp-pins-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let list: Vec<String> = pins.iter().map(|p| format!("\"{p}\"")).collect();
    std::fs::write(dir.join("pins.toml"), format!("pins = [{}]\n", list.join(", "))).unwrap();
    dir
}

/// Runs `--mcp --claude-code tests/fixtures/claude_code` plus `extra`, sends one list_sessions call, and returns its body.
fn list(state: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["--mcp", "--claude-code", "tests/fixtures/claude_code"];
    args.extend_from_slice(extra);
    let mut child = Command::new(BIN)
        .args(&args)
        .env("LOOPVIEW_ACTIONS_LOG", state.join("actions.log"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "list_sessions", "arguments": {}}});
    writeln!(child.stdin.take().unwrap(), "{req}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let reply: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn ids(body: &Value) -> Vec<String> {
    body["sessions"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect()
}

#[test]
fn pinned_session_is_first_and_every_row_has_a_pinned_bool() {
    let state = state_dir("order", &[THIRD]);
    let body = list(&state, &[]);
    let got = ids(&body);
    assert_eq!(got[0], THIRD, "pinned session not first: {got:?}");
    // The rest keep the newest-first order.
    assert_eq!(got[1..], [CALLER, OTHER, FOURTH].map(String::from)[..], "{got:?}");
    assert_eq!(body["sessions"][0]["pinned"], true);
    assert_eq!(body["sessions"][1]["pinned"], false);
}

#[test]
fn a_pin_never_brings_an_out_of_scope_session_into_view() {
    // The caller sees only itself. OTHER is pinned but out of scope; CALLER is pinned and in scope.
    let state = state_dir("scope", &[OTHER, CALLER]);
    let body = list(&state, &["--scope", "self", "--as", CALLER]);
    assert_eq!(ids(&body), vec![CALLER.to_string()], "out-of-scope session in view: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["sessions"][0]["pinned"], true, "in-scope pin not marked: {body}");
}
