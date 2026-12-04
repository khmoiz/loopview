//! `--watch --json`: one JSON line per session change (docs/schema/events.schema.json).
//! File events come from the `notify` crate. The only timer is the next time a health can change by age.
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use notify::{RecursiveMode, Watcher};
use serde_json::{json, Value};

use crate::claude::{Session, Source};
use crate::procs::{RECENT_SECS, STALLED_SECS};

pub const SCHEMA_VERSION: u64 = 1;

/// Every event name the schema allows. `looping` and `rate_limit_reached` have no producer yet.
pub const EVENTS: [&str; 5] = ["session_started", "health_changed", "session_gone", "looping", "rate_limit_reached"];

/// What a watch remembers per session id: source and health.
pub type State = BTreeMap<String, (Source, Option<&'static str>)>;

pub fn state(sessions: &[Session]) -> State {
    sessions.iter().map(|s| (s.id.clone(), (s.source, s.health))).collect()
}

fn source(s: Source) -> &'static str {
    match s {
        Source::Claude => "claude",
        Source::Codex => "codex",
    }
}

fn event(time: i64, name: &str, id: &str, src: Source, from: Option<&str>, to: Option<&str>) -> Value {
    json!({"schema_version": SCHEMA_VERSION, "time": time, "event": name, "session": id, "source": source(src), "from": from, "to": to})
}

/// The events that turn `old` into `new`. A new id is `session_started`. A health change to `gone`, or an id
/// whose file is gone, is `session_gone`. Any other health change is `health_changed`.
pub fn diff(old: &State, new: &State, time: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, (src, to)) in new {
        match old.get(id) {
            None => out.push(event(time, "session_started", id, *src, None, *to)),
            Some((_, from)) if from != to => {
                let name = if *to == Some("gone") { "session_gone" } else { "health_changed" };
                out.push(event(time, name, id, *src, *from, *to));
            }
            Some(_) => {}
        }
    }
    for (id, (src, from)) in old.iter().filter(|(id, _)| !new.contains_key(*id)) {
        out.push(event(time, "session_gone", id, *src, *from, None));
    }
    out
}

/// The next time after `now` when a health can change by age alone (alive to stalled, recent to finished).
pub fn next_due(sessions: &[Session], now: i64) -> Option<i64> {
    sessions
        .iter()
        .filter_map(|s| s.last_record)
        .flat_map(|t| [t + STALLED_SECS + 1, t + RECENT_SECS + 1])
        .filter(|t| *t > now)
        .min()
}

/// Watches the dirs and writes events to `out` until the reader closes it (a closed pipe ends the watch with Ok).
/// `read` gives all sessions with health set. Errors: a dir that cannot be watched.
pub fn run(
    dirs: &[PathBuf],
    mut read: impl FnMut() -> Vec<Session>,
    now: impl Fn() -> i64,
    out: &mut impl Write,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // Access events (a file read) change nothing; skip them, or our own reads wake us again.
        if e.is_ok_and(|e| !e.kind.is_access()) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| format!("cannot start the file watch: {e}"))?;
    for d in dirs {
        watcher.watch(d, RecursiveMode::Recursive).map_err(|e| format!("cannot watch {}: {e}", d.display()))?;
    }
    let mut sessions = read();
    let mut last = state(&sessions);
    loop {
        let wait = next_due(&sessions, now()).map(|t| Duration::from_secs((t - now()).max(0) as u64));
        let woke = match wait {
            Some(w) => rx.recv_timeout(w).map_err(|e| e == mpsc::RecvTimeoutError::Disconnected),
            None => rx.recv().map_err(|_| true),
        };
        if woke == Err(true) {
            return Ok(());
        }
        // One write is often several file events: wait for the burst to end, then read once.
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        // shortcut: reads every file again on each change; per-file parse state is #145 (v0.11.0).
        sessions = read();
        let next = state(&sessions);
        for e in diff(&last, &next, now()) {
            // A closed reader (`| head -1`) is a normal end, not an error.
            if writeln!(out, "{e}").and_then(|()| out.flush()).is_err() {
                return Ok(());
            }
        }
        last = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(items: &[(&str, Option<&'static str>)]) -> State {
        items.iter().map(|(id, h)| (id.to_string(), (Source::Claude, *h))).collect()
    }

    #[test]
    fn diff_names_each_change() {
        let old = st(&[("a", Some("alive")), ("b", Some("alive")), ("c", None), ("d", Some("alive"))]);
        let new = st(&[("a", Some("stalled")), ("b", Some("gone")), ("d", Some("alive")), ("e", None)]);
        let names: Vec<_> = diff(&old, &new, 5).iter().map(|e| (e["event"].clone(), e["session"].clone())).collect();
        let want = [("health_changed", "a"), ("session_gone", "b"), ("session_started", "e"), ("session_gone", "c")];
        assert_eq!(names, want.map(|(e, s)| (json!(e), json!(s))));
        assert!(diff(&new, &new, 5).is_empty());
    }

    #[test]
    fn next_due_is_the_nearest_age_boundary() {
        let s = |t| Session { last_record: Some(t), ..Default::default() };
        assert_eq!(next_due(&[s(100), s(50)], 100), Some(50 + STALLED_SECS + 1));
        assert_eq!(next_due(&[s(0)], STALLED_SECS + 1), Some(RECENT_SECS + 1));
        assert_eq!(next_due(&[s(0)], RECENT_SECS + 1), None);
    }
}
