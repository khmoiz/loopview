//! `--watch --json` end to end on invented transcripts in a temp folder per test.
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// An old record time, so health is `-` (null) whatever agent processes run on the test machine.
fn transcript(id: &str) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{id}","timestamp":"2020-01-01T00:00:00Z","cwd":"/work/demo","requestId":"r1","uuid":"u1","message":{{"id":"m1","model":"model-a","content":[],"usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#
    ) + "\n"
}

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("watch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("proj")).unwrap();
    d
}

fn add(d: &Path, id: &str) {
    std::fs::write(d.join("proj").join(format!("{id}.jsonl")), transcript(id)).unwrap();
}

/// Starts the watch and gives its stdout lines on a channel.
fn start(d: &Path) -> (Child, mpsc::Receiver<String>) {
    let mut child =
        Command::new(BIN).args(["--watch", "--json", "--claude-code"]).arg(d).stdout(Stdio::piped()).spawn().unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    // The watch arms its folder watch a moment after start, and a change before that is never reported.
    // Add probe sessions until one event line comes, then drop that line so callers see only their own events.
    let mut n = 0;
    loop {
        add(d, &format!("probe{n}"));
        n += 1;
        if rx.recv_timeout(Duration::from_millis(500)).is_ok() {
            break;
        }
        assert!(n < 60, "the watch gave no event for 60 probe sessions: it did not start");
    }
    (child, rx)
}

fn next(rx: &mpsc::Receiver<String>) -> Value {
    serde_json::from_str(&rx.recv_timeout(Duration::from_secs(10)).expect("an event line")).unwrap()
}

#[test]
fn three_changes_give_three_events() {
    let d = dir("three");
    add(&d, "s0");
    let (mut child, rx) = start(&d);
    add(&d, "s1");
    let e1 = next(&rx);
    add(&d, "s2");
    let e2 = next(&rx);
    std::fs::remove_file(d.join("proj/s1.jsonl")).unwrap();
    let e3 = next(&rx);
    child.kill().unwrap();
    let got: Vec<_> = [&e1, &e2, &e3].iter().map(|e| (e["event"].clone(), e["session"].clone())).collect();
    let want = [("session_started", "s1"), ("session_started", "s2"), ("session_gone", "s1")];
    assert_eq!(got, want.map(|(e, s)| (Value::from(e), Value::from(s))));
    for e in [&e1, &e2, &e3] {
        assert_eq!(e["schema_version"], 1);
        assert_eq!(e["source"], "claude");
        assert!(e["time"].as_i64().is_some_and(|t| t > 0));
        assert!(e.get("from").is_some() && e.get("to").is_some(), "{e}");
    }
}

#[test]
fn no_change_gives_no_output() {
    let d = dir("quiet");
    add(&d, "s0");
    let (mut child, rx) = start(&d);
    sleep(Duration::from_secs(2));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), Vec::<String>::new());
}

#[test]
fn closed_reader_ends_the_watch_with_exit_0() {
    let d = dir("pipe");
    let mut child =
        Command::new(BIN).args(["--watch", "--json", "--claude-code"]).arg(&d).stdout(Stdio::piped()).spawn().unwrap();
    // Like `| head -1`: one thread reads one line, then drops the pipe.
    let out = child.stdout.take().unwrap();
    let (tx, rx_line) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(out).read_line(&mut line);
        let _ = tx.send(line);
    });
    // The watch arms its folder watch a moment after start. A session written before that is never reported,
    // so add a new session until one event line arrives.
    let mut n = 0;
    let line = loop {
        add(&d, &format!("s{n}"));
        n += 1;
        if let Ok(line) = rx_line.recv_timeout(Duration::from_millis(500)) {
            break line;
        }
        assert!(n < 60, "no event line after 60 sessions");
    };
    assert!(line.contains("session_started"), "{line}");
    add(&d, "s-last");
    for _ in 0..100 {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            return;
        }
        sleep(Duration::from_millis(100));
    }
    child.kill().unwrap();
    panic!("the watch did not end after its reader closed");
}

#[test]
fn watch_without_a_source_is_a_usage_error() {
    let out = Command::new(BIN).args(["--watch", "--json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = Command::new(BIN).args(["--watch"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// A missing source folder is named with the fix. The raw notify text must not show.
#[test]
fn missing_source_folder_gives_a_clear_line() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("watch-nohome-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(BIN).args(["--watch", "--json", "--claude-code"]).env("HOME", &home).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    let want = format!(
        "no folder {}: run Claude Code once, or pass the folder as an argument",
        home.join(".claude/projects").display()
    );
    assert!(err.contains(&want), "{err}");
    assert!(!err.contains("No path was found"), "{err}");
    assert!(!home.join(".claude/projects").exists(), "the folder must not be created");
}
