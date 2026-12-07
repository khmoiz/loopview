//! Plain text summary for pipes, --plain and scripts. No colour, no symbols.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::app::App;
/// `--plain` text for one untrusted field. C0 and C1 controls become `\u{..}`. A bidi or format char becomes `\u{..}`
/// unless the title cleaner keeps it (a joiner in Indic, Persian or emoji text, a flag tag run). So real text prints as on main.
fn visible(s: &str) -> String {
    let kept = crate::claude::title_text(s).unwrap_or_default();
    s.chars()
        .map(|c| {
            if c.is_control() || (is_format(c) && !kept.contains(c)) {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Bidi controls, zero-width and invisible format chars, BOM and tag chars (Unicode Cf that can hide or reorder text).
pub fn is_format(c: char) -> bool {
    matches!(c as u32, 0x061C | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xE0000..=0xE007F)
}
use crate::claude::{Request, Session};
use crate::codex;
use crate::data::{self, Metrics, Queue, QueueCard, STATES};
use crate::ratelimit;

/// The wire columns of the Flow page, in order. A card on another wire stage is listed under its own name.
const LANES: [&str; 6] = ["queued", "plan", "worker", "reviewer", "done", "advisor"];

/// Schema version of `--json`. Bump it only when a field is removed or changes meaning (docs/schema/sessions.schema.json).
pub const SCHEMA_VERSION: u64 = 1;
/// Tools listed per session in `top_tools`.
const TOP_TOOLS: usize = 5;

/// `loopview --json`: one object. `schema_version` always. The Flow fields when the flow file is loaded. `sessions`
/// when a session source is on (`sessions` is Some). With `session`, each session whose id starts with it carries its
/// `requests`; Err when that prefix matches none. None when there is neither flow nor sessions data.
pub fn json(app: &App, sessions: Option<&[Session]>, session: Option<&str>) -> Result<Option<Value>, String> {
    if app.flow.is_none() && sessions.is_none() {
        return Ok(None);
    }
    if let (Some(p), None) = (session, sessions) {
        return Err(format!("--session {p} needs a session source: --claude-code or --codex"));
    }
    let mut doc = serde_json::Map::new();
    doc.insert("schema_version".into(), json!(SCHEMA_VERSION));
    // Per source: the newest Codex limit snapshot, or null when the source has none.
    // Windows whose reset has passed read 0 and `stale: true`, as the header shows them.
    let rate_now = app.metrics.generated_epoch.unwrap_or(app.now);
    doc.insert("rate_limits".into(), rates_json(&app.metrics.rate_limits, rate_now));
    // The view time the window ages are measured from: age = generated_at - observed_at.
    doc.insert("generated_at".into(), json!(rate_now));
    if let Some(Value::Object(flow)) = flow_json(app) {
        doc.extend(flow);
    }
    // Newest record age, stale flag and unconfirmed count of the metrics file (additive fields).
    let m = &app.metrics;
    doc.insert(
        "data".into(),
        json!({
            "newest_record_age_hours": m.newest_age_hours(app.now),
            "stale": m.is_stale(app.now),
            "stale_after_hours": m.stale_after_hours,
            "unconfirmed": {"count": m.unconfirmed().len(), "oldest": m.oldest_unconfirmed()},
        }),
    );
    if let Some(fp) = first_pass_json(&app.metrics, app.now) {
        doc.insert("first_pass".into(), fp);
    }
    if let Some(list) = sessions {
        if let Some(p) = session {
            if p.is_empty() || !list.iter().any(|s| s.id.starts_with(p)) {
                // an empty prefix would match every session and dump every request
                return Err(format!("No session id starts with {p}"));
            }
        }
        let ids = crate::cardlink::known_ids(app);
        let rows: Vec<Value> = list
            .iter()
            .map(|s| {
                let want = session.filter(|p| s.id.starts_with(p)).map(|_| s.requests.as_slice());
                session_json(s, crate::cardlink::card_of(s, &ids), want)
            })
            .collect();
        doc.insert("sessions".into(), Value::Array(rows));
    }
    Ok(Some(Value::Object(doc)))
}

/// The Flow fields of `--json`, read from the same App the Flow page draws. None when the flow file is not loaded.
fn flow_json(app: &App) -> Option<Value> {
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

/// The `rate_limits` object of `--json` and `--mcp` `list_sessions`: per source (`claude`, `codex`) the newest
/// snapshot as seen at `now`, or null when the source has none.
pub fn rates_json(rates: &BTreeMap<String, ratelimit::RateLimits>, now: i64) -> Value {
    let out: BTreeMap<&str, Value> = ["claude", codex::SOURCE]
        .into_iter()
        .map(|k| (k, rates.get(k).map_or(Value::Null, |r| ratelimit::json_value(&r.at(now)))))
        .collect();
    json!(out)
}

/// One session of `--json`. Null, not missing, for a value the transcript does not give. `requests` is null
/// unless `requests` is Some (`--session` matched this session).
pub fn session_json(s: &Session, card: Option<String>, requests: Option<&[Request]>) -> Value {
    let mut tools: Vec<(&String, &u64)> = s.tools.iter().collect();
    tools.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let top: Vec<Value> = tools.into_iter().take(TOP_TOOLS).map(|(n, c)| json!({"name": n, "calls": c})).collect();
    let source = match s.source {
        crate::claude::Source::Claude => "claude_code",
        crate::claude::Source::Codex => "codex",
        crate::claude::Source::Hermes => "hermes",
    };
    let requests = requests.map(|rs| {
        rs.iter()
            .map(|r| {
                json!({
                    "time": r.time.map(data::iso_utc),
                    "model": r.model.as_deref(),
                    "prompt": r.prompt,
                    "output": r.output,
                    "error": r.error,
                    "tools": r.tools.iter().map(|t| &**t).collect::<Vec<&str>>(),
                })
            })
            .collect::<Vec<Value>>()
    });
    let mut out = json!({
        "id": s.id,
        "source": source,
        "model": s.model,
        "provider": s.provider,
        "cwd": s.cwd,
        "started": s.first_record.map(data::iso_utc),
        "last_record": s.last_record.map(data::iso_utc),
        "turns": s.turns,
        "tool_calls": s.tool_calls,
        "errors": s.tool_errors,
        "peak_prompt_tokens": s.peak_prompt_tokens,
        "input_tokens": s.input_tokens,
        "cache_read_tokens": s.cache_read_tokens,
        "cache_write_tokens": s.cache_write_tokens,
        "output_tokens": s.output_tokens,
        "health": s.health,
        "limit_reason": s.limit_reason,
        "blocked_reason": s.blocked_reason,
        "end_reason": s.end_reason,
        "permission_denials": s.permission_denials,
        "top_tools": top,
        "parent_id": s.parent_id,
        "repo": s.repo,
        "branch": s.branch,
        "title": s.title,
        "card": card,
        "context_percent": s.context_pct,
        "context_time": s.context_time,
        "window_share": s.window_share,
        "last_snapshot": s.last_snapshot.as_ref().map(|snap| json!({
            "ref": crate::monk::cap_ref(&snap.ref_name),
            "branch": snap.branch,
            "age_secs": snap.age_secs,
            "event": snap.event,
        })),
        "requests": requests,
    });
    // Only when a monk snapshot names the session: the key is absent otherwise. Branch and event are cleaned text.
    if s.last_snapshot.is_none() {
        out.as_object_mut().map(|o| o.remove("last_snapshot"));
    }
    out
}

/// `--plain` summary when no metrics file is read. Says no data, never a colour.
pub fn no_data() -> String {
    "Overall health: no data, no metrics file.\n".to_string()
}

/// The first-pass floor: `thresholds.first_pass.good` of the metrics file, else the owner floor.
fn first_pass_floor(m: &Metrics) -> f64 {
    crate::firstpass::floor_of(m)
}

/// `key=count` pairs, most first. `none` when empty. `unknown` is an old record without the field.
fn counts_text(m: &std::collections::BTreeMap<String, usize>) -> String {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    if v.is_empty() {
        return "none".to_string();
    }
    v.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" ")
}

/// Verdict-file age in whole hours, and whether it is past the metrics file's `stale_after_hours`.
fn first_pass_age(v: &crate::firstpass::Verdicts, m: &Metrics, now: i64) -> Option<(i64, bool)> {
    let hours = (now - v.newest?).max(0) / 3600;
    Some((hours, hours > m.stale_after_hours))
}

/// The first-pass section of `--plain`. Empty when the verdict file is missing, so the output is as on main.
fn first_pass_lines(m: &Metrics, now: i64) -> String {
    let Some(v) = crate::firstpass::load(&crate::firstpass::verdict_file()) else { return String::new() };
    let floor = first_pass_floor(m);
    let mut out = format!("First pass (last {} / all time; floor {floor}):\n", crate::firstpass::LAST_N);
    for r in &v.rows {
        let rate = |x: Option<f64>| x.map_or("no data".to_string(), |x| format!("{x:.2}"));
        let top = r.top_role.as_deref().map_or("none".to_string(), |role| {
            format!("{} ({})", visible(role), r.changes_by_role.get(role).copied().unwrap_or(0))
        });
        out += &format!(
            "first_pass {}: {} last {} {}/{}; all {} {}/{}; {}; no verdict {}; top CHANGES role {top}\n",
            visible(&r.repo),
            r.state(floor),
            rate(r.last_rate()),
            r.last_passed,
            r.last_count,
            rate(r.all_rate()),
            r.passed,
            r.count,
            r.escaped_text(),
            r.no_verdict
        );
        out += &format!(
            "  first reject causes: {}; last {}: {}\n",
            counts_text(&r.causes),
            crate::firstpass::LAST_N,
            counts_text(&r.last_causes)
        );
        for (role, m) in &r.models {
            out += &format!("  reviewer model {}: {}\n", visible(role), counts_text(m));
        }
    }
    if v.rows.is_empty() {
        out += "first_pass: no records\n";
    }
    if let Some((h, stale)) = first_pass_age(&v, m, now) {
        if stale {
            out += &format!("First pass data age: {h} h (stale: newest record older than {} h)\n", m.stale_after_hours);
        } else {
            out += &format!("First pass data age: {h} h\n");
        }
    }
    if v.malformed > 0 {
        out += &format!("first_pass lines skipped: {}\n", v.malformed);
    }
    if v.fixes_pr_bad > 0 {
        out += &format!("first_pass fixes_pr values not a PR number: {}\n", v.fixes_pr_bad);
    }
    out
}

/// The `first_pass` object of `--json`. None when the verdict file is missing (the key is then absent, as on main).
fn first_pass_json(m: &Metrics, now: i64) -> Option<Value> {
    let v = crate::firstpass::load(&crate::firstpass::verdict_file())?;
    let floor = first_pass_floor(m);
    let (age, stale) = match first_pass_age(&v, m, now) {
        Some((h, s)) => (json!(h), json!(s)),
        None => (Value::Null, json!(false)),
    };
    let rows = crate::firstpass::rows_json(&v, floor);
    Some(json!({
        "floor": floor,
        "window": crate::firstpass::LAST_N,
        "newest_record_age_hours": age,
        "stale": stale,
        "stale_after_hours": m.stale_after_hours,
        "malformed": v.malformed,
        "fixes_pr_bad": v.fixes_pr_bad,
        "rows": rows,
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
    match m.newest_age_hours(now) {
        Some(h) if m.is_stale(now) => {
            out += &format!(
                "Data age: {h} h (stale: newest record older than {} h; rewrite the metrics file)\n",
                m.stale_after_hours
            )
        }
        Some(h) => out += &format!("Data age: {h} h\n"),
        None => out += "Data age: no data\n",
    }
    let unconfirmed = m.unconfirmed().len();
    if unconfirmed > 0 {
        let oldest = m.oldest_unconfirmed().unwrap_or("no date".into());
        out += &format!("unconfirmed: {unconfirmed} (oldest {oldest})\n");
    }
    out += &first_pass_lines(m, now);
    out
}

pub(crate) fn age(min: Option<f64>) -> String {
    // The same formatter as the Flow page, so one value reads the same on both (API-20: `4d 14h`).
    match min {
        None => "-".to_string(),
        Some(_) => crate::ui::age_text(min),
    }
}

fn card_row(c: &QueueCard) -> String {
    let name = visible(c.code.as_deref().unwrap_or(&c.id));
    let (queue, state, title) = (visible(&c.queue), visible(&c.state), visible(&c.title));
    format!("  {name:<24} {queue:<16} {state:<7} {:>6}  {title}", age(c.age_min))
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
    let tiers: Vec<String> = q.tiers.iter().map(|(k, n)| format!("{} {n}", visible(k))).collect();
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

/// The agent sessions header, the same for --plain with and without `--limit`.
fn sessions_head(list: &[Session]) -> String {
    let codex = list.iter().filter(|s| s.source == crate::claude::Source::Codex).count();
    // Same name as the Sessions page title; the source split follows when both are read.
    match codex {
        0 => format!("Agent sessions: {}\n", list.len()),
        n if n == list.len() => format!("Agent sessions: {n}\n"),
        n => format!("Agent sessions: {} (Claude Code {}, Codex {n})\n", list.len(), list.len() - n),
    }
}

/// The agent sessions, one line each, for --plain. Empty without transcripts. Counts and names only.
pub fn sessions(list: &[Session]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut out = sessions_head(list);
    let all: Vec<&Session> = list.iter().collect();
    let tree = crate::claude::tree(&all);
    for (s, _) in &tree.rows {
        let model = field(s.model.as_deref().unwrap_or("?"));
        // A subagent line names its parent; a parent line counts its children. Both go at the end, so older fields keep their place.
        let tree_field = match &s.parent_id {
            Some(p) => format!(" parent {}", field(p)),
            None => match tree.counts.get(s.id.as_str()).copied().unwrap_or(0) {
                0 => String::new(),
                n => format!(" children {n}"),
            },
        };
        out += &format!(
            "{} {model} turns {} tools {} errors {} peak {} health {}{tree_field}\n",
            visible(&s.id),
            s.turns,
            s.tool_calls,
            s.tool_errors.map_or("-".to_string(), |e| e.to_string()),
            s.peak_prompt_tokens.map_or("-".to_string(), |p| p.to_string()),
            s.health.unwrap_or("-")
        );
    }
    out
}

/// `--plain` without `--limit` and without a metrics file: one count line per model and the 10 newest sessions.
/// Ids cut to 12 characters. Use `--limit N` for the full list.
pub fn sessions_short(list: &[Session]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut counts = std::collections::BTreeMap::new();
    for s in list {
        *counts.entry(field(s.model.as_deref().unwrap_or("?"))).or_insert(0usize) += 1;
    }
    let mut out = sessions_head(list);
    out += &format!("models: {}\n", counts_text(&counts));
    let mut newest: Vec<&Session> = list.iter().collect();
    newest.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    for s in newest.iter().take(10) {
        let id: String = visible(&s.id).chars().take(12).collect();
        let model = field(s.model.as_deref().unwrap_or("?"));
        out += &format!(
            "{id} {model} turns {} tools {} errors {} peak {} health {}\n",
            s.turns,
            s.tool_calls,
            s.tool_errors.map_or("-".to_string(), |e| e.to_string()),
            s.peak_prompt_tokens.map_or("-".to_string(), |p| p.to_string()),
            s.health.unwrap_or("-")
        );
    }
    out
}

/// Sessions whose requests --plain lists without --session; real data has tens of thousands of requests.
pub const PLAIN_REQUEST_SESSIONS: usize = 5;

/// A name as one field of a --plain line: escaped, and whitespace becomes `_` so the field split holds.
fn field(s: &str) -> String {
    visible(s).replace(char::is_whitespace, "_")
}

/// One line per request, under a header. With `session`, the sessions whose id starts with it (all of them);
/// else the newest PLAIN_REQUEST_SESSIONS. Err when the prefix matches none. Names and numbers only.
pub fn requests(list: &[Session], offset: i64, zone: &str, session: Option<&str>) -> Result<String, String> {
    if session.is_none() && list.is_empty() {
        return Ok(String::new());
    }
    let picked: Vec<&Session> = match session {
        Some(p) => list.iter().filter(|s| s.id.starts_with(p)).collect(),
        None => list[..PLAIN_REQUEST_SESSIONS.min(list.len())].iter().collect(),
    };
    let head = match session {
        Some(p) if picked.is_empty() => return Err(format!("No session id starts with {}.\n", field(p))),
        Some(p) => format!("Requests of sessions starting with {}", field(p)),
        None => format!("Requests of the newest {} sessions", picked.len()),
    };
    // The time column is local; the zone is named once, here.
    let mut out = format!("{head}, times in {}: session time model prompt output error tools\n", field(zone));
    for s in picked {
        let id: String = visible(&s.id).chars().take(8).collect();
        for r in &s.requests {
            let model = r.model.as_deref().map_or("?", |m| m.strip_prefix("claude-").unwrap_or(m));
            let tools: Vec<String> = r.tools.iter().map(|t| field(t)).collect();
            out += &format!(
                "{id} {} {} {} {} {} {}\n",
                crate::claude::hms(r.time, offset),
                field(model),
                r.prompt,
                r.output,
                if r.error { "err" } else { "-" },
                if tools.is_empty() { "-".to_string() } else { tools.join(",") }
            );
        }
    }
    Ok(out)
}

// The same lines for --plain, or why there are none.
pub fn queue(q: Result<&Queue, &String>) -> String {
    match q {
        Ok(q) => queue_lines(q).join("\n") + "\n",
        Err(e) => format!("{e}. Write the queue file (or try loopview --demo).\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::Request;
    use std::sync::Arc;

    #[test]
    fn queue_error_names_the_demo_command_not_a_repo_path() {
        let e = "queue.json is missing".to_string();
        let out = queue(Err(&e));
        assert!(out.contains("loopview --demo") && !out.contains("demo/"), "{out}");
    }

    /// `--plain` sessions print no raw control byte when cwd and branch carry ESC, OSC 52, BEL and newline.
    #[test]
    fn plain_sessions_have_no_raw_control_byte_from_cwd_or_branch() {
        let tainted = Session {
            id: "s\x1b]52;c;SGk=\x07".into(),
            cwd: Some("/w/\x1b]52;c;SGk=\x07\n".into()),
            branch: Some("feat/\x1b[2J\x07\n".into()),
            ..Default::default()
        };
        let out = sessions(&[tainted]);
        assert!(!out.bytes().any(|b| b < 0x20 && b != b'\n'), "raw control byte in --plain: {out:?}");
    }

    fn session(id: &str, model: &str, tool: &str) -> Session {
        let req = Request { model: Some(Arc::from(model)), tools: vec![Arc::from(tool)], ..Default::default() };
        Session { id: id.into(), model: Some(model.into()), requests: vec![req], ..Default::default() }
    }

    #[test]
    fn session_prefix_lists_every_match_and_none_is_an_error() {
        let list = vec![session("aa11", "m", "Read"), session("bb22", "m", "Read"), session("aa99", "m", "Read")];
        let out = requests(&list, 0, "UTC", Some("aa")).unwrap();
        assert!(out.starts_with("Requests of sessions starting with aa, times in UTC:"), "{out}");
        assert_eq!(out.lines().count(), 3, "header plus one row per matching session\n{out}");
        assert!(!out.contains("bb22"));
        let err = requests(&list, 0, "UTC", Some("zz")).unwrap_err();
        assert_eq!(err, "No session id starts with zz.\n");
        assert!(requests(&[], 0, "UTC", Some("aa")).is_err());
    }

    #[test]
    fn without_session_only_the_newest_five_are_listed() {
        let list: Vec<Session> = (0..7).map(|i| session(&format!("s{i}"), "m", "Read")).collect();
        let out = requests(&list, 0, "UTC", None).unwrap();
        assert!(out.starts_with("Requests of the newest 5 sessions, times in UTC:"), "{out}");
        assert_eq!(out.lines().count(), 6);
        assert!(!out.contains("s5 "));
    }

    #[test]
    fn spaces_in_model_and_tool_names_become_underscores() {
        let list = vec![session("aa11", "gpt 4o mini", "Web Search")];
        let out = requests(&list, 0, "UTC", None).unwrap();
        let row = out.lines().nth(1).unwrap();
        assert_eq!(row.split(' ').count(), 7, "{row}");
        assert!(row.contains(" gpt_4o_mini ") && row.ends_with(" Web_Search"), "{row}");
        let s = sessions(&list);
        assert!(s.contains("gpt_4o_mini turns"), "{s}");
    }
}
