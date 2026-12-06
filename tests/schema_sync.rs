//! Keeps the sections `--check` requires (src/check.rs `required`) and the top-level `required` list of each
//! docs/schema/<file>.schema.json the same, in both directions. `generated` is required by both for every file.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use loopview::check::{required, schema_path, FILES};
use serde_json::Value;

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// The top-level `required` names of a schema, as a set.
fn schema_required(text: &str) -> BTreeSet<String> {
    let v: Value = serde_json::from_str(text).expect("schema is valid JSON");
    v.get("required")
        .and_then(Value::as_array)
        .expect("schema has a top-level required list")
        .iter()
        .map(|x| x.as_str().expect("required names are text").to_string())
        .collect()
}

/// What check.rs requires of a file: its sections plus `generated`.
fn checked(file: &str) -> BTreeSet<String> {
    required(file).iter().map(|s| s.to_string()).chain(std::iter::once("generated".to_string())).collect()
}

/// One line per way the schema and check.rs disagree. Empty when they match.
fn drift(file: &str, schema_text: &str) -> Vec<String> {
    let want = checked(file);
    let have = schema_required(schema_text);
    let mut out: Vec<String> =
        want.difference(&have).map(|f| format!("{file}: check.rs requires \"{f}\" but the schema does not")).collect();
    out.extend(have.difference(&want).map(|f| format!("{file}: the schema requires \"{f}\" but check.rs does not")));
    out
}

#[test]
fn every_schema_lists_exactly_the_fields_check_rs_requires() {
    for file in FILES {
        let text = std::fs::read_to_string(repo(&schema_path(file))).unwrap();
        assert_eq!(drift(file, &text), Vec::<String>::new(), "{file} schema and check.rs disagree");
    }
}

#[test]
fn removing_a_required_field_from_a_schema_copy_is_drift() {
    let text = std::fs::read_to_string(repo(&schema_path("metrics"))).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    let list = v["required"].as_array_mut().unwrap();
    list.retain(|x| x != "health");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("schema-copy");
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("metrics.schema.json");
    std::fs::write(&copy, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let edited = std::fs::read_to_string(&copy).unwrap();
    let found = drift("metrics", &edited);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("\"health\"") && found[0].contains("check.rs requires"), "{found:?}");
}

/// Field names of a JSON object, as a set.
fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().expect("an object").keys().cloned().collect()
}

/// Session keys written only when present (absent, not null, otherwise). They are in the schema but not required, and
/// the no-data sample does not write them. `last_snapshot` is written only when a monk snapshot names the session.
const OPTIONAL_SESSION_FIELDS: [&str; 1] = ["last_snapshot"];

/// The `properties` names of one $defs entry of the sessions schema. Optional session keys are left out, so the
/// no-data sample is compared with the keys it always writes.
fn def_props(schema: &Value, name: &str) -> BTreeSet<String> {
    let mut props = keys(&schema["$defs"][name]["properties"]);
    if name == "session" {
        for f in OPTIONAL_SESSION_FIELDS {
            props.remove(f);
        }
    }
    props
}

/// One line per way the code output and the schema disagree about field names. Empty when they match.
fn fields_drift(what: &str, code: &BTreeSet<String>, schema: &BTreeSet<String>) -> Vec<String> {
    let mut out: Vec<String> =
        code.difference(schema).map(|f| format!("{what}: the code writes \"{f}\" but the schema does not")).collect();
    out.extend(schema.difference(code).map(|f| format!("{what}: the schema has \"{f}\" but the code does not")));
    out
}

#[test]
fn session_json_fields_match_the_sessions_schema() {
    use loopview::claude::{Request, Session};
    let text = std::fs::read_to_string(repo(&schema_path_sessions())).unwrap();
    let schema: Value = serde_json::from_str(&text).unwrap();
    // A session with requests, so the nullable `requests` key is written as an array and its items are checked too.
    let s = Session { id: "x".into(), model: Some("m".into()), ..Default::default() };
    let req = Request { tools: vec![std::sync::Arc::from("Read")], ..Default::default() };
    let v = loopview::plain::session_json(&s, None, Some(std::slice::from_ref(&req)));
    assert_eq!(fields_drift("session", &keys(&v), &def_props(&schema, "session")), Vec::<String>::new());
    // With a snapshot, the optional key is written and its fields match the schema.
    let mut with = s.clone();
    with.last_snapshot = Some(loopview::monk::Snapshot {
        ref_name: "refs/monk/x/1".into(),
        branch: "x".into(),
        age_secs: 1,
        event: "stop".into(),
    });
    let w = loopview::plain::session_json(&with, None, None);
    assert!(w.get("last_snapshot").is_some(), "the optional key is written when present");
    assert!(v.get("last_snapshot").is_none(), "the optional key is absent without a snapshot");
    let snap_schema: BTreeSet<String> = keys(&schema["$defs"]["session"]["properties"]["last_snapshot"]["properties"]);
    assert_eq!(fields_drift("last_snapshot", &keys(&w["last_snapshot"]), &snap_schema), Vec::<String>::new());
    let row = &v["requests"][0];
    assert_eq!(fields_drift("request", &keys(row), &def_props(&schema, "request")), Vec::<String>::new());
    // Every field is required: unknown values are null, never missing.
    let required: BTreeSet<String> = schema["$defs"]["session"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert_eq!(required, def_props(&schema, "session"), "every session field is required");
}

#[test]
fn a_session_field_missing_from_the_schema_is_drift() {
    let text = std::fs::read_to_string(repo(&schema_path_sessions())).unwrap();
    let mut schema: Value = serde_json::from_str(&text).unwrap();
    schema["$defs"]["session"]["properties"].as_object_mut().unwrap().remove("health");
    let code = keys(&loopview::plain::session_json(&loopview::claude::Session::default(), None, None));
    let found = fields_drift("session", &code, &def_props(&schema, "session"));
    assert_eq!(found, vec!["session: the code writes \"health\" but the schema does not".to_string()]);
}

fn schema_path_sessions() -> String {
    "docs/schema/sessions.schema.json".to_string()
}

#[test]
fn watch_events_match_the_events_schema() {
    use loopview::watch::{diff, State, EVENTS};
    let text = std::fs::read_to_string(repo("docs/schema/events.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&text).unwrap();
    let names: BTreeSet<String> =
        schema["properties"]["event"]["enum"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    assert_eq!(names, EVENTS.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>());
    let new: State = [("x".to_string(), (loopview::claude::Source::Codex, Some("alive"), None, None))].into();
    let e = &diff(&State::new(), &new, 1)[0];
    assert_eq!(fields_drift("event", &keys(e), &keys(&schema["properties"])), Vec::<String>::new());
    assert_eq!(schema_required(&text), keys(e), "every event field is required");
    assert!(names.contains(e["event"].as_str().unwrap()));
}
