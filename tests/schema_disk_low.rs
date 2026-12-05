//! `disk_low` events validate against docs/schema/events.schema.json. No JSON Schema crate is in the lock, so this file
//! checks the keywords the events schema uses: type, enum, const, required, properties, additionalProperties, allOf,
//! if, then and else. Synthetic values only.
use std::collections::BTreeMap;
use std::path::Path;

use loopview::claude::Source;
use loopview::watch::{diff, disk_step, State};
use serde_json::{json, Value};

fn schema() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/schema/events.schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "null" => v.is_null(),
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "boolean" => v.is_boolean(),
        _ => false,
    }
}

/// Ok when `inst` meets `node`. The error names the keyword that failed.
fn check(node: &Value, inst: &Value) -> Result<(), String> {
    if let Some(t) = node.get("type") {
        let types: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !types.iter().any(|t| type_ok(t, inst)) {
            return Err(format!("type {types:?} does not allow {inst}"));
        }
    }
    if let Some(e) = node.get("enum").and_then(Value::as_array) {
        if !e.contains(inst) {
            return Err(format!("{inst} is not in enum"));
        }
    }
    if let Some(c) = node.get("const") {
        if c != inst {
            return Err(format!("{inst} is not {c}"));
        }
    }
    if let Some(obj) = inst.as_object() {
        for k in node.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !obj.contains_key(k) {
                return Err(format!("missing required {k}"));
            }
        }
        let props = node.get("properties").and_then(Value::as_object);
        if let Some(props) = props {
            for (k, sub) in props {
                if let Some(v) = obj.get(k) {
                    check(sub, v).map_err(|e| format!("{k}: {e}"))?;
                }
            }
        }
        if node.get("additionalProperties") == Some(&json!(false)) {
            for k in obj.keys() {
                if !props.is_some_and(|p| p.contains_key(k)) {
                    return Err(format!("unknown field {k}"));
                }
            }
        }
    }
    for sub in node.get("allOf").and_then(Value::as_array).into_iter().flatten() {
        check(sub, inst)?;
    }
    if let Some(cond) = node.get("if") {
        let branch = if check(cond, inst).is_ok() { "then" } else { "else" };
        if let Some(b) = node.get(branch) {
            check(b, inst).map_err(|e| format!("{branch}: {e}"))?;
        }
    }
    Ok(())
}

fn one_diff_event(src: Source) -> Value {
    let old: State = BTreeMap::new();
    let new: State = [("x".to_string(), (src, Some("alive"), None, None))].into();
    diff(&old, &new, 1)[0].clone()
}

#[test]
fn disk_low_event_validates_with_null_session_and_a_named_source() {
    let mut low = false;
    let e = disk_step(&mut low, Some(1 << 30), 10 << 30, Source::Claude, 7).expect("one event");
    assert_eq!((e["session"].clone(), e["source"].clone()), (Value::Null, json!("claude")));
    check(&schema(), &e).expect("disk_low validates");
}

#[test]
fn a_hermes_watch_event_and_a_db_only_disk_low_validate() {
    let e = one_diff_event(Source::Hermes);
    assert_eq!(e["source"], json!("hermes"));
    check(&schema(), &e).expect("hermes event validates");
    let mut low = false;
    let d = disk_step(&mut low, Some(1 << 30), 10 << 30, Source::Hermes, 7).expect("one event");
    check(&schema(), &d).expect("db-only disk_low validates");
}

#[test]
fn an_existing_event_with_null_source_does_not_validate() {
    let mut e = one_diff_event(Source::Codex);
    check(&schema(), &e).expect("normal event validates");
    e["source"] = Value::Null;
    assert!(check(&schema(), &e).is_err(), "null source must be refused");
}

#[test]
fn a_null_session_is_refused_except_for_disk_low() {
    let mut e = one_diff_event(Source::Codex);
    e["session"] = Value::Null;
    assert!(check(&schema(), &e).is_err(), "null session on session_started must be refused");
}
