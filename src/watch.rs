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
use crate::plain::SCHEMA_VERSION;
use crate::procs::{RECENT_SECS, STALLED_SECS};
use crate::ratelimit::{window_kind, RateLimits, Window};
use crate::{actions, hooks};

/// Every event name the schema allows.
pub const EVENTS: [&str; 10] = [
    "session_started",
    "health_changed",
    "session_gone",
    "looping",
    "limit_stopped",
    "rate_limit_reached",
    "usage_threshold",
    "disk_low",
    "waiting_on_human",
    "permission_denied",
];

/// Minutes a session may wait for a human before `waiting_on_human`, when `LOOPVIEW_WAITING_MINUTES` is unset.
pub const WAITING_MINUTES: i64 = 10;

/// The waiting deadline in seconds from `LOOPVIEW_WAITING_MINUTES`. A value that is not a whole number above 0 is
/// refused with one line on stderr, and the default is used.
pub fn waiting_deadline(raw: Option<&str>) -> i64 {
    let Some(raw) = raw else { return WAITING_MINUTES * 60 };
    match raw.trim().parse::<i64>() {
        Ok(m) if m > 0 => m * 60,
        _ => {
            eprintln!(
                "loopview: LOOPVIEW_WAITING_MINUTES must be a whole number of minutes above 0; using {WAITING_MINUTES}"
            );
            WAITING_MINUTES * 60
        }
    }
}

/// The sessions whose current spell of `waiting` is past the deadline, as session id to `waiting_since`. An entry
/// for a spell means its event already fired, so a later read of the same spell gives none.
pub type Waiting = BTreeMap<String, i64>;

/// One `waiting_on_human` event per waiting spell that is longer than `deadline_s` (a spell is `waiting_since` to
/// the next read in another health). A spell that ends before the deadline gives none. Sessions past the deadline
/// are remembered, so the event fires once per spell.
pub fn diff_waiting(old: &Waiting, sessions: &[Session], time: i64, deadline_s: i64) -> (Vec<Value>, Waiting) {
    let (mut out, mut new) = (Vec::new(), Waiting::new());
    for s in sessions {
        let (Some(since), Some("waiting")) = (s.waiting_since, s.health) else { continue };
        if time - since <= deadline_s {
            continue;
        }
        if old.get(&s.id) != Some(&since) {
            out.push(waiting_event(time, s, since, deadline_s));
        }
        new.insert(s.id.clone(), since);
    }
    (out, new)
}

/// A waiting spell whose hook time is later than `now` (clock skew) starts at the first read that sees it, and keeps
/// that start until the session leaves `waiting`. `seen` maps a session id to (hook time, clamped start) of its spell.
pub fn clamp_future(sessions: &mut [Session], seen: &mut BTreeMap<String, (i64, i64)>, now: i64) {
    // A spell ends when its session leaves `waiting` or gets a new hook time.
    seen.retain(|id, (hook, _)| {
        sessions.iter().any(|s| &s.id == id && s.health == Some("waiting") && s.waiting_since == Some(*hook))
    });
    for s in sessions.iter_mut().filter(|s| s.health == Some("waiting")) {
        let Some(hook) = s.waiting_since else { continue };
        if let Some((_, start)) = seen.get(&s.id) {
            s.waiting_since = Some(*start);
        } else if hook > now {
            seen.insert(s.id.clone(), (hook, now));
            s.waiting_since = Some(now);
        }
    }
}

fn waiting_event(time: i64, s: &Session, since: i64, deadline_s: i64) -> Value {
    let mut e = event(time, "waiting_on_human", &s.id, s.source, None, Some("waiting"));
    let (provider, tool) = match s.source {
        Source::Claude => (json!("anthropic"), json!("claude-code")),
        Source::Codex => (json!("openai"), json!("codex")),
        Source::Hermes => (Value::Null, Value::Null),
    };
    e["provider"] = provider;
    e["tool"] = tool;
    e["waiting_since"] = json!(since);
    e["deadline_s"] = json!(deadline_s);
    e
}

/// Free space must rise this far above the threshold before `disk_low` is armed again (no flapping at the line).
pub const DISK_MARGIN_BYTES: u64 = 1 << 30;

/// Free space is read at most once per this many seconds, and only on a watch read (no timer).
pub const DISK_READ_EVERY_S: i64 = 60;

/// The free-space reader, the threshold in bytes, and the watched source the event names.
pub struct Disk<F> {
    pub threshold: u64,
    pub source: Source,
    pub free: F,
}

/// The `disk_low` event for a free-space reading, at most once per downward crossing. `low` is the armed state: it is
/// set when free space falls below `threshold`, and cleared only when free space is at least `threshold` plus
/// `DISK_MARGIN_BYTES`. No reading (`None`) changes nothing. `session` is null (the disk has no session); `source` is
/// the watched source, as other events name it.
pub fn disk_step(low: &mut bool, free: Option<u64>, threshold: u64, src: Source, time: i64) -> Option<Value> {
    let free = free?;
    if *low {
        if free >= threshold.saturating_add(DISK_MARGIN_BYTES) {
            *low = false;
        }
        return None;
    }
    if free >= threshold {
        return None;
    }
    *low = true;
    let mut e = event(time, "disk_low", "", src, None, None);
    e["session"] = Value::Null;
    e["free_bytes"] = json!(free);
    e["threshold_bytes"] = json!(threshold);
    Some(e)
}

/// `disk_step` at most once per `DISK_READ_EVERY_S`: `last` is the time of the last reading. A read inside that window
/// gives no reading and no event. Called from a watch read, so there is no timer.
pub fn disk_poll(
    low: &mut bool,
    last: &mut Option<i64>,
    disk: &mut Disk<impl FnMut() -> Option<u64>>,
    time: i64,
) -> Option<Value> {
    if last.is_some_and(|l| time - l < DISK_READ_EVERY_S) {
        return None;
    }
    *last = Some(time);
    disk_step(low, (disk.free)(), disk.threshold, disk.source, time)
}

/// Default usage percents that fire `usage_threshold`, ascending. `[rules] usage_thresholds` replaces them.
pub const THRESHOLDS: [u32; 2] = [80, 95];

/// What a watch remembers per window (`source/slot`): its reset time and the thresholds already reported in it.
pub type Usage = BTreeMap<String, (Option<i64>, Vec<u32>)>;

use crate::ratelimit::RESET_JITTER_S;

/// What a watch remembers per session id: source, health, the limit reason (set only while `limit_stopped`) and the
/// hold-until time of a Codex usage-limit stop (`resets_at`).
pub type State = BTreeMap<String, (Source, Option<&'static str>, Option<&'static str>, Option<i64>)>;

pub fn state(sessions: &[Session]) -> State {
    sessions.iter().map(|s| (s.id.clone(), (s.source, s.health, s.limit_reason, s.limit_until))).collect()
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
        if let Some(s) = newest(sessions, src) {
            out.push(event(time, "rate_limit_reached", &s.id, s.source, None, Some(kind)));
        }
    }
    out
}

/// The `usage_threshold` events for the windows that newly reached a threshold, and the state to remember.
/// A threshold fires once per window. It is armed again only when the window's reset time moves by more than
/// `RESET_JITTER_S`. A drop below the threshold in the same window does not re-arm it. A stale window fires nothing
/// and keeps its state. Each poll compares the reset time with the previous poll's, so drift cannot add up.
/// A window of a source with no session is skipped, so the first session of that source gets
/// its event. Lower thresholds come first. Uses the default `THRESHOLDS`.
pub fn usage_crossings(
    old: &Usage,
    rates: &BTreeMap<String, RateLimits>,
    sessions: &[Session],
    now: i64,
) -> (Vec<Value>, Usage) {
    usage_crossings_with(old, rates, sessions, now, &THRESHOLDS)
}

/// `usage_crossings` for the given percents (from `[rules]`), ascending.
pub fn usage_crossings_with(
    old: &Usage,
    rates: &BTreeMap<String, RateLimits>,
    sessions: &[Session],
    now: i64,
    thresholds: &[u32],
) -> (Vec<Value>, Usage) {
    let (mut events, mut new) = (Vec::new(), old.clone());
    for (src, r) in rates {
        let Some(s) = newest(sessions, src) else { continue };
        let r = r.at(now);
        for (slot, w) in [("primary", r.primary), ("secondary", r.secondary)] {
            let Some(w) = w.filter(|w| !w.stale) else { continue };
            let key = format!("{src}/{slot}");
            let (mut reset, mut fired) = old.get(&key).cloned().unwrap_or((None, Vec::new()));
            let same = match (reset, w.resets_at) {
                (Some(a), Some(b)) => (a - b).abs() <= RESET_JITTER_S,
                (a, b) => a == b,
            };
            if !same {
                fired = Vec::new();
            }
            reset = w.resets_at;
            for t in thresholds.iter().copied() {
                if !fired.contains(&t) && w.used_percent >= f64::from(t) {
                    fired.push(t);
                    events.push(usage_event(now, s, &w, t));
                }
            }
            new.insert(key, (reset, fired));
        }
    }
    (events, new)
}

fn usage_event(time: i64, s: &Session, w: &Window, t: u32) -> Value {
    let mut e = event(time, "usage_threshold", &s.id, s.source, None, None);
    e["provider"] = json!(w.provider);
    e["tool"] = json!(w.tool);
    e["window_kind"] = json!(window_kind(w.window_minutes));
    e["threshold"] = json!(t);
    e["percent"] = json!(w.used_percent);
    e["resets_at"] = json!(w.resets_at);
    e
}

/// The newest session of source `src` (`claude`, `codex` or `hermes`).
fn newest<'a>(sessions: &'a [Session], src: &str) -> Option<&'a Session> {
    sessions.iter().filter(|s| source(s.source) == src).max_by_key(|s| s.last_record)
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
        Source::Hermes => "hermes",
    }
}

fn event(time: i64, name: &str, id: &str, src: Source, from: Option<&str>, to: Option<&str>) -> Value {
    json!({"schema_version": SCHEMA_VERSION, "time": time, "event": name, "session": id, "source": source(src), "from": from, "to": to,
        "provider": null, "tool": null, "window_kind": null, "threshold": null, "percent": null, "resets_at": null, "reason": null,
        "waiting_since": null, "deadline_s": null,
        "free_bytes": null, "threshold_bytes": null})
}

/// A `limit_stopped` event: the provider and tool of the source (Claude is anthropic, Codex is openai), the reason,
/// and `resets_at`: the hold-until time of a Codex usage-limit stop, else null.
fn limit_event(
    time: i64,
    id: &str,
    src: Source,
    from: Option<&str>,
    reason: Option<&str>,
    until: Option<i64>,
) -> Value {
    let mut e = event(time, "limit_stopped", id, src, from, Some("limit_stopped"));
    let (provider, tool) = match src {
        Source::Codex => ("openai", "codex"),
        _ => ("anthropic", "claude-code"),
    };
    e["provider"] = json!(provider);
    e["tool"] = json!(tool);
    e["reason"] = json!(reason);
    e["resets_at"] = json!(until.filter(|_| src == Source::Codex && reason == Some("usage_limit")));
    e
}

/// One `permission_denied` event per PermissionDenied hook line the session gained since the last read (the count, not the
/// health, so a denial and the next record in one read still give one event). Reason is the kind, never the text.
fn denial_event(time: i64, id: &str, src: Source) -> Value {
    let mut e = event(time, "permission_denied", id, src, None, None);
    e["reason"] = json!("permission_denied");
    e
}

/// Seen PermissionDenied lines: session id -> hook line time -> how many lines with that time were seen. A line has
/// no id, so two lines in the same second are told apart only by their count: the second one is a new line when the
/// count for that second grows. Kept for the whole watch, also for a session that left the list.
pub type Denials = BTreeMap<String, BTreeMap<i64, u64>>;

fn times(s: &Session) -> BTreeMap<i64, u64> {
    let mut m = BTreeMap::new();
    for t in &s.denial_times {
        *m.entry(*t).or_insert(0) += 1;
    }
    m
}

pub fn denials(sessions: &[Session]) -> Denials {
    sessions.iter().filter(|s| s.permission_denials.is_some()).map(|s| (s.id.clone(), times(s))).collect()
}

/// The `permission_denied` events for the lines each session gained, and the next seen state. A line is new when its
/// time has more lines in the sink than were seen. Rotation drops old lines, which only lowers a count: the new line
/// still gives one event. A session missing from `sessions` keeps its seen state.
pub fn diff_denials(old: &Denials, sessions: &[Session], time: i64) -> (Vec<Value>, Denials) {
    let mut out = Vec::new();
    let mut next = old.clone();
    for s in sessions.iter().filter(|s| s.permission_denials.is_some()) {
        let now = times(s);
        let before = old.get(&s.id);
        for (t, n) in &now {
            let seen = before.and_then(|b| b.get(t)).copied().unwrap_or(0);
            for _ in 0..n.saturating_sub(seen) {
                out.push(denial_event(time, &s.id, s.source));
            }
        }
        next.insert(s.id.clone(), now);
    }
    (out, next)
}

/// Drops seen lines older than the oldest PermissionDenied line still in the sink: those lines are gone and cannot
/// come back, so their keys are no longer needed. With no such line left, all state goes. Keeps the state at most as
/// big as the sink.
pub fn prune_denials(d: &mut Denials, oldest: Option<i64>) {
    let floor = oldest.unwrap_or(i64::MAX);
    for m in d.values_mut() {
        m.retain(|t, _| *t >= floor);
    }
    d.retain(|_, m| !m.is_empty());
}

/// The events that turn `old` into `new`. A new id is `session_started`. A health change to `gone`, or an id
/// whose file is gone, is `session_gone`. A health change to `looping` is `looping`. A health change to
/// `limit_stopped` is `limit_stopped` (once per stop: the health must leave it first). Any other is `health_changed`.
/// A denial is not here: `diff_denials` gives it from the count.
pub fn diff(old: &State, new: &State, time: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, (src, to, reason, until)) in new {
        match old.get(id) {
            None if *to == Some("limit_stopped") => out.push(limit_event(time, id, *src, None, *reason, *until)),
            None => out.push(event(time, "session_started", id, *src, None, *to)),
            Some((_, from, _, _)) if from != to => {
                if *to == Some("limit_stopped") {
                    out.push(limit_event(time, id, *src, *from, *reason, *until));
                    continue;
                }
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
    for (id, (src, from, _, _)) in old.iter().filter(|(id, _)| !new.contains_key(*id)) {
        out.push(event(time, "session_gone", id, *src, *from, None));
    }
    out
}

/// The next time after `now` when a health can change by age alone (alive to stalled, recent to finished), or a
/// waiting spell passes its deadline (`waiting_since` + `deadline_s` + 1). This is the only timer.
pub fn next_due(sessions: &[Session], now: i64, deadline_s: i64) -> Option<i64> {
    sessions
        .iter()
        .flat_map(|s| {
            let age = s.last_record.into_iter().flat_map(|t| [t + STALLED_SECS + 1, t + RECENT_SECS + 1]);
            let waiting = (s.health == Some("waiting")).then_some(s.waiting_since).flatten();
            age.chain(waiting.map(|w| w + deadline_s + 1))
        })
        .filter(|t| *t > now)
        .min()
}

/// Takes every event already queued, with no timer: one read then covers them all. Events that arrive during the
/// read wake the next loop. (A short timed wait here took about 150 ms on macOS, where the OS stretches timers.)
fn drain(rx: &mpsc::Receiver<()>) {
    while rx.try_recv().is_ok() {}
}

/// Watches the dirs and writes events to `out` until the reader closes it (a closed pipe ends the watch with Ok).
/// `read` gives all sessions with health set, and the newest rate-limit snapshot per source.
/// `extra` is one more dir watched without its subdirs (the hook sink folder).
/// `db` is the Hermes state db. Its folder is watched without subdirs, and only events on `state.db` and
/// `state.db-wal` count there, so the reads of sqlite (`-shm`) and other files in that folder do not wake the loop.
/// `alerts` names the command to run for each event (see `actions::Alerts`). One alert runs at a time, after its
/// event line is written; the watch waits for it to end or time out, then reads the next change. No event is lost:
/// each read diffs the whole state, not just the changes since the last read.
/// `sources` is each transcript dir with its agent name (`Claude Code` or `Codex`). A missing one is an error: the
/// folder is not created, so the watch never starts half-blind.
/// `disk` is read on each watch read (no timer). The hook sink's lines wake the watch through `extra`, so the hook
/// triggers reach the disk check through the same read. The first reading only sets the armed state, no event.
/// Errors: a source dir that does not exist, a db that does not exist, or a dir that cannot be watched.
#[allow(clippy::too_many_arguments)]
pub fn run(
    sources: &[(&str, PathBuf)],
    extra: Option<&std::path::Path>,
    sink: Option<&std::path::Path>,
    db: Option<&std::path::Path>,
    alerts: &actions::Alerts,
    mut read: impl FnMut() -> (Vec<Session>, BTreeMap<String, RateLimits>),
    now: impl Fn() -> i64,
    mut disk: Disk<impl FnMut() -> Option<u64>>,
    deadline_s: i64,
    thresholds: &[u32],
    out: &mut impl Write,
) -> Result<(), String> {
    for (agent, d) in sources {
        if !d.exists() {
            return Err(format!("no folder {}: run {agent} once, or pass the folder as an argument", d.display()));
        }
    }
    if let Some(p) = db.filter(|p| !p.is_file()) {
        return Err(format!("no Hermes db at {}: pass --hermes DB", p.display()));
    }
    let db_dir =
        db.map(|p| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")).to_path_buf());
    let db_files: Vec<PathBuf> =
        db.map(|p| vec![p.to_path_buf(), PathBuf::from(format!("{}-wal", p.display()))]).unwrap_or_default();
    let (tx, rx) = mpsc::channel();
    let (dir_c, extra_c) = (db_dir.clone(), extra.map(PathBuf::from));
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // Access events (a file read) change nothing; skip them, or our own reads wake us again.
        let relevant = |p: &PathBuf| match &dir_c {
            Some(d) => {
                p.parent() != Some(d.as_path())
                    || db_files.contains(p)
                    || extra_c.as_ref().is_some_and(|x| p.starts_with(x))
            }
            None => true,
        };
        if e.is_ok_and(|e| !e.kind.is_access() && (e.paths.is_empty() || e.paths.iter().any(relevant))) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| format!("cannot start the file watch: {e}"))?;
    for (_, d) in sources {
        watcher.watch(d, RecursiveMode::Recursive).map_err(|e| format!("cannot watch {}: {e}", d.display()))?;
    }
    if let Some(d) = extra {
        watcher.watch(d, RecursiveMode::NonRecursive).map_err(|e| format!("cannot watch {}: {e}", d.display()))?;
    }
    if let Some(d) = &db_dir {
        watcher.watch(d, RecursiveMode::NonRecursive).map_err(|e| format!("cannot watch {}: {e}", d.display()))?;
    }
    let (mut sessions, rates) = read();
    let mut future_since = BTreeMap::new();
    clamp_future(&mut sessions, &mut future_since, now());
    let mut last = state(&sessions);
    // Stderr, not the NDJSON stream: the baseline is armed, so a change from now on gets a line.
    eprintln!("loopview: ready: {} sessions in the baseline", sessions.len());
    let mut last_reached = reached(&rates, now());
    let mut last_usage = usage_crossings_with(&Usage::new(), &rates, &sessions, now(), thresholds).1;
    let mut last_denials = denials(&sessions);
    // No baseline for waits: the start pass (see `start`) reports a wait already past the deadline.
    let mut last_waiting = Waiting::new();
    let mut start = true;
    // The first reading sets the armed state and starts the 60 s clock. It gives no event.
    let first = (disk.free)();
    let mut disk_low = first.is_some_and(|f| f < disk.threshold);
    let mut disk_last = Some(now());

    loop {
        // The first pass does not wait: it reads at once, so a wait already past the deadline fires at the start.
        let wait = if std::mem::take(&mut start) {
            Some(Duration::ZERO)
        } else {
            next_due(&sessions, now(), deadline_s).map(|t| Duration::from_secs((t - now()).max(0) as u64))
        };
        let woke = match wait {
            Some(w) => rx.recv_timeout(w).map_err(|e| e == mpsc::RecvTimeoutError::Disconnected),
            None => rx.recv().map_err(|_| true),
        };
        if woke == Err(true) {
            return Ok(());
        }
        // One write is often several file events: take all queued ones, then read once.
        drain(&rx);
        let rates;
        (sessions, rates) = read();
        clamp_future(&mut sessions, &mut future_since, now());
        let next = state(&sessions);
        let t = now();
        let next_reached = reached(&rates, t);
        let mut events = diff(&last, &next, t);
        events.extend(diff_reached(&last_reached, &next_reached, &sessions, t));
        let (denial_events, next_denials) = diff_denials(&last_denials, &sessions, t);
        events.extend(denial_events);
        last_denials = next_denials;
        if let Some(p) = sink {
            prune_denials(&mut last_denials, hooks::oldest_denial(p));
        }
        // A limit hit while its source has no session is not marked seen, so the first session that appears gets it.
        last_reached = remember(&last_reached, next_reached, &sessions);
        let (usage_events, next_usage) = usage_crossings_with(&last_usage, &rates, &sessions, t, thresholds);
        events.extend(usage_events);
        last_usage = next_usage;
        let (waiting_events, next_waiting) = diff_waiting(&last_waiting, &sessions, t, deadline_s);
        events.extend(waiting_events);
        last_waiting = next_waiting;
        events.extend(disk_poll(&mut disk_low, &mut disk_last, &mut disk, t));
        // Every line goes out first. Then the alerts run one at a time, within one shared budget.
        let mut fired = Vec::new();
        let mut closed = false;

        for e in events {
            // A closed reader (`| head -1`) is a normal end, not an error.
            if writeln!(out, "{e}").and_then(|()| out.flush()).is_err() {
                closed = true;
                break;
            }
            if let Some(name) = e["event"].as_str().filter(|n| alerts.commands.contains_key(*n)) {
                fired.push((name.to_string(), e.to_string()));
            }
        }
        let runs: Vec<(&str, &[String], &str)> = fired
            .iter()
            .filter_map(|(name, line)| {
                alerts.commands.get(name).map(|argv| (name.as_str(), argv.as_slice(), line.as_str()))
            })
            .collect();
        actions::run_alerts(&runs, &alerts.log, t, actions::ALERT_BUDGET);
        if closed {
            return Ok(());
        }
        last = next;
    }
}

/// `--watch --demo --json`: the events of the demo board, as if every demo session and limit were new. Pure: it reads
/// no file, runs no notify watch and no alert, so a demo run touches no user data. It prints once and returns (no
/// timer); the lines have the same shape as a real watch.
pub fn demo_stream(sessions: &[Session], rates: &BTreeMap<String, RateLimits>, time: i64, out: &mut impl Write) {
    let mut events = diff(&State::new(), &state(sessions), time);
    events.extend(diff_reached(&Reached::new(), &reached(rates, time), sessions, time));
    events.extend(usage_crossings(&Usage::new(), rates, sessions, time).0);
    events.extend(diff_denials(&Denials::new(), sessions, time).0);
    for e in events {
        if writeln!(out, "{e}").is_err() {
            return;
        }
    }
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_stream_names_each_demo_session_from_an_empty_baseline() {
        let (a, b) = (claude_one("a"), claude_one("b"));
        let mut out = Vec::new();
        demo_stream(&[a, b], &BTreeMap::new(), 9, &mut out);
        let lines: Vec<Value> =
            String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let ids: Vec<&str> =
            lines.iter().filter(|e| e["event"] == "session_started").filter_map(|e| e["session"].as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert!(lines.iter().all(|e| e["schema_version"] == 1 && e["time"] == 9));
    }

    fn claude_one(id: &str) -> Session {
        Session { id: id.into(), source: Source::Claude, ..Default::default() }
    }

    fn denied(id: &str, times: &[i64]) -> Session {
        Session {
            id: id.into(),
            permission_denials: Some(times.len() as u64),
            denial_times: times.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn two_denials_in_one_read_give_two_events() {
        let (ev, _) = diff_denials(&Denials::new(), &[denied("a", &[5, 6])], 9);
        assert_eq!(ev.len(), 2);
        assert!(ev.iter().all(|e| e["event"] == "permission_denied" && e["reason"] == "permission_denied"));
    }

    #[test]
    fn denial_and_next_record_in_one_read_give_one_event() {
        // The record after the denial ends the blocked health, but the line still counts once.
        let s = vec![Session { id: "a".into(), health: Some("alive"), last_record: Some(9), ..denied("a", &[5]) }];
        let (ev, seen) = diff_denials(&Denials::new(), &s, 5);
        assert_eq!(ev.len(), 1);
        assert!(diff(&State::new(), &state(&s), 5).iter().all(|e| e["event"] != "permission_denied"));
        // The next read with the same lines gives nothing.
        assert!(diff_denials(&seen, &s, 6).0.is_empty());
    }

    /// Rotation drops the old lines (times 100 and 101) and a new denial (102) lands in the same read: one event.
    #[test]
    fn rotation_with_new_denial_in_same_read_gives_one_event() {
        let (_, seen) = diff_denials(&Denials::new(), &[denied("a", &[100, 101])], 101);
        // Old count was 2, new count is 1: the old code gave no event here.
        let (ev, mut seen) = diff_denials(&seen, &[denied("a", &[102])], 103);
        assert_eq!(ev.len(), 1);
        prune_denials(&mut seen, Some(102));
        assert_eq!(seen, Denials::from([("a".to_string(), BTreeMap::from([(102, 1)]))]));
    }

    /// A session that leaves the list keeps its seen lines, so when it comes back its old lines give no event.
    #[test]
    fn session_leaving_and_returning_gives_no_repeat_events() {
        let (ev, seen) = diff_denials(&Denials::new(), &[denied("a", &[100])], 101);
        assert_eq!(ev.len(), 1);
        let (ev, seen) = diff_denials(&seen, &[], 102);
        assert!(ev.is_empty());
        let (ev, seen) = diff_denials(&seen, &[denied("a", &[100])], 103);
        assert!(ev.is_empty());
        // Once the sink has no line older than 100 (none left at all), the state goes.
        let mut seen = seen;
        prune_denials(&mut seen, None);
        assert!(seen.is_empty());
    }

    /// Two lines with the same second: each is one event, told apart by count (the 2nd line at that second).
    /// Limit: if rotation drops one of those lines and a new one arrives in the same read, that new line is missed.
    #[test]
    fn two_lines_in_the_same_second_are_two_events_then_none() {
        let (ev, seen) = diff_denials(&Denials::new(), &[denied("a", &[100, 100])], 101);
        assert_eq!(ev.len(), 2);
        assert!(diff_denials(&seen, &[denied("a", &[100, 100])], 102).0.is_empty());
        let (ev, _) = diff_denials(&seen, &[denied("a", &[100, 100, 100])], 103);
        assert_eq!(ev.len(), 1);
    }

    fn st(items: &[(&str, Option<&'static str>)]) -> State {
        items.iter().map(|(id, h)| (id.to_string(), (Source::Claude, *h, None, None))).collect()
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

    /// `limit_stopped` is one event per stop: entry gives one, a repeat poll none, and a resumed session that stops again gives one more.
    #[test]
    fn limit_stop_event_once_per_stop() {
        let st = |h: Option<&'static str>, r: Option<&'static str>| -> State {
            [("a".to_string(), (Source::Claude, h, r, None))].into()
        };
        let alive = st(Some("alive"), None);
        let stop = st(Some("limit_stopped"), Some("rate_limit"));
        let ev = diff(&alive, &stop, 5);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["event"], json!("limit_stopped"));
        assert_eq!(
            (ev[0]["provider"].clone(), ev[0]["tool"].clone(), ev[0]["reason"].clone()),
            (json!("anthropic"), json!("claude-code"), json!("rate_limit"))
        );
        assert!(diff(&stop, &stop, 6).is_empty());
        let resumed = diff(&stop, &alive, 7);
        assert_eq!(resumed[0]["event"], json!("health_changed"));
        assert_eq!(diff(&alive, &stop, 8).len(), 1);
    }

    /// `set_health` from procs sets `looping`; the watch turns that move into one `looping` event.
    #[test]
    fn looping_health_from_procs_reaches_the_watch() {
        let now = 10_000;
        let mut s = vec![Session { id: "a".into(), last_record: Some(now - 10), ..Default::default() }];
        crate::procs::set_health(&mut s, Some(&[]), &Default::default(), None, now);
        let before = state(&s);
        s[0].looping = true;
        crate::procs::set_health(&mut s, Some(&[]), &Default::default(), None, now);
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

    /// One Claude Code snapshot at `time`: the 5h window at `pct`, resetting at `resets`.
    fn snap(pct: f64, resets: i64, time: i64) -> BTreeMap<String, RateLimits> {
        let v = json!({"primary": {"used_percent": pct, "window_minutes": 300, "resets_at": resets}});
        let mut r = crate::ratelimit::from_payload(&v, time).unwrap();
        crate::ratelimit::tag(&mut r, "anthropic", "claude-code");
        BTreeMap::from([("claude".to_string(), r)])
    }

    fn claude(id: &str, t: i64) -> Session {
        Session { id: id.into(), source: Source::Claude, last_record: Some(t), ..Default::default() }
    }

    #[test]
    fn usage_threshold_fires_once_per_crossing() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (ev, s) = usage_crossings(&Usage::new(), &snap(70.0, 9_000, now), &sessions, now);
        assert!(ev.is_empty());
        let (ev, s) = usage_crossings(&s, &snap(85.0, 9_000, now + 1), &sessions, now + 1);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["event"], json!("usage_threshold"));
        assert_eq!(
            (&ev[0]["threshold"], &ev[0]["percent"], &ev[0]["window_kind"]),
            (&json!(80), &json!(85.0), &json!("5h"))
        );
        assert_eq!(
            (&ev[0]["provider"], &ev[0]["tool"], &ev[0]["session"]),
            (&json!("anthropic"), &json!("claude-code"), &json!("a"))
        );
        assert_eq!(ev[0]["resets_at"], json!(9_000));
        // Still above 80 on the third snapshot: no second event.
        let (ev, _) = usage_crossings(&s, &snap(90.0, 9_000, now + 2), &sessions, now + 2);
        assert!(ev.is_empty());
    }

    #[test]
    fn custom_usage_thresholds_reach_the_alert() {
        // `[rules] usage_thresholds = [70]`: 72 percent fires at 70. The default 80 would not fire.
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (_, s) = usage_crossings_with(&Usage::new(), &snap(60.0, 9_000, now), &sessions, now, &[70]);
        let (ev, _) = usage_crossings_with(&s, &snap(72.0, 9_000, now + 1), &sessions, now + 1, &[70]);
        assert_eq!(ev.len(), 1);
        assert_eq!((&ev[0]["threshold"], &ev[0]["percent"]), (&json!(70), &json!(72.0)));
        let (ev, _) = usage_crossings(&s, &snap(72.0, 9_000, now + 1), &sessions, now + 1);
        assert!(ev.is_empty(), "the default 80 must not fire at 72");
    }

    #[test]
    fn usage_jump_over_two_thresholds_fires_lower_first() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (_, s) = usage_crossings(&Usage::new(), &snap(70.0, 9_000, now), &sessions, now);
        let (ev, _) = usage_crossings(&s, &snap(97.0, 9_000, now), &sessions, now);
        let got: Vec<_> = ev.iter().map(|e| (e["threshold"].clone(), e["percent"].clone())).collect();
        assert_eq!(got, [(json!(80), json!(97.0)), (json!(95), json!(97.0))]);
    }

    #[test]
    fn usage_threshold_fires_again_after_a_reset() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (_, s) = usage_crossings(&Usage::new(), &snap(85.0, 9_000, now), &sessions, now);
        // Same reset time: already reported, nothing.
        let (ev, s) = usage_crossings(&s, &snap(85.0, 9_000, now + 1), &sessions, now + 1);
        assert!(ev.is_empty());
        // New reset time: the window was reset, so 80 is armed again.
        let (ev, _) = usage_crossings(&s, &snap(85.0, 12_000, now + 2), &sessions, now + 2);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["threshold"], json!(80));
    }

    #[test]
    fn usage_threshold_never_fires_for_a_stale_window() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (_, s) = usage_crossings(&Usage::new(), &snap(70.0, 9_000, now), &sessions, now);
        // Observed 2000 s before now: older than the 15 minute limit, so stale.
        let (ev, after) = usage_crossings(&s, &snap(97.0, 9_000, now - 2_000), &sessions, now);
        assert!(ev.is_empty());
        assert_eq!(after, s);
    }

    /// Claude at `claude_pct` and Codex at `codex_pct`, both on a 5h window resetting at `resets`.
    fn both(claude_pct: f64, codex_pct: f64, resets: i64, time: i64) -> BTreeMap<String, RateLimits> {
        let mut m = snap(claude_pct, resets, time);
        let v = json!({"primary": {"used_percent": codex_pct, "window_minutes": 300, "resets_at": resets}});
        let mut r = crate::ratelimit::from_payload(&v, time).unwrap();
        crate::ratelimit::tag(&mut r, "openai", "codex");
        m.insert("codex".to_string(), r);
        m
    }

    #[test]
    fn usage_threshold_one_window_with_jittered_reset_fires_once() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (ev, s) = usage_crossings(&Usage::new(), &snap(85.0, 9_000, now), &sessions, now);
        assert_eq!(ev.len(), 1);
        // Codex moves the reset by 1 s between records of the same window: no second event.
        let (ev, s) = usage_crossings(&s, &snap(86.0, 9_001, now + 1), &sessions, now + 1);
        assert!(ev.is_empty());
        let (ev, s) = usage_crossings(&s, &snap(86.0, 8_999, now + 2), &sessions, now + 2);
        assert!(ev.is_empty());
        // 61 s apart is a different window: armed again.
        let (ev, _) = usage_crossings(&s, &snap(86.0, 9_061, now + 3), &sessions, now + 3);
        assert_eq!(ev.len(), 1);
    }

    #[test]
    fn usage_threshold_drifting_reset_in_steps_under_a_minute_fires_once() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (_, s) = usage_crossings(&Usage::new(), &snap(70.0, 9_000, now), &sessions, now);
        // Each poll moves the reset 30 s: 60 s from the first poll, 90 s by the fourth.
        let (ev, s) = usage_crossings(&s, &snap(85.0, 9_030, now + 1), &sessions, now + 1);
        assert_eq!(ev.len(), 1);
        let (ev, s) = usage_crossings(&s, &snap(86.0, 9_060, now + 2), &sessions, now + 2);
        assert!(ev.is_empty());
        let (ev, _) = usage_crossings(&s, &snap(87.0, 9_090, now + 3), &sessions, now + 3);
        assert!(ev.is_empty());
    }

    #[test]
    fn usage_threshold_drop_and_rise_in_one_window_fires_no_second_event() {
        let (sessions, now) = ([claude("a", 1)], 5_000);
        let (ev, s) = usage_crossings(&Usage::new(), &snap(85.0, 9_000, now), &sessions, now);
        assert_eq!(ev.len(), 1);
        let (ev, s) = usage_crossings(&s, &snap(70.0, 9_000, now + 1), &sessions, now + 1);
        assert!(ev.is_empty());
        // The rule: a drop does not re-arm within the same window. Only a reset does.
        let (ev, _) = usage_crossings(&s, &snap(85.0, 9_000, now + 2), &sessions, now + 2);
        assert!(ev.is_empty());
    }

    #[test]
    fn usage_threshold_claude_and_codex_in_one_step_each_fire_with_their_tool() {
        let sessions = [
            claude("a", 1),
            Session { id: "b".into(), source: Source::Codex, last_record: Some(1), ..Default::default() },
        ];
        let (ev, _) = usage_crossings(&Usage::new(), &both(85.0, 85.0, 9_000, 5_000), &sessions, 5_000);
        let got: Vec<_> = ev.iter().map(|e| (e["session"].clone(), e["tool"].clone(), e["provider"].clone())).collect();
        assert_eq!(
            got,
            [(json!("a"), json!("claude-code"), json!("anthropic")), (json!("b"), json!("codex"), json!("openai"))]
        );
    }

    #[test]
    fn next_due_is_the_nearest_age_boundary() {
        let s = |t| Session { last_record: Some(t), ..Default::default() };
        assert_eq!(next_due(&[s(100), s(50)], 100, 600), Some(50 + STALLED_SECS + 1));
        assert_eq!(next_due(&[s(0)], STALLED_SECS + 1, 600), Some(RECENT_SECS + 1));
        assert_eq!(next_due(&[s(0)], RECENT_SECS + 1, 600), None);
    }

    /// A waiting session: `waiting_since` is the hook event time, `health` is `waiting`.
    fn waiting(id: &str, since: i64) -> Session {
        Session { id: id.into(), health: Some("waiting"), waiting_since: Some(since), ..Default::default() }
    }

    #[test]
    fn waiting_past_the_deadline_fires_once_per_spell() {
        let d = 600;
        let mut last = Waiting::new();
        let s = vec![waiting("a", 100)];
        // At the deadline exactly: not yet. One second past: one event.
        let (ev, next) = diff_waiting(&last, &s, 700, d);
        assert!(ev.is_empty());
        last = next;
        let (ev, next) = diff_waiting(&last, &s, 701, d);
        assert_eq!(ev.len(), 1);
        assert_eq!(
            (&ev[0]["event"], &ev[0]["session"], &ev[0]["to"], &ev[0]["waiting_since"], &ev[0]["deadline_s"]),
            (&json!("waiting_on_human"), &json!("a"), &json!("waiting"), &json!(100), &json!(600))
        );
        assert_eq!((&ev[0]["provider"], &ev[0]["tool"]), (&json!("anthropic"), &json!("claude-code")));
        last = next;
        // Still waiting on the next read: no second event.
        let (ev, next) = diff_waiting(&last, &s, 800, d);
        assert!(ev.is_empty());
        last = next;
        // A new spell (waiting again from event time 900) fires again, once its own deadline passes.
        assert!(diff_waiting(&last, &[waiting("a", 900)], 1500, d).0.is_empty());
        let (ev, _) = diff_waiting(&last, &[waiting("a", 900)], 1501, d);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0]["waiting_since"], json!(900));
    }

    #[test]
    fn waiting_that_moves_on_before_the_deadline_gives_no_event() {
        let d = 600;
        let (_, kept) = diff_waiting(&Waiting::new(), &[waiting("a", 100)], 400, d);
        let alive = vec![Session { id: "a".into(), health: Some("alive"), ..Default::default() }];
        let (ev, _) = diff_waiting(&kept, &alive, 800, d);
        assert!(ev.is_empty());
        // Past the deadline by the clock, but it is no longer waiting: still none.
        let (ev, _) = diff_waiting(&Waiting::new(), &alive, 5000, d);
        assert!(ev.is_empty());
    }

    #[test]
    fn next_due_includes_the_waiting_deadline() {
        let s = waiting("a", 100);
        assert_eq!(next_due(&[s], 100, 600), Some(701));
    }

    #[test]
    fn deadline_env_value_is_checked() {
        assert_eq!(waiting_deadline(None), 600);
        assert_eq!(waiting_deadline(Some("3")), 180);
        assert_eq!(waiting_deadline(Some("0")), 600);
        assert_eq!(waiting_deadline(Some("soon")), 600);
    }

    /// Fake free space in GiB, one value per read (the last value repeats). Threshold 10 GiB, margin 1 GiB.
    fn steps(free_gib: &[Option<u64>]) -> Vec<Option<i64>> {
        const G: u64 = 1 << 30;
        let mut low = false;
        let mut seen = Vec::new();
        for &f in free_gib {
            let e = disk_step(&mut low, f.map(|g| g * G), 10 * G, Source::Claude, 7);
            seen.push(e.map(|e| e["free_bytes"].as_i64().unwrap()));
        }
        seen
    }

    /// Above the threshold: nothing. Crossing below: one event. Staying below: no more. Back above the margin, then
    /// below again: one more event. Inside the margin after a crossing: no re-arm.
    #[test]
    fn disk_low_once_per_crossing_with_a_margin() {
        const G: i64 = 1 << 30;
        let got = steps(&[Some(12), Some(9), Some(8), Some(10), Some(10), Some(11), Some(9), Some(9)]);
        assert_eq!(got, [None, Some(9 * G), None, None, None, None, Some(9 * G), None]);
        // Inside the margin (10 GiB, below 11 GiB) after a crossing: still low, so the next dip gives no event.
        assert_eq!(steps(&[Some(9), Some(10), Some(9)]), [Some(9 * G), None, None]);
    }

    /// Free space is read at most once a minute, on a watch read. The clock is passed in, so a read inside the window
    /// does not call the reader and gives no event, even when the disk is low.
    #[test]
    fn disk_poll_reads_at_most_once_each_60_seconds() {
        use std::cell::Cell;
        let reads = Cell::new(0);
        let free = Cell::new(20u64 << 30);
        let mut disk = Disk {
            threshold: 10 << 30,
            source: Source::Codex,
            free: || {
                reads.set(reads.get() + 1);
                Some(free.get())
            },
        };
        let (mut low, mut last) = (false, Some(100));
        // 30 s after the last reading: no read, no event, even though the disk fell below.
        free.set(5 << 30);
        assert!(disk_poll(&mut low, &mut last, &mut disk, 130).is_none());
        assert_eq!(reads.get(), 0);
        // 60 s after: read, one event naming the watched source.
        let e = disk_poll(&mut low, &mut last, &mut disk, 160).expect("one event");
        assert_eq!((reads.get(), e["event"].clone(), e["source"].clone()), (1, json!("disk_low"), json!("codex")));
        assert!(e["session"].is_null());
        // The next minute: read again, no second event (still low).
        assert!(disk_poll(&mut low, &mut last, &mut disk, 220).is_none());
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn disk_low_with_no_reading_changes_nothing() {
        let mut low = false;
        assert!(disk_step(&mut low, None, 10, Source::Claude, 7).is_none());
        assert!(!low);
        low = true;
        assert!(disk_step(&mut low, None, 10, Source::Claude, 7).is_none());
        assert!(low);
    }

    /// Runs `run` on a thread with a clock that reads `start`, then `wake` after the timer. Returns the written
    /// output. The read count: 1 the first read, 2 the start pass, 3 the first read after the timer wake (the clock
    /// moves to `wake`). The writer ends the watch after the first event line (its flush fails). A run that does
    /// not return in 10 s fails the test (no hang).
    fn waiting_watch(sessions: Vec<Session>, start: i64, wake: i64, deadline_s: i64) -> String {
        use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
        use std::sync::{mpsc, Arc, Mutex};
        struct Pipe(Arc<Mutex<Vec<u8>>>);
        impl Write for Pipe {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                if self.0.lock().unwrap().contains(&b'\n') {
                    Err(std::io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                }
            }
        }
        let dir = std::env::temp_dir().join(format!("loopview-waiting-{}-{start}-{wake}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let clock = Arc::new(AtomicI64::new(start));
        let c_set = clock.clone();
        let reads = AtomicUsize::new(0);
        let read = move || {
            if reads.fetch_add(1, Ordering::SeqCst) + 1 == 3 {
                c_set.store(wake, Ordering::SeqCst);
            }
            (sessions.clone(), BTreeMap::new())
        };
        let out = Arc::new(Mutex::new(Vec::new()));
        let (pipe, sink) = (Pipe(out.clone()), out.clone());
        let (tx, rx) = mpsc::channel();
        let watch_dir = dir.clone();
        std::thread::spawn(move || {
            let r = run(
                &[("Claude Code", watch_dir)],
                None,
                None,
                None,
                &actions::Alerts::default(),
                read,
                move || clock.load(Ordering::SeqCst),
                Disk { threshold: 0, source: Source::Claude, free: || None },
                deadline_s,
                &THRESHOLDS,
                &mut { pipe },
            );
            let _ = tx.send(r);
        });
        let r = rx.recv_timeout(Duration::from_secs(10)).expect("run() did not return within 10 s");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r, Ok(()));
        let text = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
        text
    }

    #[test]
    fn wait_past_the_deadline_at_start_fires_on_the_first_pass() {
        // Waiting since 100, deadline 600, clock 701 at start: already past it, so the event comes with no timer.
        let out = waiting_watch(vec![waiting("a", 100)], 701, 701, 600);
        let ev: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(
            (ev["event"].clone(), ev["session"].clone(), ev["time"].clone()),
            (json!("waiting_on_human"), json!("a"), json!(701))
        );
        assert_eq!(out.lines().count(), 1);
    }

    #[test]
    fn timer_wake_through_run_fires_the_wait_at_its_deadline() {
        // Waiting since 100, deadline 1: the timer is 102 (100 + 1 + 1). The start pass gives nothing; the wake fires.
        let out = waiting_watch(vec![waiting("a", 100)], 100, 102, 1);
        let ev: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(
            (ev["event"].clone(), ev["time"].clone(), ev["waiting_since"].clone()),
            (json!("waiting_on_human"), json!(102), json!(100))
        );
        assert_eq!(out.lines().count(), 1);
    }

    #[test]
    fn custom_usage_thresholds_through_run_fire_the_event() {
        // Reads 1 and 2 (before and at start) show 60 percent. Read 3, after a file write, shows 72.
        // `run` gets `[70]` from `[rules]`, so one usage_threshold line with threshold 70 is written.
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Arc, Mutex};
        struct Pipe(Arc<Mutex<Vec<u8>>>);
        impl Write for Pipe {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                if self.0.lock().unwrap().contains(&b'\n') {
                    Err(std::io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                }
            }
        }
        let dir = std::env::temp_dir().join(format!("loopview-usage-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let read = move || {
            let n = r.fetch_add(1, Ordering::SeqCst) + 1;
            let rates = if n >= 3 { snap(72.0, 9_000, 1_000) } else { snap(60.0, 9_000, 1_000) };
            // A usage reading needs a session of its source to name, so one fresh Claude session is read too.
            (vec![claude("a", 1_000)], rates)
        };
        let out = Arc::new(Mutex::new(Vec::new()));
        let (pipe, sink) = (Pipe(out.clone()), out.clone());
        let (tx, rx) = mpsc::channel();
        let watch_dir = dir.clone();
        std::thread::spawn(move || {
            let r = run(
                &[("Claude Code", watch_dir)],
                None,
                None,
                None,
                &actions::Alerts::default(),
                read,
                || 1_000,
                Disk { threshold: 0, source: Source::Claude, free: || None },
                600,
                &[70],
                &mut { pipe },
            );
            let _ = tx.send(r);
        });
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while reads.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        // FSEvents can report the folder made just before the watch: let that settle, then write.
        std::thread::sleep(Duration::from_millis(800));
        std::fs::write(dir.join("a.jsonl"), "1\n").unwrap();
        let r = rx.recv_timeout(Duration::from_secs(10)).expect("run() did not return within 10 s");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r, Ok(()));
        let text = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
        let ev: Value = serde_json::from_str(text.trim()).expect(&text);
        assert_eq!(
            (&ev["event"], &ev["threshold"], &ev["percent"]),
            (&json!("usage_threshold"), &json!(70), &json!(72.0))
        );
    }

    /// One read of a session waiting on a hook time `hook`, at clock `now`: the clamp, then the diff.
    fn clamp_read(seen: &mut BTreeMap<String, (i64, i64)>, last: &mut Waiting, hook: i64, now: i64) -> Vec<Value> {
        let mut s = vec![waiting("a", hook)];
        clamp_future(&mut s, seen, now);
        let (ev, next) = diff_waiting(last, &s, now, 600);
        *last = next;
        ev
    }

    #[test]
    fn future_hook_time_fires_from_the_first_read_not_the_hook_time() {
        // Hook 500, first read 100, deadline 600: the event is at 701. Not at 1101 (the hook time plus deadline).
        let (mut seen, mut last) = (BTreeMap::new(), Waiting::new());
        assert!(clamp_read(&mut seen, &mut last, 500, 100).is_empty());
        assert!(clamp_read(&mut seen, &mut last, 500, 700).is_empty());
        let ev = clamp_read(&mut seen, &mut last, 500, 701);
        assert_eq!((ev.len(), ev[0]["waiting_since"].clone()), (1, json!(100)));
        assert!(clamp_read(&mut seen, &mut last, 500, 1101).is_empty());
    }

    #[test]
    fn future_hook_time_past_the_deadline_gives_one_event() {
        // Hook 2000, first read 100, deadline 600: one event at 701. None at 2601 (the hook time plus deadline).
        let (mut seen, mut last) = (BTreeMap::new(), Waiting::new());
        assert!(clamp_read(&mut seen, &mut last, 2000, 100).is_empty());
        let ev = clamp_read(&mut seen, &mut last, 2000, 701);
        assert_eq!((ev.len(), ev[0]["waiting_since"].clone()), (1, json!(100)));
        assert!(clamp_read(&mut seen, &mut last, 2000, 2601).is_empty());
    }

    #[test]
    fn a_future_hook_time_counts_as_the_first_read() {
        let mut seen = BTreeMap::new();
        let mut s = vec![waiting("a", 500)];
        clamp_future(&mut s, &mut seen, 100);
        assert_eq!(s[0].waiting_since, Some(100));
        let mut s = vec![waiting("a", 500)];
        clamp_future(&mut s, &mut seen, 150);
        assert_eq!(s[0].waiting_since, Some(100), "kept at the first read");
        let mut s = vec![waiting("a", 120)];
        clamp_future(&mut s, &mut seen, 150);
        assert_eq!(s[0].waiting_since, Some(120), "a past hook time is not changed");
        assert!(seen.is_empty());
    }

    #[test]
    fn drain_takes_every_queued_event_at_once() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..5 {
            tx.send(()).unwrap();
        }
        let t0 = std::time::Instant::now();
        drain(&rx);
        assert!(rx.try_recv().is_err(), "all queued events taken");
        assert!(t0.elapsed() < Duration::from_millis(50), "no timer: returns at once");
        drop(tx);
        drain(&rx); // a closed channel also returns at once
    }

    #[test]
    fn two_writes_10ms_apart_refresh_and_then_stop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let d = std::env::temp_dir().join(format!("loopview-settle-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let dirs = vec![("Claude Code", d.clone())];
        // The watch never ends here (nothing closes `out`); the thread ends with the test process.
        std::thread::spawn(move || {
            let read = move || {
                r.fetch_add(1, Ordering::SeqCst);
                (Vec::new(), BTreeMap::new())
            };
            run(
                &dirs,
                None,
                None,
                None,
                &actions::Alerts::default(),
                read,
                || 0,
                Disk { threshold: 0, source: Source::Claude, free: || None },
                600,
                &THRESHOLDS,
                &mut std::io::sink(),
            )
        });
        let wait_for = |n: usize| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while reads.load(Ordering::SeqCst) < n && std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(1);
        // FSEvents can report the folder made just before the watch: let that settle, then count from here.
        std::thread::sleep(Duration::from_millis(800));
        let before = reads.load(Ordering::SeqCst);
        let f = d.join("a.jsonl");
        std::fs::write(&f, "1\n").unwrap();
        std::thread::sleep(Duration::from_millis(10));
        std::fs::write(&f, "1\n2\n").unwrap();
        wait_for(before + 1);
        // No timer, so the count of reads depends on how the OS reports writes: macOS and Linux gave 1 or 2,
        // Windows gave 4 (more than one notice per write, some late). What must hold: at least one read, and the
        // reads settle once the writes stop. A loop that reads on its own reads never settles.
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let c = reads.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            if reads.load(Ordering::SeqCst) == c {
                break;
            }
            assert!(std::time::Instant::now() < end, "reads went on for 5 s after the writes stopped");
        }
        assert!(reads.load(Ordering::SeqCst) > before, "two writes gave no refresh");
        let _ = std::fs::remove_file(&f);
    }
}
