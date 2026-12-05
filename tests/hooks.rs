//! `--hook` sink end to end: bad input, timing, rotation, and `waiting` / `session_gone` from a sink file.
//! Each test uses its own temp folder and points `LOOPVIEW_EVENTS` there. All ids and paths are invented.
use std::io::Write;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Child;
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hooks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("cc/proj")).unwrap();
    std::fs::create_dir_all(d.join("state")).unwrap();
    std::fs::create_dir_all(d.join("work")).unwrap();
    // lsof and /proc give the real path (macOS temp dirs are behind a symlink).
    d.canonicalize().unwrap()
}

fn hook(events: &Path, input: &str) -> std::process::Output {
    let mut child = Command::new(BIN)
        .arg("--hook")
        .env("LOOPVIEW_EVENTS", events)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn payload(event: &str, id: &str) -> String {
    format!(
        r#"{{"hook_event_name":"{event}","session_id":"{id}","cwd":"/w/x","prompt":"private words","tool_input":{{"command":"ls"}}}}"#
    )
}

#[test]
fn bad_input_exits_0_and_writes_nothing() {
    let d = dir("bad");
    let events = d.join("state/events.jsonl");
    for bad in ["", "{", "null", "[1]", r#"{"hook_event_name":"Stop"}"#, "\u{0}\u{1}binary"] {
        let out = hook(&events, bad);
        assert_eq!(out.status.code(), Some(0), "{bad:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{bad:?}");
        assert!(!events.exists(), "{bad:?} wrote the sink");
    }
    // Other flags next to --hook do not make it fail.
    let out =
        Command::new(BIN).args(["--hook", "--nope"]).env("LOOPVIEW_EVENTS", &events).stdin(Stdio::null()).output();
    assert_eq!(out.unwrap().status.code(), Some(0));
    assert!(!events.exists());
}

#[test]
fn good_input_appends_one_private_free_line() {
    let d = dir("good");
    let events = d.join("state/sub/events.jsonl");
    assert_eq!(hook(&events, &payload("Notification", "s-1")).status.code(), Some(0));
    assert_eq!(hook(&events, &payload("Stop", "s-1")).status.code(), Some(0));
    let text = std::fs::read_to_string(&events).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert!(!text.contains("private") && !text.contains("ls"), "{text}");
    let v: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!((v["event"].as_str(), v["session"].as_str()), (Some("Notification"), Some("s-1")));
}

#[cfg(unix)]
#[test]
fn sink_file_is_0600_and_a_symlink_is_never_written_through() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("perm");
    let events = d.join("state/events.jsonl");
    hook(&events, r#"{"hook_event_name":"Notification","session_id":"s-1","notification_type":"idle_prompt"}"#);
    assert_eq!(std::fs::metadata(&events).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(loopview::hooks::read(&events)["s-1"][0].kind.as_deref(), Some("idle_prompt"));
    // A link at the sink path: the hook still exits 0, and the target stays as it was.
    let target = d.join("target.txt");
    std::fs::write(&target, "keep\n").unwrap();
    let link = d.join("state/linked.jsonl");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(hook(&link, &payload("Stop", "s-1")).status.code(), Some(0));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep\n");
}

#[test]
fn hook_takes_less_than_20_ms() {
    let d = dir("time");
    let events = d.join("state/events.jsonl");
    let input = payload("PermissionRequest", "s-1");
    hook(&events, &input);
    // Best of five: one slow run on a busy CI machine is noise, a slow sink is slow every time.
    let best = (0..5)
        .map(|_| {
            let t = Instant::now();
            hook(&events, &input);
            t.elapsed()
        })
        .min()
        .unwrap();
    assert!(best < Duration::from_millis(20), "--hook took {best:?}");
}

#[test]
fn full_sink_rotates_to_dot_1() {
    let d = dir("rotate");
    let events = d.join("state/events.jsonl");
    std::fs::write(&events, "x".repeat(loopview::hooks::MAX_BYTES as usize)).unwrap();
    hook(&events, &payload("Stop", "s-1"));
    let old = d.join("state/events.jsonl.1");
    assert_eq!(std::fs::metadata(&old).unwrap().len(), loopview::hooks::MAX_BYTES);
    assert_eq!(std::fs::read_to_string(&events).unwrap().lines().count(), 1);
    // Lines in `.1` still count when read back.
    std::fs::write(&old, std::fs::read_to_string(&events).unwrap()).unwrap();
    std::fs::write(&events, "").unwrap();
    assert_eq!(loopview::hooks::read(&events)["s-1"].len(), 1);
}

#[cfg(unix)]
/// A transcript whose one record is now, in `cwd`.
fn transcript(d: &Path, id: &str, cwd: &Path) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let ts = loopview::data::iso_utc(now);
    let line = format!(
        r#"{{"type":"assistant","sessionId":"{id}","timestamp":"{ts}","cwd":"{}","requestId":"r1","uuid":"u1","message":{{"id":"m1","model":"model-a","content":[],"usage":{{"input_tokens":1,"output_tokens":1}}}}}}"#,
        cwd.display()
    );
    std::fs::write(d.join("cc/proj").join(format!("{id}.jsonl")), line + "\n").unwrap();
}

/// A fake agent process: `sleep` started through a link named `claude`, running in `cwd`.
#[cfg(unix)]
struct Agent(Child);

#[cfg(unix)]
impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
fn agent(d: &Path, cwd: &Path) -> Agent {
    let bin = d.join("claude");
    // A link, not a copy: macOS kills a copied system binary. The process name comes from the link name.
    std::os::unix::fs::symlink("/bin/sleep", &bin).unwrap();
    Agent(Command::new(&bin).arg("60").current_dir(cwd).spawn().unwrap())
}

#[cfg(unix)]
#[test]
fn sink_file_gives_waiting_in_json() {
    let d = dir("json");
    let (events, work) = (d.join("state/events.jsonl"), d.join("work"));
    transcript(&d, "sess-wait", &work);
    let _agent = agent(&d, &work);
    std::thread::sleep(Duration::from_millis(200));
    hook(&events, &payload("PermissionRequest", "sess-wait"));
    let out =
        Command::new(BIN).args(["--json", "--claude-code"]).arg(d.join("cc")).env("LOOPVIEW_EVENTS", &events).output();
    let v: Value = serde_json::from_slice(&out.unwrap().stdout).unwrap();
    let s = v["sessions"].as_array().unwrap().iter().find(|s| s["id"] == "sess-wait").expect("the session");
    assert_eq!(s["health"], "waiting", "{s}");
}

#[cfg(unix)]
#[test]
fn permission_denied_gives_blocked_and_keeps_no_text() {
    let d = dir("blocked");
    let (events, work) = (d.join("state/events.jsonl"), d.join("work"));
    transcript(&d, "sess-block", &work);
    let _agent = agent(&d, &work);
    std::thread::sleep(Duration::from_millis(200));
    // Synthetic payload: the reason and the tool input carry text that must never reach the sink.
    let input = r#"{"hook_event_name":"PermissionDenied","session_id":"sess-block","cwd":"/w/x","tool_name":"Bash","tool_use_id":"toolu_fake1","tool_input":{"command":"secret-cmd"},"reason":"[Synthetic Verdict Text]"}"#;
    hook(&events, input);
    let sink = std::fs::read_to_string(&events).unwrap();
    assert!(!sink.contains("secret-cmd") && !sink.contains("Synthetic Verdict"), "{sink}");
    let out =
        Command::new(BIN).args(["--json", "--claude-code"]).arg(d.join("cc")).env("LOOPVIEW_EVENTS", &events).output();
    let v: Value = serde_json::from_slice(&out.unwrap().stdout).unwrap();
    let s = v["sessions"].as_array().unwrap().iter().find(|s| s["id"] == "sess-block").expect("the session");
    assert_eq!(
        (&s["health"], &s["blocked_reason"], &s["permission_denials"]),
        (&Value::from("blocked"), &Value::from("permission_denied"), &Value::from(1)),
        "{s}"
    );
}

#[cfg(unix)]
#[test]
fn watch_shows_waiting_then_session_end_is_gone_at_once() {
    let d = dir("watch");
    // The events folder does not exist yet: the watch must make it and still see the first line.
    let (events, work) = (d.join("new/state/events.jsonl"), d.join("work"));
    transcript(&d, "sess-live", &work);
    let _agent = agent(&d, &work);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!events.parent().unwrap().exists());
    // Agent kills the watch on drop, also when an assert fails.
    let mut watch = Agent(
        Command::new(BIN)
            .args(["--watch", "--json", "--claude-code"])
            .arg(d.join("cc"))
            .env("LOOPVIEW_EVENTS", &events)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let out = watch.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(1000));
    let next =
        || -> Value { serde_json::from_str(&rx.recv_timeout(Duration::from_secs(10)).expect("an event")).unwrap() };
    hook(&events, &payload("PermissionRequest", "sess-live"));
    let e1 = next();
    // Stop ends the turn, not the session: back to alive, never gone.
    hook(&events, &payload("Stop", "sess-live"));
    let e_stop = next();
    hook(&events, &payload("SessionEnd", "sess-live"));
    let t = Instant::now();
    let e2 = next();
    let waited = t.elapsed();
    drop(watch);
    assert_eq!(
        (e1["event"].as_str(), e1["from"].as_str(), e1["to"].as_str()),
        (Some("health_changed"), Some("alive"), Some("waiting"))
    );
    assert_eq!(
        (e_stop["event"].as_str(), e_stop["from"].as_str(), e_stop["to"].as_str()),
        (Some("health_changed"), Some("waiting"), Some("alive"))
    );
    assert_eq!((e2["event"].as_str(), e2["to"].as_str()), (Some("session_gone"), Some("gone")));
    // The agent process still runs: only the hook line can end the session this fast.
    assert!(waited < Duration::from_secs(5), "{waited:?}");
}
