//! `--tier summary|detail` on `--json` and `--mcp`, on the invented `--demo` sessions with a pinned clock. Summary rows
//! have exactly the keys in SUMMARY_KEYS (plus `end_reason` and `pinned` only when a session has them), and no text.
use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NOW: i64 = 1_764_849_570;
/// The summary row keys, sorted. Changing this list is a schema change: update docs/schema/v1.lock with it.
const SUMMARY_KEYS: [&str; 7] = ["age", "errors", "health", "id", "input_tokens", "output_tokens", "source"];

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).env("LOOPVIEW_DEMO_NOW", NOW.to_string()).output().expect("run loopview")
}

fn json_doc(args: &[&str]) -> Value {
    let out = run(args);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("one JSON object")
}

/// Asserts one summary row: the sorted key list is SUMMARY_KEYS, with the two optional keys removed; no text fields.
fn assert_summary_row(row: &Value) {
    let mut got: Vec<&str> = row.as_object().expect("a row is an object").keys().map(String::as_str).collect();
    got.retain(|k| *k != "end_reason" && *k != "pinned");
    got.sort_unstable();
    assert_eq!(got, SUMMARY_KEYS, "summary row keys: {row}");
    assert!(row.get("title").is_none() && row.get("cwd").is_none(), "summary has no text fields: {row}");
}

/// Runs `--mcp --demo` plus `extra`, one request per call, and returns each reply in order.
fn mcp(extra: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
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
        for (i, (name, args)) in calls.iter().enumerate() {
            let req = json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call",
                "params": {"name": name, "arguments": args}});
            writeln!(stdin, "{req}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// The JSON body of one tools/call reply (the text item).
fn body(reply: &Value) -> Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn json_summary_rows_have_exactly_the_summary_keys() {
    let doc = json_doc(&["--json", "--demo", "--tier", "summary"]);
    let rows = doc["sessions"].as_array().expect("sessions");
    assert!(!rows.is_empty(), "demo has sessions");
    rows.iter().for_each(assert_summary_row);
}

#[test]
fn summary_has_no_free_text_in_any_section() {
    // Key paths allowed in `--json --tier summary` (maps collapse to `{}`). An unknown key fails the test.
    const ALLOW: &[&str] = &[
        "alarms",
        "alarms.engine_errors",
        "alarms.health",
        "alarms.health.colour",
        "alarms.refused_releases",
        "alarms.watch_alerts",
        "board",
        "cards",
        "cards[].code",
        "cards[].id",
        "cards[].minutes_in_stage",
        "cards[].state",
        "cards[].wire_stage",
        "counts",
        "counts.{}",
        "data",
        "data.newest_record_age_hours",
        "data.stale",
        "data.stale_after_hours",
        "data.unconfirmed",
        "data.unconfirmed.count",
        "data.unconfirmed.oldest",
        "data_age_s",
        "generated_at",
        "lanes",
        "lanes.{}",
        "rate_limits",
        "rate_limits.{}",
        "rate_limits.{}.plan_type",
        "rate_limits.{}.primary",
        "rate_limits.{}.primary.burn_percent_per_hour",
        "rate_limits.{}.primary.exhausts_at",
        "rate_limits.{}.primary.forecast_end_percent",
        "rate_limits.{}.primary.observed_at",
        "rate_limits.{}.primary.plan",
        "rate_limits.{}.primary.resets_at",
        "rate_limits.{}.primary.stale",
        "rate_limits.{}.primary.used_percent",
        "rate_limits.{}.primary.window_minutes",
        "rate_limits.{}.rate_limit_reached_type",
        "rate_limits.{}.secondary",
        "rate_limits.{}.secondary.burn_percent_per_hour",
        "rate_limits.{}.secondary.exhausts_at",
        "rate_limits.{}.secondary.forecast_end_percent",
        "rate_limits.{}.secondary.observed_at",
        "rate_limits.{}.secondary.plan",
        "rate_limits.{}.secondary.resets_at",
        "rate_limits.{}.secondary.stale",
        "rate_limits.{}.secondary.used_percent",
        "rate_limits.{}.secondary.window_minutes",
        "rate_limits.{}.time",
        "schema_version",
        "sessions",
        "sessions[].age",
        "sessions[].errors",
        "sessions[].health",
        "sessions[].id",
        "sessions[].input_tokens",
        "sessions[].output_tokens",
        "sessions[].source",
        "sessions[].end_reason",
        "sessions[].pinned",
    ];
    // Leaves that may be strings: identifiers and enum values. Every other string leaf fails.
    const STRING_OK: &[&str] = &[
        "board",
        "alarms.health.colour",
        "cards[].code",
        "cards[].id",
        "cards[].state",
        "cards[].wire_stage",
        "lanes.{}[]",
        "sessions[].id",
        "sessions[].source",
        "sessions[].health",
        "sessions[].end_reason",
    ];
    let doc = json_doc(&["--json", "--demo", "--tier", "summary"]);
    let mut paths = std::collections::BTreeSet::new();
    let mut strings = std::collections::BTreeSet::new();
    walk_paths(&doc, "", &mut paths, &mut strings);
    let unknown: Vec<&String> = paths.iter().filter(|p| !ALLOW.contains(&p.as_str())).collect();
    assert!(unknown.is_empty(), "summary key paths not in the allow list: {unknown:?}");
    let bad: Vec<&String> = strings.iter().filter(|p| !STRING_OK.contains(&p.as_str())).collect();
    assert!(bad.is_empty(), "summary has string values outside identifiers and enums: {bad:?}");
}

/// Key paths of a value (maps collapse to `{}`, arrays to `[]`) and the paths of its string leaves.
fn walk_paths(
    v: &Value,
    rel: &str,
    paths: &mut std::collections::BTreeSet<String>,
    strings: &mut std::collections::BTreeSet<String>,
) {
    let maps = ["counts", "lanes", "rate_limits"];
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                let key = if maps.contains(&rel) { "{}".to_string() } else { k.clone() };
                let child = if rel.is_empty() { key } else { format!("{rel}.{key}") };
                paths.insert(child.clone());
                walk_paths(x, &child, paths, strings);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk_paths(x, &format!("{rel}[]"), paths, strings);
            }
        }
        Value::String(_) => {
            strings.insert(rel.to_string());
        }
        _ => {}
    }
}

#[test]
fn json_detail_is_the_default_and_keeps_text_fields() {
    let default = run(&["--json", "--demo"]);
    let explicit = run(&["--json", "--demo", "--tier", "detail"]);
    assert_eq!(default.stdout, explicit.stdout, "detail is the default");
    let doc: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert!(doc["sessions"][0].get("title").is_some(), "detail keeps title");
}

#[test]
fn mcp_summary_list_sessions_rows_have_exactly_the_summary_keys() {
    let replies = mcp(&["--tier", "summary"], &[("list_sessions", json!({"limit": 5}))]);
    let doc = body(&replies[0]);
    let rows = doc["sessions"].as_array().expect("sessions");
    assert!(!rows.is_empty());
    rows.iter().for_each(assert_summary_row);
}

#[test]
fn mcp_default_is_detail_and_summary_applies_to_each_session_tool() {
    let calls = [("list_sessions", json!({"limit": 1})), ("recent_errors", json!({"hours": 87600, "limit": 3}))];
    let detail = mcp(&[], &calls);
    assert!(body(&detail[0])["sessions"][0].get("title").is_some(), "detail row has title");
    let summary = mcp(&["--tier", "summary"], &calls);
    for reply in &summary {
        body(reply)["sessions"].as_array().unwrap().iter().for_each(assert_summary_row);
    }
}

#[test]
fn summary_age_is_seconds_since_the_last_record() {
    let doc = json_doc(&["--json", "--demo", "--tier", "summary"]);
    let row = &doc["sessions"][0];
    let age = row["age"].as_i64().expect("demo sessions have a record time");
    assert!(age >= 0, "age is never negative");
}

#[test]
fn tier_usage_errors_exit_2() {
    let cases: [&[&str]; 3] = [
        &["--plain", "--demo", "--tier", "summary"],
        &["--json", "--demo", "--session", "7f3a9c21", "--tier", "summary"],
        &["--json", "--demo", "--tier", "full"],
    ];
    for args in cases {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn every_mcp_tool_says_open_world_is_false() {
    let mut child = Command::new(BIN)
        .args(["--mcp", "--demo"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    let tools = reply["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    for t in tools {
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{t}");
        assert_eq!(t["annotations"]["openWorldHint"], false, "{t}");
    }
}
