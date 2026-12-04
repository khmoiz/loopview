//! Plain text summary for pipes, --plain and scripts. No colour, no symbols.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::app::App;
use crate::check::visible;
use crate::claude::Session;
use crate::data::{self, Metrics, Queue, QueueCard, STATES};

/// The wire columns of the Flow page, in order. A card on another wire stage is listed under its own name.
const LANES: [&str; 6] = ["queued", "plan", "worker", "reviewer", "done", "advisor"];

/// `loopview --json`: the Flow data as one object, read from the same App the Flow page draws. None when the
/// flow file is not loaded.
pub fn json(app: &App) -> Option<Value> {
    let m = &app.metrics;
    let flow = app.flow.as_ref()?;
    let counts: BTreeMap<&str, usize> =
        STATES.iter().map(|s| (*s, flow.cards.iter().filter(|c| c.state == *s).count())).collect();
    let mut lanes: BTreeMap<&str, Vec<&str>> = LANES.iter().map(|l| (*l, Vec::new())).collect();
    for c in &flow.cards {
        lanes.entry(c.wire_stage.as_str()).or_default().push(c.code.as_str());
    }
    let cards: Vec<Value> = flow
        .cards
        .iter()
        .map(|c| {
            json!({
                "code": c.code, "id": c.card, "title": c.title, "state": c.state, "wire_stage": c.wire_stage,
                "profile": c.profile, "minutes_in_stage": c.minutes_in_stage, "reason": c.reason,
                "cause": c.cause, "next_action": c.next_action,
            })
        })
        .collect();
    let (colour, cause) = data::worst_health(flow.health.as_ref(), m);
    let health = json!({"colour": colour, "cause": cause});
    let refused: Vec<Value> =
        flow.engine.refused.iter().map(|(code, reason)| json!({"code": code, "reason": reason})).collect();
    Some(json!({
        "board": app.board,
        "data_age_s": data::parse_iso(&flow.generated).map(|t| app.now - t),
        "counts": counts,
        "lanes": lanes,
        "cards": cards,
        "alarms": {
            "engine_errors": flow.engine.errors,
            "refused_releases": refused,
            "watch_alerts": flow.watch.alerts,
            "health": health,
        },
    }))
}

pub fn summary(m: &Metrics, now: i64) -> String {
    let mut out = format!("Overall health: {}.\n", m.overall.word());
    for metric in m.ranked_metrics() {
        let value = metric.value.map_or("no data".to_string(), |v| v.to_string());
        out += &format!(
            "{}: {} ({}; threshold {})\n",
            visible(&metric.name),
            value,
            metric.state.word(),
            m.threshold_text(&metric.name)
        );
    }
    match m.age_hours(now) {
        Some(h) if h > 24 => out += &format!("Data age: {h} h (older than 24 h; rewrite the metrics file)\n"),
        Some(h) => out += &format!("Data age: {h} h\n"),
        None => out += "Data age: no data\n",
    }
    out
}

fn age(min: Option<f64>) -> String {
    match min {
        None => "-".to_string(),
        Some(m) if m < 90.0 => format!("{m:.0}m"),
        Some(m) if m < 2880.0 => format!("{:.0}h", m / 60.0),
        Some(m) => format!("{:.0}d", m / 1440.0),
    }
}

fn card_row(c: &QueueCard) -> String {
    let name = visible(c.code.as_deref().unwrap_or(&c.id));
    let (queue, state, title) = (visible(&c.queue), visible(&c.state), visible(&c.title));
    format!("  {name:<24} {queue:<16} {state:<7} {:>4}  {title}", age(c.age_min))
}

// The Queue page as lines, owner queue first. Lines that start in column 0 are headings.
// The Open cards line shows the sums: owner + in flight + ready + other = the open cards listed below it.
pub fn queue_lines(q: &Queue) -> Vec<String> {
    let mut out = vec![format!("Owner queue (waits on you): {}", q.in_group("owner"))];
    let mut rest: Vec<&QueueCard> = Vec::new();
    for c in &q.cards {
        if c.group == "owner" {
            out.push(card_row(c));
        } else {
            rest.push(c);
        }
    }
    if q.in_group("owner") == 0 {
        out.push("  none".to_string());
    }
    out.push("Role queues".to_string());
    out.push(format!("  {:<18} {:>5} {:>6} {:>9}", "Role", "Ready", "Oldest", "In flight"));
    for (role, depth, oldest, running) in &q.roles {
        out.push(format!("  {:<18} {depth:>5} {:>6} {running:>9}", visible(role), age(*oldest)));
    }
    let tiers: Vec<String> = q.tiers.iter().map(|(k, n)| format!("{k} {n}")).collect();
    out.push(format!("Dead-letter ladder: {}", tiers.join(", ")));
    out.push(format!(
        "Open cards: {} = owner {} + in flight {} + ready {} + other {}",
        q.cards.len(),
        q.in_group("owner"),
        q.in_group("running"),
        q.in_group("ready"),
        q.other()
    ));
    rest.sort_by_key(|c| match c.group.as_str() {
        "running" => 0,
        "ready" => 1,
        _ => 2,
    });
    out.extend(rest.into_iter().map(card_row));
    out
}

/// The Claude Code sessions, one line each, for --plain. Empty without transcripts. Counts and names only.
pub fn sessions(list: &[Session]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut out = format!("Claude Code sessions: {}\n", list.len());
    for s in list {
        let model = visible(s.model.as_deref().unwrap_or("?"));
        out += &format!(
            "{} {model} turns {} tools {} errors {} peak {}\n",
            visible(&s.id),
            s.turns,
            s.tool_calls,
            s.tool_errors,
            s.peak_prompt_tokens
        );
    }
    out
}

/// Sessions whose requests --plain lists; real data has tens of thousands of requests.
/// shortcut: newest 5 sessions only, the TUI shows any session; add `--session <id>` if older ones are needed.
pub const PLAIN_REQUEST_SESSIONS: usize = 5;

/// One line per request of the newest PLAIN_REQUEST_SESSIONS sessions, under a header. Names and numbers only.
pub fn requests(list: &[Session], offset: i64) -> String {
    if list.is_empty() {
        return String::new();
    }
    let n = PLAIN_REQUEST_SESSIONS.min(list.len());
    let mut out = format!("Requests of the newest {n} sessions: session time model prompt output error tools\n");
    for s in &list[..n] {
        let id: String = visible(&s.id).chars().take(8).collect();
        for r in &s.requests {
            let model = r.model.as_deref().map_or("?", |m| m.strip_prefix("claude-").unwrap_or(m));
            let tools: Vec<String> = r.tools.iter().map(|t| visible(t)).collect();
            out += &format!(
                "{id} {} {} {} {} {} {}\n",
                crate::claude::hms(r.time, offset),
                visible(model),
                r.prompt,
                r.output,
                if r.error { "err" } else { "-" },
                if tools.is_empty() { "-".to_string() } else { tools.join(",") }
            );
        }
    }
    out
}

// The same lines for --plain, or why there are none.
pub fn queue(q: Result<&Queue, &String>) -> String {
    match q {
        Ok(q) => queue_lines(q).join("\n") + "\n",
        Err(e) => format!("{e}. Write the queue file (see demo/queue.json).\n"),
    }
}
