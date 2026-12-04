//! `--statusline` end to end: output, bad input, timing, wrapping, and `--json` `rate_limits.claude` from a sink.
//! Each test uses its own temp folder and points `LOOPVIEW_EVENTS` there. All ids and numbers are invented.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

const SNAPSHOT: &str = r#"{"session_id":"sl-test-1","model":{"id":"claude-test-1","display_name":"Test"},
"workspace":{"current_dir":"/w/private"},"cost":{"total_cost_usd":1.25},
"context_window":{"used_percentage":42,"context_window_size":200000},
"rate_limits":{"five_hour":{"used_percentage":30,"resets_at":4102444800},"seven_day":{"used_percentage":12,"resets_at":4102444800}}}"#;

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("statusline-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("cc")).unwrap();
    d
}

fn statusline(events: &Path, input: &str, wrap: Option<&str>) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("--statusline").env("LOOPVIEW_EVENTS", events).env_remove("LOOPVIEW_STATUSLINE_CMD");
    if let Some(w) = wrap {
        cmd.env("LOOPVIEW_STATUSLINE_CMD", w);
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn prints_status_and_appends_a_cost_free_snapshot() {
    let d = dir("good");
    let events = d.join("events.jsonl");
    let out = statusline(&events, SNAPSHOT, None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ctx 42% · 5h 30% · wk 12%\n");
    let text = std::fs::read_to_string(&events).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(!text.contains("cost") && !text.contains("private"), "{text}");
}

#[test]
fn bad_input_exits_0_prints_and_writes_nothing() {
    let d = dir("bad");
    let events = d.join("events.jsonl");
    for bad in ["", "{", "null", "[1]", r#"{"session_id":"a b"}"#, "\u{0}binary"] {
        let out = statusline(&events, bad, None);
        assert_eq!(out.status.code(), Some(0), "{bad:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "loopview\n", "{bad:?}");
        assert!(!events.exists(), "{bad:?} wrote the sink");
    }
}

#[test]
fn finishes_under_20_ms() {
    let d = dir("time");
    let events = d.join("events.jsonl");
    // Best of five: the first run can pay for a cold disk cache.
    let best = (0..5)
        .map(|_| {
            let start = Instant::now();
            statusline(&events, SNAPSHOT, None);
            start.elapsed()
        })
        .min()
        .unwrap();
    assert!(best < Duration::from_millis(20), "took {best:?}");
}

#[test]
fn wrapped_command_gets_stdin_and_its_output_is_printed() {
    let d = dir("wrap");
    let events = d.join("events.jsonl");
    let out = statusline(&events, SNAPSHOT, Some("printf 'mine:'; wc -c | tr -d ' '"));
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("mine:{}", SNAPSHOT.len()));
    assert!(events.exists(), "the snapshot is saved when wrapping too");
}

#[test]
fn json_shows_claude_limits_from_the_snapshot() {
    let d = dir("json");
    let events = d.join("events.jsonl");
    statusline(&events, SNAPSHOT, None);
    let out = Command::new(BIN)
        .args(["--json", "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", &events)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let c = &v["rate_limits"]["claude"];
    assert_eq!(c["primary"]["used_percent"], 30.0, "{c}");
    assert_eq!(c["primary"]["window_minutes"], 300);
    assert_eq!(c["secondary"]["used_percent"], 12.0);
    assert_eq!(c["secondary"]["window_minutes"], 10080);
}
