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
use crate::ratelimit::RateLimits;

pub const SCHEMA_VERSION: u64 = 1;

/// Every event name the schema allows.
pub const EVENTS: [&str; 5] = ["session_started", "health_changed", "session_gone", "looping", "rate_limit_reached"];

/// What a watch remembers per session id: source and health.
pub type State = BTreeMap<String, (Source, Option<&'static str>)>;

pub fn state(sessions: &[Session]) -> State {
    sessions.iter().map(|s| (s.id.clone(), (s.source, s.health))).collect()
}

/// What a watch remembers per source: the limit its newest snapshot says was hit (`rate_limit_reached_type`).
pub type Reached = BTreeMap<String, String>;

pub fn reached(rates: &BTreeMap<String, RateLimits>, now: i64) -> Reached {
    rates.iter().filter_map(|(src, r)| Some((src.clone(), r.at(now).reached?))).collect()
}

/// One `rate_limit_reached` event per source whose snapshot newly has a reached limit (none before, or another
/// type). The session is the newest one of that source; `to` is the limit type. A source with no session gets none.
pub fn diff_reached(old: &Reached, new: &Reached, sessions: &[Session], time: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for (src, kind) in new.iter().filter(|(src, kind)| old.get(*src) != Some(*kind)) {
        let newest = sessions.iter().filter(|s| source(s.source) == src).max_by_key(|s| s.last_record);
        if let Some(s) = newest {
            out.push(event(time, "rate_limit_reached", &s.id, s.source, None, Some(kind)));
        }
    }
    out
}

/// The reached limits to remember after an event round. A limit of a source with no session was not reported, so
/// it is not remembered: the first session of that source then gets the event.
pub fn remember(old: &Reached, new: Reached, sessions: &[Session]) -> Reached {
    new.into_iter()
        .filter(|(src, k)| old.get(src) == Some(k) || sessions.iter().any(|s| source(s.source) == src))
        .collect()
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
/// whose file is gone, is `session_gone`. A health change to `looping` is `looping`. Any other is `health_changed`.
pub fn diff(old: &State, new: &State, time: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, (src, to)) in new {
        match old.get(id) {
            None => out.push(event(time, "session_started", id, *src, None, *to)),
            Some((_, from)) if from != to => {
                let name = match *to {
                    Some("gone") => "session_gone",
                    Some("looping") => "looping",
                    _ => "health_changed",
                };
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
/// `read` gives all sessions with health set, and the newest rate-limit snapshot per source.
/// `extra` is one more dir watched without its subdirs (the hook sink folder).
/// Errors: a dir that cannot be watched.
pub fn run(
    dirs: &[PathBuf],
    extra: Option<&std::path::Path>,
    mut read: impl FnMut() -> (Vec<Session>, BTreeMap<String, RateLimits>),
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
    if let Some(d) = extra {
        watcher.watch(d, RecursiveMode::NonRecursive).map_err(|e| format!("cannot watch {}: {e}", d.display()))?;
    }
    let (mut sessions, rates) = read();
    let mut last = state(&sessions);
    let mut last_reached = reached(&rates, now());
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
        let rates;
        (sessions, rates) = read();
        let next = state(&sessions);
        let t = now();
        let next_reached = reached(&rates, t);
        let mut events = diff(&last, &next, t);
        events.extend(diff_reached(&last_reached, &next_reached, &sessions, t));
        // A limit hit while its source has no session is not marked seen, so the first session that appears gets it.
        last_reached = remember(&last_reached, next_reached, &sessions);
        for e in events {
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
    fn health_to_looping_is_a_looping_event() {
        let old = st(&[("a", Some("alive")), ("b", Some("looping"))]);
        let new = st(&[("a", Some("looping")), ("b", Some("alive"))]);
        let names: Vec<_> = diff(&old, &new, 5).iter().map(|e| (e["event"].clone(), e["to"].clone())).collect();
        assert_eq!(names, [(json!("looping"), json!("looping")), (json!("health_changed"), json!("alive"))]);
    }

    /// `set_health` from procs sets `looping`; the watch turns that move into one `looping` event.
    #[test]
    fn looping_health_from_procs_reaches_the_watch() {
        let now = 10_000;
        let mut s = vec![Session { id: "a".into(), last_record: Some(now - 10), ..Default::default() }];
        crate::procs::set_health(&mut s, Some(&[]), &Default::default(), now);
        let before = state(&s);
        s[0].looping = true;
        crate::procs::set_health(&mut s, Some(&[]), &Default::default(), now);
        let ev = diff(&before, &state(&s), now);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["event"], json!("looping"));
    }

    #[test]
    fn rate_limit_reached_fires_once_per_new_limit() {
        let snap = |reached: Option<&str>| RateLimits {
            time: 1,
            primary: None,
            secondary: None,
            reached: reached.map(str::to_string),
            plan: None,
        };
        let rates = |r: Option<&str>| BTreeMap::from([("codex".to_string(), snap(r))]);
        let s =
            |id: &str, t| Session { id: id.into(), source: Source::Codex, last_record: Some(t), ..Default::default() };
        let sessions =
            [s("old", 1), s("new", 9), Session { id: "c".into(), last_record: Some(99), ..Default::default() }];
        let none = reached(&rates(None), 1);
        let hit = reached(&rates(Some("primary")), 1);
        let ev = diff_reached(&none, &hit, &sessions, 5);
        assert_eq!(ev.len(), 1);
        assert_eq!(
            (&ev[0]["event"], &ev[0]["session"], &ev[0]["source"]),
            (&json!("rate_limit_reached"), &json!("new"), &json!("codex"))
        );
        assert_eq!((&ev[0]["from"], &ev[0]["to"]), (&json!(null), &json!("primary")));
        // Still reached on the next read: no second event. Cleared, then hit again: one more.
        assert!(diff_reached(&hit, &hit, &sessions, 6).is_empty());
        assert!(diff_reached(&hit, &none, &sessions, 7).is_empty());
        assert_eq!(diff_reached(&none, &hit, &sessions, 8).len(), 1);
        // No session of that source: nothing to name, no event.
        assert!(diff_reached(&none, &hit, &sessions[2..], 5).is_empty());
        // ...and the limit is not remembered, so the first codex session that appears still gets the event.
        let kept = remember(&none, hit.clone(), &sessions[2..]);
        assert!(kept.is_empty());
        assert_eq!(diff_reached(&kept, &hit, &sessions, 6).len(), 1);
        assert_eq!(remember(&none, hit.clone(), &sessions), hit);
    }

    #[test]
    fn next_due_is_the_nearest_age_boundary() {
        let s = |t| Session { last_record: Some(t), ..Default::default() };
        assert_eq!(next_due(&[s(100), s(50)], 100), Some(50 + STALLED_SECS + 1));
        assert_eq!(next_due(&[s(0)], STALLED_SECS + 1), Some(RECENT_SECS + 1));
        assert_eq!(next_due(&[s(0)], RECENT_SECS + 1), None);
    }
}
