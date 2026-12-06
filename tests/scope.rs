//! `--scope` and `--as` on `--json` and `--mcp`, on the invented `--demo` sessions with a pinned clock. The demo
//! sessions have no parent links, so `children` gives the same set as `self` here; the parent-chain cases (children,
//! grandchild, cycle) are unit tests in src/scope.rs.
use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NOW: i64 = 1_764_849_570;

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).env("LOOPVIEW_DEMO_NOW", NOW.to_string()).output().expect("run loopview")
}

fn json_ids(args: &[&str]) -> Vec<String> {
    let out = run(args);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
    doc["sessions"].as_array().expect("sessions").iter().map(|s| s["id"].as_str().unwrap().to_string()).collect()
}

fn all_ids() -> Vec<String> {
    json_ids(&["--json", "--demo"])
}

#[test]
fn scope_self_keeps_only_the_caller() {
    let all = all_ids();
    assert!(all.len() > 1, "demo has several sessions");
    let me = &all[0];
    assert_eq!(json_ids(&["--json", "--demo", "--scope", "self", "--as", me]), vec![me.clone()]);
}

#[test]
fn scope_children_without_subagents_is_the_caller_alone() {
    let all = all_ids();
    let me = &all[0];
    assert_eq!(json_ids(&["--json", "--demo", "--scope", "children", "--as", me]), vec![me.clone()]);
}

#[test]
fn scope_all_keeps_every_session() {
    assert_eq!(json_ids(&["--json", "--demo", "--scope", "all"]), all_ids());
}

#[test]
fn usage_errors_exit_2_and_name_the_fix() {
    let all = all_ids();
    let me = all[0].as_str();
    let cases: [&[&str]; 5] = [
        &["--json", "--demo", "--scope", "self"],
        &["--json", "--demo", "--scope", "children"],
        &["--json", "--demo", "--as", me],
        &["--json", "--demo", "--scope", "all", "--as", me],
        &["--json", "--demo", "--scope", "self", "--as", "no-such-id"],
    ];
    for args in cases {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        our_message(&out, args);
    }
}

/// Exit 2 from loopview's own check, not from clap rejecting an unknown flag (an old binary says that).
fn our_message(out: &Output, args: &[&str]) {
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("loopview: "), "{args:?} says why on stderr: {err}");
    assert!(!err.contains("unexpected argument"), "{args:?} is a clap rejection, not a scope check");
}

#[test]
fn scope_needs_json_or_mcp() {
    let out = run(&["--plain", "--demo", "--scope", "all"]);
    assert_eq!(out.status.code(), Some(2));
    our_message(&out, &["--plain", "--demo", "--scope", "all"]);
}

/// One MCP session: sends each request line, returns each reply line as JSON.
fn mcp(args: &[&str], lines: &[Value]) -> Vec<Value> {
    let mut child = Command::new(BIN)
        .args(args)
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
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("reply line")).collect()
}

fn tool(id: u64, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

fn text_of(reply: &Value) -> (String, bool) {
    let r = &reply["result"];
    (r["content"][0]["text"].as_str().unwrap_or_default().to_string(), r["isError"] == json!(true))
}

#[test]
fn mcp_scope_self_lists_only_the_caller() {
    let all = all_ids();
    let me = all[0].clone();
    let replies =
        mcp(&["--mcp", "--demo", "--scope", "self", "--as", &me], &[tool(1, "list_sessions", json!({"limit": 200}))]);
    let body: Value = serde_json::from_str(&text_of(&replies[0]).0).unwrap();
    assert_eq!(body["total"], 1);
    assert_eq!(body["sessions"][0]["id"], json!(me));
}

#[test]
fn mcp_out_of_scope_id_replies_like_an_unknown_id() {
    let all = all_ids();
    let me = all[0].clone();
    let other = all[1].clone();
    let replies = mcp(
        &["--mcp", "--demo", "--scope", "self", "--as", &me],
        &[tool(1, "get_session", json!({"id": other})), tool(2, "get_session", json!({"id": "zz-not-a-session"}))],
    );
    let (out_text, out_err) = text_of(&replies[0]);
    let (unknown_text, unknown_err) = text_of(&replies[1]);
    assert!(out_err && unknown_err, "both are tool errors");
    assert_eq!(
        out_text.replace(&other, "<ID>"),
        unknown_text.replace("zz-not-a-session", "<ID>"),
        "no difference a caller could use to probe"
    );
}

#[test]
fn mcp_unknown_as_exits_2_at_start() {
    let out = run(&["--mcp", "--demo", "--scope", "children", "--as", "no-such-id"]);
    assert_eq!(out.status.code(), Some(2));
    our_message(&out, &["--mcp", "--demo", "--scope", "children", "--as", "no-such-id"]);
}

/// A session with a parent link, for the walk tests below.
fn linked(id: &str, parent: Option<&str>) -> loopview::claude::Session {
    loopview::claude::Session { id: id.to_string(), parent_id: parent.map(str::to_string), ..Default::default() }
}

/// The walk must stay linear: 10,000 levels of one chain, and 10,000 children of one parent, each under 1 s in a
/// debug build. The old per-session walk took cubic time on the chain (4,000 levels took 69 s).
#[test]
fn children_walk_is_linear_on_a_deep_chain() {
    let n = 10_000;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let parent = if i == 0 { None } else { Some(format!("c{}", i - 1)) };
        v.push(linked(&format!("c{i}"), parent.as_deref()));
    }
    let t = std::time::Instant::now();
    loopview::scope::apply(&mut v, loopview::scope::Scope::Children, Some("c0")).unwrap();
    let took = t.elapsed();
    assert_eq!(v.len(), n, "the root reaches every level");
    assert!(took < std::time::Duration::from_secs(1), "chain walk took {took:?}");
}

#[test]
fn children_walk_is_linear_on_a_wide_fan_out() {
    let n = 10_000;
    let mut v = vec![linked("root", None)];
    for i in 0..n {
        v.push(linked(&format!("k{i}"), Some("root")));
    }
    let t = std::time::Instant::now();
    loopview::scope::apply(&mut v, loopview::scope::Scope::Children, Some("root")).unwrap();
    let took = t.elapsed();
    assert_eq!(v.len(), n + 1);
    assert!(took < std::time::Duration::from_secs(1), "fan-out walk took {took:?}");
}
