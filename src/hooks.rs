//! `--hook`: the agent hook sink. One hook JSON on stdin becomes one short line in `events.jsonl`.
//! The line keeps the event name, session id, time, cwd, the tool name of a failure and the notification type only:
//! never prompt text, tool input or tool output. Readers turn the lines into `waiting`, `gone` and detail marks.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::claude::Session;

/// Env override for the sink file path (a full file path).
pub const ENV_EVENTS: &str = "LOOPVIEW_EVENTS";
/// At this size the sink file moves to `events.jsonl.1` (the old `.1` is replaced).
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Largest stdin we read. A bigger payload (a huge tool output) is cut, fails to parse and writes nothing.
const MAX_INPUT: u64 = 4 * 1024 * 1024;
/// Marks kept per session for the detail view.
const MAX_MARKS: usize = 20;

/// `$LOOPVIEW_EVENTS`, else `$XDG_STATE_HOME/loopview/events.jsonl` when that is absolute,
/// else `~/.local/state/loopview/events.jsonl`. Same rule as the actions log.
pub fn events_path() -> PathBuf {
    if let Some(path) = std::env::var_os(ENV_EVENTS) {
        return PathBuf::from(path);
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    match std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(state) => state.join("loopview/events.jsonl"),
        None => home().join(".local/state/loopview/events.jsonl"),
    }
}

fn rotated(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".1");
    PathBuf::from(p)
}

/// A name or id we keep: 1 to 128 chars of letters, digits, `-`, `_`, `.` and `:`.
fn safe(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c))
}

/// Env var the agent's session sets to name its board card (read by the hook process).
pub const ENV_CARD: &str = "LOOPVIEW_CARD";

/// A card id from `LOOPVIEW_CARD`: 1 to 64 chars of letters, digits, `-` and `_`. Anything else is None.
fn card_value(s: Option<String>) -> Option<String> {
    s.filter(|c| {
        !c.is_empty() && c.len() <= 64 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    })
}

/// The sink line for one hook payload, or None when the payload is not a hook event.
pub fn line(input: &str, now: i64) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let event = text("hook_event_name").filter(|e| safe(e))?;
    let session = text("session_id").filter(|s| safe(s))?;
    let mut out = json!({"time": now, "event": event, "session": session});
    if let Some(cwd) = text("cwd").filter(|c| c.len() <= 4096) {
        out["cwd"] = json!(cwd);
    }
    if let Some(card) = card_value(std::env::var(ENV_CARD).ok()) {
        out["card"] = json!(card);
    }
    if event.ends_with("Failure") {
        if let Some(tool) = text("tool_name").filter(|t| safe(t)) {
            out["tool"] = json!(tool);
        }
    }
    if let Some(kind) = text("notification_type").filter(|t| safe(t)) {
        out["notification_type"] = json!(kind);
    }
    Some(out.to_string() + "\n")
}

/// Appends `line` to `path`, first moving a full file to `.1`. Errors are for tests; `--hook` ignores them.
/// A symlink at `path` is never written through (another user could point it at a file of yours).
/// On unix a new file gets mode 0600: the lines hold your folder paths.
pub fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::Error::other("events file is a symlink"));
    }
    // shortcut: two hooks that rotate at the same moment can both rename, and one old `.1` is lost. Fine for a
    // 5 MiB activity log. Take a lock file (or rotate in the reader) if users need every old line kept.
    if std::fs::metadata(path).is_ok_and(|m| m.len() + line.len() as u64 > MAX_BYTES) {
        std::fs::rename(path, rotated(path))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // shortcut: the symlink check above runs before the open, so a link made between the two is followed.
        // O_NOFOLLOW would close that gap, but its value differs per OS and CPU and std has no name for it.
        options.mode(0o600);
    }
    // One write of one short line: with append mode, two hooks at once do not mix their lines.
    options.open(path)?.write_all(line.as_bytes())
}

/// `--hook`: reads stdin, writes one line or nothing. Never fails, never prints.
pub fn run_stdin(now: i64) {
    let mut input = String::new();
    if std::io::stdin().take(MAX_INPUT).read_to_string(&mut input).is_err() {
        return;
    }
    if let Some(l) = line(&input, now) {
        let _ = append(&events_path(), &l);
    }
}

/// One sink line, read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub time: i64,
    pub event: String,
    pub tool: Option<String>,
    /// `notification_type` of a Notification line.
    pub kind: Option<String>,
    /// `card` of the line: the card the hook process named with `LOOPVIEW_CARD`.
    pub card: Option<String>,
}

/// Every sink line per session id, oldest first (`.1` before the current file). Bad lines are skipped.
pub fn read(path: &Path) -> HashMap<String, Vec<Event>> {
    let mut out: HashMap<String, Vec<Event>> = HashMap::new();
    for p in [rotated(path), path.to_path_buf()] {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            let (Some(time), Some(event), Some(session)) =
                (v.get("time").and_then(Value::as_i64), text("event"), text("session"))
            else {
                continue;
            };
            out.entry(session).or_default().push(Event {
                time,
                event,
                tool: text("tool"),
                kind: text("notification_type"),
                // The sink file is user-writable: check the card again on read, as on write.
                card: card_value(text("card")),
            });
        }
    }
    out
}

/// A detail-view mark: failures and compaction. None for other events.
fn mark(e: &Event) -> Option<String> {
    let tool = e.tool.as_deref().map(|t| format!(" {t}")).unwrap_or_default();
    match e.event.as_str() {
        "StopFailure" => Some("stop failed".into()),
        "PostToolUseFailure" => Some(format!("tool failed{tool}")),
        "PreCompact" => Some("compact start".into()),
        "PostCompact" => Some("compact end".into()),
        _ => None,
    }
}

/// Applies hook events on top of the process health from `procs::set_health`. Only the newest event at or after
/// the session's last transcript record counts: PermissionRequest or a `permission_prompt` Notification turns alive or stalled into
/// `waiting`; SessionEnd turns any recent health into `gone`. Stop fires after every turn: it never sets `gone`, it only ends `waiting`. Looping always wins. Also fills `marks`.
pub fn apply(sessions: &mut [Session], events: &HashMap<String, Vec<Event>>) {
    for s in sessions {
        let Some(list) = events.get(&s.id) else { continue };
        // The card of the newest sink line. A newer line without LOOPVIEW_CARD clears an older card: the session moved.
        // cardlink uses it only when a loaded card has that id.
        s.card_hint = list.iter().max_by_key(|e| e.time).and_then(|e| e.card.clone());
        let marks: Vec<_> = list.iter().filter_map(|e| Some((e.time, mark(e)?))).collect();
        s.marks = marks[marks.len().saturating_sub(MAX_MARKS)..].to_vec();
        let Some(last) = list.iter().filter(|e| s.last_record.is_none_or(|t| e.time >= t)).max_by_key(|e| e.time)
        else {
            continue;
        };
        s.health = match (s.health, last.event.as_str()) {
            (Some("alive" | "stalled"), "PermissionRequest") => Some("waiting"),
            (Some("alive" | "stalled"), "Notification") if last.kind.as_deref() == Some("permission_prompt") => {
                Some("waiting")
            }
            (Some(h), "SessionEnd") if h != "looping" => Some("gone"),
            (h, _) => h,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_keeps_only_named_fields() {
        let input = r#"{"hook_event_name":"PostToolUseFailure","session_id":"s-1","cwd":"/w/a","tool_name":"Bash",
            "tool_input":{"command":"secret"},"prompt":"secret","error":"secret"}"#;
        let l = line(input, 7).unwrap();
        assert!(!l.contains("secret"), "{l}");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(
            v,
            json!({"time": 7, "event": "PostToolUseFailure", "session": "s-1", "cwd": "/w/a", "tool": "Bash"})
        );
    }

    #[test]
    fn bad_input_gives_no_line() {
        for bad in [
            "",
            "not json",
            "[]",
            "{}",
            r#"{"hook_event_name":"Stop"}"#,
            r#"{"session_id":"a"}"#,
            r#"{"hook_event_name":"Stop","session_id":"a b"}"#,
            r#"{"hook_event_name":1,"session_id":"a"}"#,
        ] {
            assert_eq!(line(bad, 1), None, "{bad}");
        }
    }

    fn ev(time: i64, event: &str) -> Event {
        Event { time, event: event.into(), tool: None, kind: None, card: None }
    }

    fn note(time: i64, kind: &str) -> Event {
        Event { kind: Some(kind.into()), ..ev(time, "Notification") }
    }

    #[test]
    fn newest_event_after_last_record_sets_health() {
        let s = |id: &str, h| Session { id: id.into(), last_record: Some(100), health: h, ..Default::default() };
        let mut list = vec![
            s("wait", Some("alive")),
            s("old", Some("alive")),
            s("loop", Some("looping")),
            s("end", Some("stalled")),
            s("back", Some("alive")),
            s("dead", Some("gone")),
            s("turn", Some("alive")),
            s("stop", Some("stalled")),
            s("idle", Some("alive")),
            s("perm", Some("alive")),
        ];
        let events = HashMap::from([
            ("wait".to_string(), vec![ev(100, "PermissionRequest")]),
            ("old".to_string(), vec![ev(99, "Notification")]),
            ("loop".to_string(), vec![ev(101, "PermissionRequest")]),
            ("end".to_string(), vec![ev(101, "PermissionRequest"), ev(102, "SessionEnd")]),
            ("back".to_string(), vec![ev(101, "PermissionRequest"), ev(102, "PostToolUse")]),
            ("dead".to_string(), vec![ev(101, "Notification")]),
            ("turn".to_string(), vec![ev(101, "PermissionRequest"), ev(102, "Stop")]),
            ("stop".to_string(), vec![ev(101, "Stop")]),
            ("idle".to_string(), vec![note(101, "idle_prompt")]),
            ("perm".to_string(), vec![note(101, "permission_prompt")]),
        ]);
        apply(&mut list, &events);
        let got: Vec<_> = list.iter().map(|s| s.health).collect();
        let want =
            ["waiting", "alive", "looping", "gone", "alive", "gone", "alive", "stalled", "alive", "waiting"].map(Some);
        assert_eq!(got, want);
    }

    #[test]
    fn the_newest_line_decides_the_card_and_read_checks_it() {
        let carded = |t, c: &str| Event { card: Some(c.into()), ..ev(t, "PostToolUse") };
        let mut list =
            vec![Session { id: "a".into(), ..Default::default() }, Session { id: "b".into(), ..Default::default() }];
        let events = HashMap::from([
            // a moved off its card: the newer line has no LOOPVIEW_CARD
            ("a".to_string(), vec![carded(1, "t1"), ev(2, "PostToolUse")]),
            ("b".to_string(), vec![ev(1, "PostToolUse"), carded(2, "t2")]),
        ]);
        apply(&mut list, &events);
        assert_eq!(list[0].card_hint, None);
        assert_eq!(list[1].card_hint.as_deref(), Some("t2"));
        // A hand-edited sink line with a bad card is dropped on read.
        let dir = std::env::temp_dir().join(format!("lv-card-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("events.jsonl");
        std::fs::write(&f, "{\"time\":1,\"event\":\"PostToolUse\",\"session\":\"s\",\"card\":\"../etc\"}\n").unwrap();
        assert_eq!(read(&f)["s"][0].card, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failures_and_compaction_become_marks() {
        let mut list = vec![Session { id: "a".into(), ..Default::default() }];
        let fail =
            Event { time: 5, event: "PostToolUseFailure".into(), tool: Some("Bash".into()), kind: None, card: None };
        let events = HashMap::from([("a".to_string(), vec![ev(1, "PreCompact"), ev(2, "Stop"), fail])]);
        apply(&mut list, &events);
        assert_eq!(list[0].marks, [(1, "compact start".to_string()), (5, "tool failed Bash".to_string())]);
    }
}
