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

/// Longest wait for loopview to exit. Generous for a loaded machine; a test that hits it has a wrapper that never got cut.
const EXIT_DEADLINE: Duration = Duration::from_secs(30);

/// Like `statusline`, but polls for loopview's exit up to `deadline`. Kills it and fails when it does not exit.
fn statusline_within(events: &Path, input: &str, wrap: Option<&str>, deadline: Duration) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("--statusline").env("LOOPVIEW_EVENTS", events).env_remove("LOOPVIEW_STATUSLINE_CMD");
    if let Some(w) = wrap {
        cmd.env("LOOPVIEW_STATUSLINE_CMD", w);
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let end = Instant::now() + deadline;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= end {
            let _ = child.kill();
            panic!("loopview still running after {deadline:?}: the wrapper was not cut at its timeout");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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
#[cfg(unix)] // the wrap runs `sh -c`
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

/// Each Claude window names its provider and tool, and its kind comes from its length.
#[test]
fn json_claude_windows_carry_provider_tool_and_window_kind() {
    let d = dir("kind");
    let events = d.join("events.jsonl");
    statusline(&events, SNAPSHOT, None);
    let out = Command::new(BIN)
        .args(["--json", "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", &events)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let c = &v["rate_limits"]["claude"];
    assert_eq!(c["primary"]["provider"], "anthropic");
    assert_eq!(c["primary"]["tool"], "claude-code");
    assert_eq!(c["primary"]["window_kind"], "5h");
    assert_eq!(c["secondary"]["provider"], "anthropic");
    assert_eq!(c["secondary"]["tool"], "claude-code");
    assert_eq!(c["secondary"]["window_kind"], "weekly");
}

#[test]
fn wrapped_command_past_the_timeout_gives_our_own_line() {
    // The wrapper's output is discarded only when it times out. A wrapper that waits instead prints "late".
    let d = dir("slow");
    let events = d.join("events.jsonl");
    let out = statusline_within(&events, SNAPSHOT, Some("sleep 5; echo late"), EXIT_DEADLINE);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ctx 42% · 5h 30% · wk 12%\n");
}

#[test]
#[cfg(unix)] // the wrap runs `sh -c`
fn wrapped_command_that_closes_stdout_and_keeps_running_is_cut_at_the_timeout() {
    // The wrapper writes its shell pid first. Loopview kills and reaps that shell before it exits, so after
    // loopview exits the pid must be gone. A wrapper that never kills leaves the shell running (no clock involved).
    let d = dir("closed");
    let events = d.join("events.jsonl");
    let pid_file = d.join("wrap.pid");
    let wrap = format!("echo $$ > {}; echo theirs; exec >&-; sleep 60", pid_file.display());
    let out = statusline_within(&events, SNAPSHOT, Some(&wrap), EXIT_DEADLINE);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "theirs\n");
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let alive = Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success();
    assert!(!alive, "the wrapper's shell {} is still running after loopview exited", pid.trim());
}

#[test]
#[cfg(unix)] // the wrap runs `sh -c`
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

/// One Claude transcript line for `id` with an old record time, so health stays null on any test machine.
fn transcript(d: &Path, id: &str) {
    let line = format!(
        r#"{{"type":"assistant","sessionId":"{id}","timestamp":"2020-01-01T00:00:00Z","cwd":"/work/demo","requestId":"r1","uuid":"u1","message":{{"id":"m1","model":"model-a","content":[],"usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#
    );
    std::fs::create_dir_all(d.join("cc/proj")).unwrap();
    std::fs::write(d.join("cc/proj").join(format!("{id}.jsonl")), line + "\n").unwrap();
}

/// Two sink lines out of time order: the newer one (time 2000, 61%) is first in the file.
fn out_of_order_sink(events: &Path) {
    let line = |t: i64, pct: u32| {
        format!(
            r#"{{"time":{t},"event":"statusline","session":"sl-test-1","context_pct":{pct},"rate_limits":{{"primary":{{"used_percent":{pct},"window_minutes":300,"resets_at":4102444800}}}}}}"#
        )
    };
    std::fs::write(events, format!("{}\n{}\n", line(2000, 61), line(1000, 15))).unwrap();
}

#[test]
fn json_takes_the_newest_snapshot_by_time_with_its_context_time() {
    let d = dir("order");
    let events = d.join("events.jsonl");
    transcript(&d, "sl-test-1");
    out_of_order_sink(&events);
    let out = Command::new(BIN)
        .args(["--json", "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", &events)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let s = v["sessions"].as_array().unwrap().iter().find(|s| s["id"] == "sl-test-1").expect("session").clone();
    assert_eq!((s["context_percent"].clone(), s["context_time"].clone()), (61.0.into(), 2000.into()), "{s}");
    assert_eq!(v["rate_limits"]["claude"]["primary"]["used_percent"], 61.0);
}

#[test]
fn mcp_list_sessions_carries_context_and_rate_limits() {
    let d = dir("mcp");
    let events = d.join("events.jsonl");
    transcript(&d, "sl-test-1");
    out_of_order_sink(&events);
    let mut child = Command::new(BIN)
        .args(["--mcp", "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", &events)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}}"#;
    writeln!(child.stdin.take().unwrap(), "{call}").unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let v: Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let s = &v["sessions"][0];
    assert_eq!((s["context_percent"].clone(), s["context_time"].clone()), (61.0.into(), 2000.into()), "{s}");
    assert_eq!(v["rate_limits"]["claude"]["primary"]["used_percent"], 61.0, "{v}");
    assert!(v["rate_limits"].get("codex").is_some_and(Value::is_null), "same shape as --json");
}

#[test]
fn watch_sends_rate_limit_reached_for_claude_from_a_snapshot() {
    use std::io::{BufRead, BufReader};
    let d = dir("watch");
    let events = d.join("events.jsonl");
    transcript(&d, "sl-test-1");
    let mut child = Command::new(BIN)
        .args(["--watch", "--json", "--claude-code"])
        .arg(d.join("cc"))
        .env("LOOPVIEW_EVENTS", &events)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(1000));
    statusline(&events, &SNAPSHOT.replace(r#""used_percentage":30"#, r#""used_percentage":100"#), None);
    let line = rx.recv_timeout(Duration::from_secs(10));
    // Stop the watch before any assert: a live child keeps the test's output pipe open.
    child.kill().unwrap();
    child.wait().unwrap();
    let line = line.expect("an event line");
    let e: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        (e["event"].as_str(), e["source"].as_str(), e["to"].as_str()),
        (Some("rate_limit_reached"), Some("claude"), Some("primary")),
        "{e}"
    );
    assert_eq!(e["session"], "sl-test-1");
}
