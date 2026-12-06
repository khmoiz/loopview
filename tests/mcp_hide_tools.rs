//! `--mcp --scope` hides the tools the scope cannot use, end to end through the built binary over stdin. On `self`,
//! `health` is not listed and a call to it gets the same reply as an unknown tool name. `children` lists all four.
//! Invented `--demo` sessions only.
use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NOW: i64 = 1_764_849_570;

fn first_demo_id() -> String {
    let out = Command::new(BIN).args(["--json", "--demo"]).env("LOOPVIEW_DEMO_NOW", NOW.to_string()).output().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    doc["sessions"][0]["id"].as_str().expect("a demo session id").to_string()
}

/// Runs `--mcp --demo` plus `extra`, sends each request line, returns the reply lines as JSON.
fn mcp(extra: &[&str], lines: &[Value]) -> (Vec<Value>, Output) {
    let mut child = Command::new(BIN)
        .args(["--mcp", "--demo"])
        .args(extra)
        .env("LOOPVIEW_DEMO_NOW", NOW.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn loopview");
    {
        let mut stdin = child.stdin.take().unwrap();
        for l in lines {
            writeln!(stdin, "{l}").unwrap();
        }
    }
    let out = child.wait_with_output().expect("wait");
    let replies =
        String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("reply line")).collect();
    (replies, out)
}

fn list_names(reply: &Value) -> Vec<String> {
    reply["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

fn call(id: u64, name: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": {}}})
}

fn list(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"})
}

#[test]
fn self_scope_hides_health_and_a_call_to_it_is_an_unknown_tool() {
    let me = first_demo_id();
    let (replies, out) = mcp(&["--scope", "self", "--as", &me], &[list(1), call(2, "health"), call(3, "no_such_tool")]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        list_names(&replies[0]),
        ["list_sessions", "get_session", "recent_errors"],
        "tools/list: {}",
        replies[0]
    );
    // Whole error objects, with the tool name swapped out: a hidden tool and a made-up one must match exactly.
    let hidden = replies[1]["error"].to_string().replace("health", "X");
    let unknown = replies[2]["error"].to_string().replace("no_such_tool", "X");
    assert_eq!(hidden, unknown, "hidden tool error differs from unknown tool error");
    assert_eq!(replies[1]["error"]["code"], replies[2]["error"]["code"]);
    assert_eq!(replies[1]["error"]["message"], "Unknown tool: health", "{}", replies[1]);
    assert_eq!(replies[2]["error"]["message"], "Unknown tool: no_such_tool", "{}", replies[2]);
}

#[test]
fn children_scope_lists_all_four_tools() {
    let me = first_demo_id();
    let (replies, out) = mcp(&["--scope", "children", "--as", &me], &[list(1)]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(list_names(&replies[0]), ["list_sessions", "get_session", "health", "recent_errors"]);
}
