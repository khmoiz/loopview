//! `loopview --json` with sessions: every output validates against docs/schema/sessions.schema.json. The check is a
//! small validator for the keywords that schema uses (no new dependency).
use std::path::Path;
use std::process::Command;

use serde_json::Value;

const CLAUDE: &str = "tests/fixtures/claude_code";
const CODEX: &str = "tests/fixtures/codex";
const GOOD: &str = "tests/fixtures/metrics_good.json";
const FLOW: &str = "tests/fixtures/flow_fixture.json";

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_loopview"))
}

fn schema() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/schema/sessions.schema.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn json_out(args: &[&str]) -> Value {
    let out = bin().args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is one JSON object")
}

fn type_is(name: &str, v: &Value) -> bool {
    match name {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    }
}

/// Collects one message per failure. Supports $ref (local), const, enum, type, required, properties,
/// additionalProperties: false, items, maxItems and minimum: every keyword docs/schema/sessions.schema.json uses.
fn check(schema: &Value, root: &Value, v: &Value, at: &str, errs: &mut Vec<String>) {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let target = root.pointer(r.trim_start_matches('#')).expect("local $ref resolves");
        return check(target, root, v, at, errs);
    }
    if let Some(c) = schema.get("const") {
        if c != v {
            errs.push(format!("{at}: expected const {c}, got {v}"));
        }
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array) {
        if !e.contains(v) {
            errs.push(format!("{at}: {v} is not in the enum"));
        }
    }
    if let Some(t) = schema.get("type") {
        let names: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !names.iter().any(|n| type_is(n, v)) {
            errs.push(format!("{at}: expected {names:?}, got {v}"));
            return;
        }
    }
    if let (Some(min), Some(n)) = (schema.get("minimum").and_then(Value::as_f64), v.as_f64()) {
        if n < min {
            errs.push(format!("{at}: {n} is below {min}"));
        }
    }
    if let (Some(max), Some(a)) = (schema.get("maxItems").and_then(Value::as_u64), v.as_array()) {
        if a.len() as u64 > max {
            errs.push(format!("{at}: more than {max} items"));
        }
    }
    if let Value::Object(o) = v {
        for k in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !o.contains_key(k) {
                errs.push(format!("{at}: missing {k}"));
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        if let Some(props) = props {
            for (k, sub) in props {
                if let Some(x) = o.get(k) {
                    check(sub, root, x, &format!("{at}.{k}"), errs);
                }
            }
        }
        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
            for k in o.keys() {
                if props.is_none_or(|p| !p.contains_key(k)) {
                    errs.push(format!("{at}: unknown field {k}"));
                }
            }
        }
    }
    if let (Some(items), Value::Array(a)) = (schema.get("items"), v) {
        for (i, x) in a.iter().enumerate() {
            check(items, root, x, &format!("{at}[{i}]"), errs);
        }
    }
}

/// The whole --json document: the root schema, plus each session by its $defs entry.
fn assert_valid(doc: &Value) {
    let s = schema();
    let mut errs = Vec::new();
    check(&s, &s, doc, "$", &mut errs);
    assert_eq!(errs, Vec::<String>::new(), "document does not match docs/schema/sessions.schema.json");
}

#[test]
fn demo_json_validates_against_the_schema() {
    let doc = json_out(&["--demo", "--json"]);
    assert_eq!(doc["schema_version"], 1);
    // --demo is a session source: its invented sessions are in the array, and validate.
    assert_eq!(doc["sessions"].as_array().unwrap().len(), 10, "{doc}");
    assert_valid(&doc);
}

#[test]
fn demo_session_prefix_adds_requests() {
    let doc = json_out(&["--demo", "--json", "--session", "7f3a9c21"]);
    assert_valid(&doc);
    let hit = doc["sessions"].as_array().unwrap().iter().find(|s| s["id"] == "7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47");
    assert_eq!(hit.unwrap()["requests"].as_array().unwrap().len(), 4);
}

#[test]
fn claude_sessions_json_validates_and_has_no_flow_fields_without_a_flow_file() {
    let doc = json_out(&["--json", "--claude-code", CLAUDE]);
    assert_valid(&doc);
    let sessions = doc["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 4, "{doc}");
    assert!(sessions.iter().all(|s| s["source"] == "claude_code"));
    assert!(doc.get("cards").is_none() && doc.get("board").is_none(), "{doc}");
}

#[test]
fn codex_sessions_json_validates() {
    let doc = json_out(&["--json", "--codex", CODEX]);
    assert_valid(&doc);
    let sessions = doc["sessions"].as_array().unwrap();
    assert!(!sessions.is_empty() && sessions.iter().all(|s| s["source"] == "codex"), "{doc}");
}

#[test]
fn session_prefix_adds_requests_to_the_matching_session_only() {
    let doc = json_out(&["--json", "--claude-code", CLAUDE, "--session", "a0000319"]);
    assert_valid(&doc);
    let sessions = doc["sessions"].as_array().unwrap();
    for s in sessions {
        if s["id"].as_str().unwrap().starts_with("a0000319") {
            assert_eq!(s["requests"].as_array().unwrap().len(), 2, "{s}");
        } else {
            assert!(s["requests"].is_null(), "{s}");
        }
    }
}

#[test]
fn session_prefix_that_matches_nothing_exits_one() {
    let out = bin().args(["--json", "--claude-code", CLAUDE, "--session", "zz-none"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8(out.stderr).unwrap().contains("No session id starts with zz-none"));
    assert!(out.stdout.is_empty());
}

#[test]
fn flow_json_gains_schema_version_and_no_sessions_key_without_a_session_source() {
    let doc = json_out(&["--json", "--file", GOOD, "--flow", FLOW]);
    assert_eq!(doc["schema_version"], 1);
    assert!(doc.get("sessions").is_none(), "{doc}");
    assert_eq!(doc["board"], "main");
}

#[test]
fn flow_and_sessions_together_validate() {
    let doc = json_out(&["--json", "--file", GOOD, "--flow", FLOW, "--claude-code", CLAUDE]);
    assert_valid(&doc);
    assert_eq!(doc["sessions"].as_array().unwrap().len(), 4);
    assert_eq!(doc["board"], "main");
}

#[test]
fn the_validator_rejects_a_bad_session() {
    let mut doc = json_out(&["--json", "--claude-code", CLAUDE]);
    doc["sessions"][0]["health"] = Value::from("bogus");
    doc["sessions"][0]["turns"] = Value::from("two");
    doc["sessions"][0]["extra"] = Value::from(1);
    let s = schema();
    let mut errs = Vec::new();
    check(&s, &s, &doc, "$", &mut errs);
    assert_eq!(errs.len(), 3, "{errs:?}");
}

#[test]
fn empty_session_prefix_exits_one() {
    // an empty prefix would match every session and dump every request
    let out = bin().args(["--json", "--claude-code", CLAUDE, "--session", ""]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

/// Codex limits from an invented token_count fixture: both windows reach `rate_limits.codex` (the newest record
/// wins), and `rate_limits.claude` is null because Claude transcripts carry no limits.
#[test]
fn codex_fixture_gives_both_windows_and_claude_is_null() {
    let doc = json_out(&["--json", "--codex", "tests/fixtures/codex_limits"]);
    let c = &doc["rate_limits"]["codex"];
    assert_eq!(c["time"], serde_json::json!(1_893_578_400));
    assert_eq!(c["primary"]["used_percent"], serde_json::json!(42.0));
    assert_eq!(c["primary"]["window_minutes"], serde_json::json!(300));
    assert_eq!(c["primary"]["resets_at"], serde_json::json!(1_893_585_600));
    assert_eq!(c["primary"]["stale"], serde_json::json!(false));
    assert_eq!(c["secondary"]["used_percent"], serde_json::json!(13.0));
    assert_eq!(c["secondary"]["window_minutes"], serde_json::json!(10080));
    assert_eq!(c["secondary"]["resets_at"], serde_json::json!(1_894_190_400));
    assert!(doc["rate_limits"]["claude"].is_null());
}

/// Each Codex window names its provider and tool. Its kind comes from its length: 300 is `5h`, 10080 is `weekly`.
#[test]
fn codex_windows_carry_provider_tool_and_window_kind() {
    let doc = json_out(&["--json", "--codex", "tests/fixtures/codex_limits"]);
    let c = &doc["rate_limits"]["codex"];
    assert_eq!(c["primary"]["provider"], "openai");
    assert_eq!(c["primary"]["tool"], "codex");
    assert_eq!(c["primary"]["window_kind"], "5h");
    assert_eq!(c["secondary"]["provider"], "openai");
    assert_eq!(c["secondary"]["tool"], "codex");
    assert_eq!(c["secondary"]["window_kind"], "weekly");
}

/// The view time is top level: an agent computes a window age as `generated_at - observed_at`.
#[test]
fn generated_at_is_the_view_time_for_window_ages() {
    let doc = json_out(&["--json", "--codex", "tests/fixtures/codex_limits"]);
    let generated = doc["generated_at"].as_i64().expect("generated_at is an integer");
    let observed = doc["rate_limits"]["codex"]["primary"]["observed_at"].as_i64().expect("observed_at");
    assert_eq!(observed, 1_893_578_400);
    // The view time is the real clock. The fixture record is dated later, so its window age clamps to 0.
    assert!(generated > 1_700_000_000, "generated_at is not a view time: {generated}");
}
