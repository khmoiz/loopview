//! Freezes `schema_version`: the field paths of `--json`, one `--watch` event and the MCP replies must match
//! docs/schema/v{SCHEMA_VERSION}.lock. Added fields pass; add them to the lock file (sorted, same version). A removed or
//! renamed field needs a version bump, a new lock file and a CHANGELOG line.
//! Append new fields to the lock with: LOOPVIEW_WRITE_LOCK=1 cargo test --test schema_freeze (never removes a line)
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use loopview::claude::Source;
use loopview::plain::SCHEMA_VERSION;
use loopview::watch::{diff, State};
use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
/// Objects whose keys are data (state names, tool names, source names). Their keys collapse to `{}`.
const MAPS: [&str; 5] =
    ["counts", "lanes", "rate_limits", "first_pass.rows[].changes_by_role", "first_pass.rows[].models"];

fn repo(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn join(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_string()
    } else {
        format!("{rel}.{name}")
    }
}

/// Field paths of a real output value. Keys only, never values. Arrays get `[]`.
fn walk(origin: &str, rel: &str, v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            let is_map = MAPS.contains(&rel);
            for (k, x) in m {
                let child = join(rel, if is_map { "{}" } else { k });
                out.insert(format!("{origin} {child}"));
                walk(origin, &child, x, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk(origin, &format!("{rel}[]"), x, out);
            }
        }
        _ => {}
    }
}

/// Field paths declared by a JSON Schema file (local `$ref`, `properties`, `items`, `oneOf`, `anyOf`).
fn schema_paths(origin: &str, root: &Value, node: &Value, rel: &str, out: &mut BTreeSet<String>) {
    if let Some(r) = node.get("$ref").and_then(Value::as_str) {
        let target = root.pointer(r.trim_start_matches('#')).expect("local $ref resolves");
        return schema_paths(origin, root, target, rel, out);
    }
    if let Some(props) = node.get("properties").and_then(Value::as_object) {
        for (k, sub) in props {
            let child = join(rel, k);
            out.insert(format!("{origin} {child}"));
            schema_paths(origin, root, sub, &child, out);
        }
    }
    for val in node.get("enum").and_then(Value::as_array).into_iter().flatten() {
        let text = val.as_str().map_or_else(|| val.to_string(), String::from);
        out.insert(format!("{origin} {rel}={text}"));
    }
    if let Some(items) = node.get("items") {
        schema_paths(origin, root, items, &format!("{rel}[]"), out);
    }
    for key in ["oneOf", "anyOf"] {
        for alt in node.get(key).and_then(Value::as_array).into_iter().flatten() {
            schema_paths(origin, root, alt, rel, out);
        }
    }
}

fn run_json(args: &[&str]) -> Value {
    let out =
        Command::new(BIN).args(args).env("FACTORY_VERDICTS", "tests/fixtures/no_such_verdicts.jsonl").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is one JSON object")
}

/// Runs `--mcp --demo`, one tools/call per entry, and returns each tool's JSON text in order.
fn mcp_tool_json(calls: &[(&str, Value)]) -> Vec<Value> {
    mcp_tool_json_at(&[], calls, "tests/fixtures/no_such_verdicts.jsonl")
}

/// Same, with extra flags for the server (for example `--tier summary`) and the verdict file it reads.
fn mcp_tool_json_at(extra: &[&str], calls: &[(&str, Value)], verdicts: &str) -> Vec<Value> {
    let mut child = Command::new(BIN)
        .args(["--mcp", "--demo"])
        .args(extra)
        .env("FACTORY_VERDICTS", verdicts)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})).unwrap();
        for (i, (name, args)) in calls.iter().enumerate() {
            let req = json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                "params": {"name": name, "arguments": args}});
            writeln!(stdin, "{req}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let replies: Vec<Value> =
        String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (0..calls.len())
        .map(|i| {
            let r = replies.iter().find(|r| r["id"] == json!(i + 2)).expect("a reply per request");
            assert_eq!(r["result"]["isError"], false, "{r}");
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        })
        .collect()
}

/// The frozen set: one `"<origin> <field path>"` line per path.
fn frozen() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for file in ["sessions", "events"] {
        let text = std::fs::read_to_string(repo(&format!("docs/schema/{file}.schema.json"))).unwrap();
        let schema: Value = serde_json::from_str(&text).unwrap();
        schema_paths(&format!("schema/{file}"), &schema, &schema, "", &mut out);
    }
    let all = run_json(&["--json", "--demo"]);
    let with_requests = run_json(&["--json", "--demo", "--session", "7f3a9c21"]);
    walk("json", "", &all, &mut out);
    walk("json", "", &with_requests, &mut out);
    // The first_pass fields only appear with a verdict file: read the synthetic one, never the real home.
    let verdicts = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_synthetic.jsonl");
    let out_v = Command::new(BIN).args(["--json", "--demo"]).env("FACTORY_VERDICTS", verdicts).output().unwrap();
    walk("json", "", &serde_json::from_slice::<Value>(&out_v.stdout).unwrap(), &mut out);

    let new: State = [("x".to_string(), (Source::Codex, Some("alive"), None, None))].into();
    walk("watch", "", &diff(&State::new(), &new, 1)[0], &mut out);
    // The event names the code emits, so a rename in src/watch.rs fails the lock too.
    for name in loopview::watch::EVENTS {
        out.insert(format!("code/watch event={name}"));
    }

    let tools = [
        ("list_sessions", json!({"limit": 2})),
        ("get_session", json!({"id": "7f3a9c21"})),
        ("health", json!({})),
        ("recent_errors", json!({"hours": 87600})),
    ];
    let replies = mcp_tool_json(&tools);
    for ((name, _), reply) in tools.iter().zip(&replies) {
        walk(&format!("mcp/{name}"), "", reply, &mut out);
    }
    // The health reply with a verdict file: the first_pass fields.
    let verdicts = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_synthetic.jsonl");
    let fp = mcp_tool_json_at(&[], &tools[2..3], verdicts);
    walk("mcp/health", "", &fp[0], &mut out);
    // --tier summary: the summary row fields. Only the rows are walked (the other keys are the detail ones).
    let summary = run_json(&["--json", "--demo", "--tier", "summary"]);
    walk("json-summary", "", &json!({"sessions": summary["sessions"]}), &mut out);
    let replies = mcp_tool_json_at(&["--tier", "summary"], &tools, "tests/fixtures/no_such_verdicts.jsonl");
    for ((name, _), reply) in tools.iter().zip(&replies) {
        if *name != "health" {
            walk(&format!("mcp-summary/{name}"), "", &json!({"sessions": reply["sessions"]}), &mut out);
        }
    }
    out
}

/// True when `text` has `schema_version <SCHEMA_VERSION>` as a whole number (not `10`).
fn names_version(text: &str, version: u64) -> bool {
    let needle = format!("schema_version {version}");
    text.match_indices(&needle)
        .any(|(i, _)| !text[i + needle.len()..].chars().next().is_some_and(|c| c.is_ascii_digit()))
}

#[test]
fn schema_fields_match_the_lock_for_this_version() {
    let lock = repo(&format!("docs/schema/v{SCHEMA_VERSION}.lock"));
    let have = frozen();
    let want: BTreeSet<String> = std::fs::read_to_string(&lock)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    let added: Vec<&String> = have.difference(&want).collect();
    if std::env::var_os("LOOPVIEW_WRITE_LOCK").is_some() {
        // Append-only: new fields are appended, nothing is ever removed. CI rejects a removed lock line.
        let mut all = want.clone();
        all.extend(have.iter().cloned());
        let text: String = all.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&lock, text).unwrap();
        return;
    }
    // A removed or renamed field (`-`) breaks consumers: it needs a version bump and a new lock file.
    let removed: Vec<String> = want.difference(&have).map(|l| format!("- {l}")).collect();
    assert!(
        removed.is_empty(),
        "schema_version {SCHEMA_VERSION} removed or renamed fields ({} differs). Removing or renaming a field needs a \
         version bump, a new lock file and a CHANGELOG line.\n{}",
        lock.display(),
        removed.join("\n")
    );
    // An added field (`+`) needs no bump, but the lock must record it, so a later removal is caught.
    assert!(
        added.is_empty(),
        "new fields are not in {} yet. Adding is allowed with no version bump: run \
         LOOPVIEW_WRITE_LOCK=1 cargo test --test schema_freeze to append them.\n{}",
        lock.display(),
        added.iter().map(|l| format!("+ {l}")).collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn changelog_names_the_current_schema_version() {
    let text = std::fs::read_to_string(repo("CHANGELOG.md")).unwrap_or_default();
    assert!(
        names_version(&text, SCHEMA_VERSION),
        "CHANGELOG.md has no line naming schema_version {SCHEMA_VERSION}. Add a CHANGELOG line for it."
    );
}

#[test]
fn version_match_ignores_longer_numbers() {
    assert!(names_version("schema_version 1 frozen", 1));
    assert!(!names_version("schema_version 10 only", 1));
    assert!(!names_version("no version here", 1));
}
