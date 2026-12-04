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
