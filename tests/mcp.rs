//! `loopview --mcp`: one stdio session with the binary. Requests go in on stdin; every stdout line must be a JSON-RPC
//! reply, and stderr must stay empty. Demo data only.
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// Runs `--mcp --demo` with the given request lines and returns (replies by id, stderr).
fn session(lines: &[Value]) -> (Vec<Value>, String) {
    session_with(&["--mcp", "--demo"], lines)
}

/// Runs the server with `args` and the given request lines and returns (replies by id, stderr).
fn session_with(args: &[&str], lines: &[Value]) -> (Vec<Value>, String) {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for line in lines {
            writeln!(stdin, "{line}").unwrap();
        }
        // a bad JSON line, and a blank line, which the server skips
        writeln!(stdin, "{{not json").unwrap();
        writeln!(stdin).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let replies = stdout
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("stdout line is not JSON: {l} ({e})")))
        .collect();
    (replies, String::from_utf8(out.stderr).unwrap())
}

fn req(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    req(id, "tools/call", json!({"name": name, "arguments": arguments}))
}

/// The JSON text inside a tool result.
fn tool_json(reply: &Value) -> Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

fn by_id(replies: &[Value], id: u64) -> &Value {
    replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no reply for id {id}"))
}

#[test]
fn initialize_list_and_call_over_stdio() {
    let lines = [
        req(
            1,
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}),
        ),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        req(2, "tools/list", json!({})),
        call(3, "list_sessions", json!({})),
        call(4, "get_session", json!({"id": "7f3a"})),
        req(5, "ping", json!({})),
    ];
    let (replies, stderr) = session(&lines);
    assert!(stderr.is_empty(), "logs must stay off stderr: {stderr}");

    // Five requests and one bad JSON line get one reply each. The notification and the blank line get none.
    assert_eq!(replies.len(), 6, "replies: {replies:?}");

    let init = &by_id(&replies, 1)["result"];
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "loopview");
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(init["capabilities"]["tools"].is_object());

    let names: Vec<&str> =
        by_id(&replies, 2)["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["list_sessions", "get_session", "health", "recent_errors"]);

    let list = tool_json(by_id(&replies, 3));
    assert_eq!(list["schema_version"], 1);
    let sessions = list["sessions"].as_array().unwrap();
    assert!(!sessions.is_empty());
    assert!(sessions.iter().all(|s| s["requests"].is_null()), "list has no requests");

    let got = tool_json(by_id(&replies, 4));
    let matched = got["sessions"].as_array().unwrap();
    assert_eq!(matched.len(), 1);
    assert!(matched[0]["requests"].is_array(), "get_session carries requests");
    assert!(matched[0]["id"].as_str().unwrap().starts_with("7f3a"));

    assert!(by_id(&replies, 5)["result"].is_object());
}

#[test]
fn bad_method_empty_prefix_and_bad_json_get_errors() {
    let lines = [
        req(7, "no/such/method", json!({})),
        call(8, "get_session", json!({"id": ""})),
        call(9, "get_session", json!({"id": "zzzz-no-match"})),
        call(10, "no_such_tool", json!({})),
    ];
    let (replies, _) = session(&lines);

    assert_eq!(by_id(&replies, 7)["error"]["code"], -32601);
    // Tool errors are results with isError, not protocol errors.
    for id in [8, 9] {
        let r = by_id(&replies, id);
        assert_eq!(r["result"]["isError"], true, "{r}");
        assert!(r["error"].is_null());
    }
    assert_eq!(by_id(&replies, 10)["error"]["code"], -32602);
    assert!(replies.iter().any(|r| r["id"].is_null() && r["error"]["code"] == -32700));
}

#[test]
fn health_and_recent_errors_return_the_documented_shape() {
    let lines = [call(1, "health", json!({})), call(2, "recent_errors", json!({"hours": 0}))];
    let (replies, _) = session(&lines);

    let health = tool_json(by_id(&replies, 1));
    assert!(health["counts"].is_object());
    assert!(health["looping"].is_array());
    assert!(health["stalled"].is_array());

    // hours must be above 0
    let bad = by_id(&replies, 2);
    assert_eq!(bad["result"]["isError"], true);
}

#[test]
fn bad_id_type_and_missing_jsonrpc_are_invalid_requests() {
    let lines = [
        json!({"jsonrpc": "2.0", "id": {"x": 1}, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": [1], "method": "ping"}),
        json!({"id": 3, "method": "ping"}),
        req(4, "ping", json!({})),
    ];
    let (replies, stderr) = session(&lines);
    assert!(stderr.is_empty(), "{stderr}");
    let invalid: Vec<&Value> = replies.iter().filter(|r| r["error"]["code"] == -32600).collect();
    assert_eq!(invalid.len(), 3, "replies: {replies:?}");
    assert!(invalid[0]["id"].is_null() && invalid[1]["id"].is_null());
    assert_eq!(invalid[2]["id"], 3);
    assert!(by_id(&replies, 4)["result"].is_object(), "server kept running");
}

#[test]
fn a_line_over_one_mebibyte_gets_an_error_and_the_server_keeps_running() {
    let big = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {"pad": "x".repeat(1 << 20)}});
    let lines = [big, req(2, "ping", json!({}))];
    let (replies, stderr) = session(&lines);
    assert!(stderr.is_empty(), "{stderr}");
    assert!(replies.iter().any(|r| r["id"].is_null() && r["error"]["code"] == -32600), "{replies:?}");
    assert!(by_id(&replies, 2)["result"].is_object(), "server kept running after the long line");
}

#[test]
fn list_sessions_limit_bounds_the_reply() {
    let lines = [call(1, "list_sessions", json!({"limit": 2})), call(2, "list_sessions", json!({"limit": 0}))];
    let (replies, _) = session(&lines);
    let list = tool_json(by_id(&replies, 1));
    assert_eq!(list["returned"], 2);
    assert!(list["total"].as_u64().unwrap() >= 2);
    assert_eq!(list["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(by_id(&replies, 2)["result"]["isError"], true);
}

#[test]
fn a_missing_hermes_db_fails_every_tool_with_a_fixed_reason_and_no_path() {
    let lines = [
        call(1, "health", json!({})),
        call(2, "list_sessions", json!({})),
        call(3, "get_session", json!({"id": "7f3a"})),
        call(4, "recent_errors", json!({})),
    ];
    let (replies, _) = session_with(&["--mcp", "--hermes", "/nonexistent/missing.db"], &lines);
    for id in 1..=4 {
        let r = by_id(&replies, id);
        assert_eq!(r["result"]["isError"], true, "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(text, "hermes source: cannot open the db (not found)");
        assert!(!text.contains("missing.db") && !text.contains("/nonexistent"), "path in error: {text}");
    }
}

#[test]
fn a_missing_claude_folder_fails_the_call_with_no_path() {
    let (replies, _) =
        session_with(&["--mcp", "--claude-code", "/nonexistent/claude-dir"], &[call(1, "health", json!({}))]);
    let r = by_id(&replies, 1);
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert_eq!(r["result"]["content"][0]["text"], "claude-code source: folder not found");
}

#[test]
fn several_unreadable_sources_make_one_line() {
    let args = ["--mcp", "--claude-code", "/nonexistent/claude-dir", "--hermes", "/nonexistent/missing.db"];
    let (replies, _) = session_with(&args, &[call(1, "health", json!({}))]);
    let text = by_id(&replies, 1)["result"]["content"][0]["text"].as_str().unwrap().to_string();
    assert_eq!(text, "claude-code source: folder not found; hermes source: cannot open the db (not found)");
}

#[test]
fn meta_in_arguments_is_ignored() {
    let (replies, _) = session(&[call(1, "list_sessions", json!({"_meta": {"progressToken": 1}}))]);
    assert_eq!(tool_json(by_id(&replies, 1))["schema_version"], 1);
}

#[test]
fn unknown_argument_message_is_bounded_and_lists_valid_names() {
    let long = "x".repeat(60);
    let mut args = serde_json::Map::new();
    for i in 0..7 {
        args.insert(format!("{long}{i}"), json!(1));
    }
    let (replies, _) = session(&[call(1, "health", Value::Object(args))]);
    let text = by_id(&replies, 1)["result"]["content"][0]["text"].as_str().unwrap().to_string();
    let cut = "x".repeat(40);
    let names = (0..5).map(|_| format!("{cut}…")).collect::<Vec<_>>().join(", ");
    assert_eq!(text, format!("unknown argument: {names} and 2 more. Valid: none"));
}

#[test]
fn each_tool_refuses_one_unknown_argument_by_name() {
    let cases = [
        ("list_sessions", json!({"limt": 5}), "limt. Valid: limit, source"),
        ("get_session", json!({"id": "7f3a", "bogus": 1}), "bogus. Valid: id"),
        ("health", json!({"bogus": 1}), "bogus. Valid: none"),
        ("recent_errors", json!({"hours": 2, "bogus": 1}), "bogus. Valid: hours, limit"),
    ];
    for (i, (name, args, expect)) in cases.into_iter().enumerate() {
        let (replies, _) = session(&[call(i as u64, name, args)]);
        let r = by_id(&replies, i as u64);
        assert_eq!(r["result"]["isError"], true, "{name}: {r}");
        assert_eq!(r["result"]["content"][0]["text"], format!("unknown argument: {expect}"), "{name}");
    }
}
