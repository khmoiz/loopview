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

/// The `event` of a statusline snapshot line. `read` skips these lines, so a snapshot never hides a hook event.
pub const STATUSLINE: &str = "statusline";
/// Env var: a statusline command `--statusline` wraps (run with `sh -c`, stdin passed through, its output printed).
pub const ENV_STATUSLINE_CMD: &str = "LOOPVIEW_STATUSLINE_CMD";

/// The sink line for one Claude Code statusline payload, or None when it has no safe session id.
/// Keeps session id, time, model id, context percent and the 5 h and 7 day limit windows. Never cost or workspace.
/// Windows are stored in the Codex shape (`used_percent`, `window_minutes`, `resets_at`), so `ratelimit` reads them.
pub fn statusline_line(input: &str, now: i64) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    let session = v.get("session_id").and_then(Value::as_str).filter(|s| safe(s))?;
    let mut out = json!({"time": now, "event": STATUSLINE, "session": session});
    if let Some(model) = v.pointer("/model/id").and_then(Value::as_str).filter(|m| safe(m)) {
        out["model"] = json!(model);
    }
    if let Some(pct) = v.pointer("/context_window/used_percentage").and_then(Value::as_f64) {
        out["context_pct"] = json!(pct);
    }
    let window = |k: &str, minutes: u64| {
        let w = v.pointer(&format!("/rate_limits/{k}"))?;
        let used = w.get("used_percentage")?.as_f64()?;
        Some(
            json!({"used_percent": used, "window_minutes": minutes, "resets_at": w.get("resets_at").and_then(Value::as_i64)}),
        )
    };
    let (primary, secondary) =
        (window("five_hour", crate::ratelimit::FIVE_HOURS), window("seven_day", crate::ratelimit::WEEK));
    if primary.is_some() || secondary.is_some() {
        // Claude sends no reached type: a window at 100% or more is the reached limit (`--watch` `rate_limit_reached`).
        let full = |w: &Option<Value>| w.as_ref().and_then(|w| w["used_percent"].as_f64()).is_some_and(|p| p >= 100.0);
        let reached =
            [("primary", &primary), ("secondary", &secondary)].into_iter().find(|(_, w)| full(w)).map(|(k, _)| k);
        out["rate_limits"] = json!({"primary": primary, "secondary": secondary, "rate_limit_reached_type": reached});
    }
    Some(out.to_string() + "\n")
}

/// The short status text for one sink line: `ctx 42% · 5h 30% · wk 12%`. Parts with no data are left out.
pub fn status_text(line: &str) -> String {
    let v: Value = serde_json::from_str(line).unwrap_or_default();
    let mut parts = Vec::new();
    if let Some(p) = v.get("context_pct").and_then(Value::as_f64) {
        parts.push(format!("ctx {p:.0}%"));
    }
    for (slot, label) in [("primary", "5h"), ("secondary", "wk")] {
        if let Some(p) = v.pointer(&format!("/rate_limits/{slot}/used_percent")).and_then(Value::as_f64) {
            parts.push(format!("{label} {p:.0}%"));
        }
    }
    if parts.is_empty() {
        "loopview".to_string()
    } else {
        parts.join(" · ")
    }
}

/// `--statusline`: reads stdin, appends the snapshot, prints one line. With `LOOPVIEW_STATUSLINE_CMD` it prints
/// that command's output instead (same stdin). Never fails: bad input prints `loopview` and writes nothing.
pub fn run_statusline(now: i64) {
    let mut input = String::new();
    let _ = std::io::stdin().take(MAX_INPUT).read_to_string(&mut input);
    let line = statusline_line(&input, now);
    if let Some(l) = &line {
        let _ = append(&events_path(), l);
    }
    let wrapped =
        std::env::var(ENV_STATUSLINE_CMD).ok().filter(|c| !c.trim().is_empty()).and_then(|cmd| wrap(&cmd, input));
    let mut out = std::io::stdout().lock();
    let _ = match wrapped {
        Some(bytes) => out.write_all(&bytes),
        None => writeln!(out, "{}", status_text(line.as_deref().unwrap_or("{}"))),
    };
}

/// Longest time a wrapped statusline command may run. After it the child is killed and loopview prints its own line.
pub const WRAP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Runs `cmd` with `sh -c`, `input` on its stdin. Its stdout, or None when it fails to start or runs past
/// WRAP_TIMEOUT. Stdin and stdout move on their own threads, so a child that reads late cannot block us.
fn wrap(cmd: &str, input: String) -> Option<Vec<u8>> {
    use std::process::{Command, Stdio};
    no_inherit_std_handles();
    let mut child = Command::new("sh")
        .args(["-c", cmd])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let mut stdout = child.stdout.take()?;
    let deadline = std::time::Instant::now() + WRAP_TIMEOUT;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // A status line is short: keep at most 64 KiB.
        let _ = (&mut stdout).take(64 * 1024).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    match rx.recv_timeout(WRAP_TIMEOUT) {
        Ok(buf) => {
            // The child may close stdout and keep running: wait only until the same deadline.
            while matches!(child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
                let _ = child.wait();
            }
            Some(buf)
        }
        Err(_) => {
            // shortcut: only `sh` is killed. A grandchild lives on, but it holds no pipe of ours or our caller's.
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// Windows: the child inherits every inheritable handle, and its grandchildren too. Our own stdin, stdout and
/// stderr are the caller's pipes, so a grandchild left after the kill (`sleep 5`) kept the caller waiting for
/// EOF past the timeout (#187). Clear their inherit flag. The child's own pipes are set up by `Command`.
#[cfg(windows)]
fn no_inherit_std_handles() {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle has no preconditions. SetHandleInformation fails harmlessly on a null or bad handle.
        unsafe {
            SetHandleInformation(GetStdHandle(id), HANDLE_FLAG_INHERIT, 0);
        }
    }
}

#[cfg(not(windows))]
fn no_inherit_std_handles() {}

/// What the newest statusline lines say: the newest Claude limit snapshot, and per session the newest context
/// percent with its snapshot time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statusline {
    pub rate_limits: Option<crate::ratelimit::RateLimits>,
    pub context: HashMap<String, (f64, i64)>,
    /// Every Claude limit snapshot in the sink, for the burn rate. Not kept by the viewer's join.
    pub history: Vec<crate::ratelimit::RateLimits>,
}

/// Reads the statusline lines of the sink. The newest `time` wins, not the file order (on equal times the later
/// line wins, `.1` before the current file). Bad lines are skipped.
pub fn read_statusline(path: &Path) -> Statusline {
    let mut out = Statusline::default();
    for p in [rotated(path), path.to_path_buf()] {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if v.get("event").and_then(Value::as_str) != Some(STATUSLINE) {
                continue;
            }
            let (Some(time), Some(session)) =
                (v.get("time").and_then(Value::as_i64), v.get("session").and_then(Value::as_str))
            else {
                continue;
            };
            if let Some(pct) = v.get("context_pct").and_then(Value::as_f64) {
                if out.context.get(session).is_none_or(|(_, old)| time >= *old) {
                    out.context.insert(session.to_string(), (pct, time));
                }
            }
            if let Some(r) = v.get("rate_limits").and_then(|r| crate::ratelimit::from_payload(r, time)) {
                if out.rate_limits.as_ref().is_none_or(|old| time >= old.time) {
                    out.rate_limits = Some(r.clone());
                }
                out.history.push(r);
            }
        }
    }
    if let Some(r) = out.rate_limits.as_mut() {
        crate::ratelimit::with_prior(r, &out.history);
        crate::ratelimit::with_gate(r, &out.history);
    }
    out
}

/// Joins the snapshots into the loaded data: the Claude limits go into `rates` as `claude`, and each session gets
/// its context percent and snapshot time (None without a snapshot). The screen, `--json`, `--watch` and `--mcp` call it.
pub fn join_statusline(
    sessions: &mut [Session],
    rates: &mut std::collections::BTreeMap<String, crate::ratelimit::RateLimits>,
    sl: &Statusline,
) {
    if let Some(r) = &sl.rate_limits {
        let mut r = r.clone();
        crate::ratelimit::tag(&mut r, "anthropic", "claude-code");
        rates.insert("claude".to_string(), r);
    }
    for s in sessions {
        let c = sl.context.get(&s.id);
        s.context_pct = c.map(|c| c.0);
        s.context_time = c.map(|c| c.1);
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

/// The time of the oldest PermissionDenied line in the sink (both files), or None when there is none.
pub fn oldest_denial(path: &Path) -> Option<i64> {
    read(path).values().flatten().filter(|e| e.event == "PermissionDenied").map(|e| e.time).min()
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
            if event == STATUSLINE {
                continue;
            }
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
/// `waiting`; PermissionDenied turns alive or stalled into `blocked` (auto mode denied a tool call, `blocked_reason` is
/// `permission_denied`); SessionEnd turns any recent health into `gone`, except looping and limit_stopped, which stay until the session resumes. Stop fires after every turn: it never sets `gone`, it only ends `waiting`. Looping always wins, then limit_stopped, then blocked (blocked applies only to alive or stalled). The count of PermissionDenied lines is kept whatever the health. Also fills `marks`.
pub fn apply(sessions: &mut [Session], events: &HashMap<String, Vec<Event>>) {
    for s in sessions {
        let Some(list) = events.get(&s.id) else { continue };
        // Every PermissionDenied line counts, whatever health the session ends with: watch reads the count.
        s.denial_times = list.iter().filter(|e| e.event == "PermissionDenied").map(|e| e.time).collect();
        s.permission_denials = Some(s.denial_times.len() as u64);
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
            // A denied tool call (auto mode). Only a live or stalled session: looping and limit_stopped win over it.
            (Some("alive" | "stalled"), "PermissionDenied") => Some("blocked"),
            (Some(h), "SessionEnd") if h != "looping" && h != "limit_stopped" => Some("gone"),
            (h, _) => h,
        };
        s.blocked_reason = (s.health == Some("blocked")).then_some("permission_denied");
        // Only a waiting health comes from the newest event here, so that event's time is when the wait began.
        s.waiting_since = (s.health == Some("waiting")).then_some(last.time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statusline_line_keeps_only_named_fields() {
        let input = r#"{"session_id":"s-9","model":{"id":"claude-x-1","display_name":"secret"},
            "workspace":{"current_dir":"/secret"},"cost":{"total_cost_usd":9.5},"transcript_path":"/secret",
            "context_window":{"used_percentage":42.4,"total_input_tokens":1},
            "rate_limits":{"five_hour":{"used_percentage":30,"resets_at":2000},"seven_day":{"used_percentage":12.2}}}"#;
        let l = statusline_line(input, 7).unwrap();
        assert!(!l.contains("secret") && !l.contains("cost"), "{l}");
        assert_eq!(status_text(&l), "ctx 42% · 5h 30% · wk 12%");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(
            v["rate_limits"]["primary"],
            json!({"used_percent": 30.0, "window_minutes": 300, "resets_at": 2000})
        );
        assert_eq!(v["model"], json!("claude-x-1"));
        assert_eq!(statusline_line(r#"{"session_id":"a b"}"#, 1), None);
        assert_eq!(status_text("not json"), "loopview");
    }

    #[test]
    fn statusline_lines_are_not_hook_events_and_newest_wins() {
        let d = std::env::temp_dir().join(format!("lv-sl-unit-{}", std::process::id()));
        let path = d.join("events.jsonl");
        let snap = |t: i64, used: u32| {
            statusline_line(
                &format!(r#"{{"session_id":"a","context_window":{{"used_percentage":{used}}},"rate_limits":{{"five_hour":{{"used_percentage":{used}}}}}}}"#),
                t,
            )
            .unwrap()
        };
        append(&path, &line(r#"{"hook_event_name":"PermissionRequest","session_id":"a"}"#, 5).unwrap()).unwrap();
        append(&path, &snap(9, 50)).unwrap();
        append(&path, &snap(8, 20)).unwrap();
        assert_eq!(read(&path)["a"].len(), 1, "statusline line read as a hook event");
        let sl = read_statusline(&path);
        assert_eq!(sl.rate_limits.as_ref().map(|r| r.time), Some(9));
        assert_eq!(sl.context.get("a"), Some(&(50.0, 9)), "the newest time wins, not the last line");
        let _ = std::fs::remove_dir_all(&d);
    }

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
    fn waiting_since_is_the_hook_event_time() {
        let mut list =
            vec![Session { id: "w".into(), last_record: Some(100), health: Some("alive"), ..Default::default() }];
        let events = HashMap::from([("w".to_string(), vec![ev(150, "PermissionRequest")])]);
        apply(&mut list, &events);
        assert_eq!((list[0].health, list[0].waiting_since), (Some("waiting"), Some(150)));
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
        // A later statusline snapshot is not a hook line: it does not clear the card.
        std::fs::write(
            &f,
            "{\"time\":1,\"event\":\"PostToolUse\",\"session\":\"s\",\"card\":\"t9\"}\n{\"time\":2,\"event\":\"statusline\",\"session\":\"s\"}\n",
        )
        .unwrap();
        let mut one = vec![Session { id: "s".into(), ..Default::default() }];
        apply(&mut one, &read(&f));
        assert_eq!(one[0].card_hint.as_deref(), Some("t9"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn looping_and_limit_stopped_win_over_blocked() {
        // The procs health is set first. A PermissionDenied line after a record must not replace looping or limit_stopped.
        let s = |id: &str, h| Session { id: id.into(), last_record: Some(100), health: h, ..Default::default() };
        let mut list = vec![s("loop", Some("looping")), s("limit", Some("limit_stopped")), s("live", Some("alive"))];
        let events = HashMap::from([
            ("loop".to_string(), vec![ev(101, "PermissionDenied")]),
            ("limit".to_string(), vec![ev(101, "PermissionDenied")]),
            ("live".to_string(), vec![ev(101, "PermissionDenied")]),
        ]);
        apply(&mut list, &events);
        let got: Vec<_> = list.iter().map(|s| (s.health, s.blocked_reason, s.permission_denials)).collect();
        assert_eq!(
            got,
            [
                (Some("looping"), None, Some(1)),
                (Some("limit_stopped"), None, Some(1)),
                (Some("blocked"), Some("permission_denied"), Some(1)),
            ]
        );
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
