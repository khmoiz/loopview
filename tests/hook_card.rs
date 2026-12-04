//! `LOOPVIEW_CARD` in the hook sink: the sink line gets `card` only for a valid value, and `--json` links the
//! session to that card when a loaded card has the id. The card env is set on child processes only. Ids are invented.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const FLOW: &str = "tests/fixtures/flow_fixture.json";
const KNOWN: &str = "t_v3b_01";

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hook-card-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("cc/proj")).unwrap();
    std::fs::create_dir_all(d.join("state")).unwrap();
    d.canonicalize().unwrap()
}

/// Runs `--hook` with `LOOPVIEW_CARD` set to `card` (None = unset) on the child only.
fn hook(events: &Path, card: Option<&str>) {
    let mut cmd = Command::new(BIN);
    cmd.arg("--hook").env("LOOPVIEW_EVENTS", events).stdin(Stdio::piped()).stdout(Stdio::null());
    match card {
        Some(c) => cmd.env("LOOPVIEW_CARD", c),
        None => cmd.env_remove("LOOPVIEW_CARD"),
    };
    let mut child = cmd.spawn().unwrap();
    let payload = r#"{"hook_event_name":"Stop","session_id":"sess-card","cwd":"/w/plain-tree"}"#;
    child.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

/// One transcript in a folder with no card id in its name.
fn transcript(d: &Path) {
    let line = r#"{"type":"assistant","sessionId":"sess-card","timestamp":"2026-12-04T10:00:00Z","cwd":"/w/plain-tree","requestId":"r1","uuid":"u1","message":{"id":"m1","model":"model-a","content":[],"usage":{"input_tokens":1,"output_tokens":1}}}"#;
    std::fs::write(d.join("cc/proj/sess-card.jsonl"), format!("{line}\n")).unwrap();
}

fn card_in_json(d: &Path, events: &Path) -> serde_json::Value {
    let out = Command::new(BIN)
        .args(["--json", "--flow", FLOW, "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", events)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let s = doc["sessions"].as_array().unwrap().iter().find(|s| s["id"] == "sess-card").expect("session");
    s["card"].clone()
}

#[test]
fn sink_line_carries_a_valid_card_and_json_links_it() {
    let d = dir("valid");
    let events = d.join("state/events.jsonl");
    transcript(&d);
    hook(&events, Some(KNOWN));
    let text = std::fs::read_to_string(&events).unwrap();
    assert!(text.contains(&format!("\"card\":\"{KNOWN}\"")), "{text}");
    assert_eq!(card_in_json(&d, &events), serde_json::json!(KNOWN));
}

#[test]
fn bad_value_is_omitted_from_the_sink_line() {
    let d = dir("bad");
    let events = d.join("state/events.jsonl");
    for bad in ["", "t 01", "t/01", "t.01", &"x".repeat(65)] {
        let _ = std::fs::remove_file(&events);
        hook(&events, Some(bad));
        let text = std::fs::read_to_string(&events).unwrap();
        assert!(!text.contains("\"card\""), "{bad:?}: {text}");
    }
    let _ = std::fs::remove_file(&events);
    hook(&events, None);
    assert!(!std::fs::read_to_string(&events).unwrap().contains("\"card\""));
}

#[test]
fn unknown_sink_card_is_ignored_in_json() {
    let d = dir("unknown");
    let events = d.join("state/events.jsonl");
    transcript(&d);
    hook(&events, Some("t_not_loaded_99"));
    assert_eq!(card_in_json(&d, &events), serde_json::Value::Null);
}
