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

#[test]
fn wrapped_command_past_the_timeout_gives_our_own_line() {
    let d = dir("slow");
    let events = d.join("events.jsonl");
    let start = Instant::now();
    let out = statusline(&events, SNAPSHOT, Some("sleep 5; echo late"));
    assert!(start.elapsed() < Duration::from_secs(4), "waited {:?}", start.elapsed());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ctx 42% · 5h 30% · wk 12%\n");
}

#[test]
fn wrapped_command_that_closes_stdout_and_keeps_running_is_cut_at_the_timeout() {
    let d = dir("closed");
    let events = d.join("events.jsonl");
    let start = Instant::now();
    let out = statusline(&events, SNAPSHOT, Some("echo theirs; exec >&-; sleep 5"));
    assert!(start.elapsed() < Duration::from_secs(4), "waited {:?}", start.elapsed());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "theirs\n");
}

#[test]
fn wrapped_command_that_reads_late_still_gets_all_stdin() {
    let d = dir("late");
    let events = d.join("events.jsonl");
    let big = format!("{}{}", SNAPSHOT, " ".repeat(256 * 1024));
    let out = statusline(&events, &big, Some("sleep 0.3; wc -c | tr -d ' '"));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), big.len().to_string());
}

#[test]
fn statusline_counts_only_as_the_first_argument() {
    let d = dir("first");
    let events = d.join("events.jsonl");
    let mut child = Command::new(BIN)
        .args(["--demo", "--json", "--statusline"])
        .env("LOOPVIEW_EVENTS", &events)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(SNAPSHOT.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).starts_with("ctx "), "statusline mode from a later argument");
    assert!(!events.exists(), "a later --statusline wrote the sink");
}

#[test]
fn json_sessions_carry_context_percent() {
    let out = Command::new(BIN).args(["--demo", "--json"]).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = v["sessions"].as_array().unwrap();
    let s = list.iter().find(|s| s["id"] == "7f3a9c21-4b8e-4d2a-9e61-0c5d8b2f1a47").unwrap();
    assert_eq!(s["context_percent"], 74.0);
    assert!(list.iter().all(|s| s.get("context_percent").is_some()), "context_percent missing, not null");
}
