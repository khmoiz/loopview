//! `loopview --check`: reads the three data files the viewer reads and reports what is wrong with them.
//! Read only: it never writes your files and makes no network call. With --demo, main.rs writes the demo files
//! to a temp folder first and deletes them at exit. It finds files that are malformed or that
//! disagree with themselves. It cannot prove that a value is true.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::Value;

use crate::data::{self, Flow, Metrics, Queue, State};

/// The finding text for a stage name the viewer does not read (past the first MAX_STAGES names).
const PAST_MSG: &str = "is past the first 16 stages, which the viewer does not read";

pub const METRICS: &str = "metrics";
pub const FLOW: &str = "flow";
pub const QUEUE: &str = "queue";
/// The three data files, in the order `--check` reads them.
pub const FILES: [&str; 3] = [METRICS, FLOW, QUEUE];

/// The top-level sections `--check` requires in each file, besides `generated`. tests/schema_sync.rs compares these
/// with the `required` list of docs/schema/<file>.schema.json, so the two cannot drift.
pub fn required(file: &str) -> &'static [&'static str] {
    match file {
        METRICS => &["health", "cards"],
        FLOW => &["board", "cards", "side"],
        QUEUE => &["queues", "cards"],
        _ => &[],
    }
}

/// The schema of a data file, relative to the repo root. `--check` names it once for each file with findings.
pub fn schema_path(file: &str) -> String {
    format!("docs/schema/{file}.schema.json")
}
/// The schema of a data file as a GitHub URL. An installed binary has no repo folder, so messages name this.
pub fn schema_url(file: &str) -> String {
    format!("https://github.com/khmoiz/loopview/blob/main/docs/schema/{file}.schema.json")
}
/// A `generated` time more than this many seconds ahead of now is an error.
const FUTURE_SECS: i64 = 300;
/// Largest gap allowed between a stated cache_hit and cache_read / tokens_in.
const RATIO_TOL: f64 = 0.01;
/// Largest gap allowed between a stated total cost and the sum of its parts (costs are written to the cent).
const COST_TOL: f64 = 0.005;
/// Stages a flow card may have. Hand copy: must match the stages that `data::wire_of` maps to columns.
/// A stage that starts with `blocked` is also known. An empty stage is valid and is not checked.
const STAGES: [&str; 9] =
    ["queued", "plan", "worker", "reviewer", "owner", "advisor", "orchestrator", "running", "done"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub file: &'static str,
    /// The card, role or field the finding is about.
    pub at: String,
    /// The name of the check that made the finding.
    pub check: &'static str,
    pub msg: String,
}

/// The three files to check.
pub struct Paths {
    pub metrics: PathBuf,
    pub flow: PathBuf,
    pub queue: PathBuf,
}

impl Paths {
    /// The same defaults as the viewer: --file, --flow and --queue, else the board's flow file and the queue file.
    pub fn resolve(file: Option<PathBuf>, flow: Option<PathBuf>, queue: Option<PathBuf>, board: &str) -> Paths {
        Paths {
            metrics: file.unwrap_or_else(data::default_file),
            flow: flow.unwrap_or_else(|| data::flow_file(board)),
            queue: queue.unwrap_or_else(data::queue_file),
        }
    }
}

#[derive(Default)]
struct Report(Vec<Finding>);

impl Report {
    fn add(
        &mut self,
        level: Level,
        file: &'static str,
        check: &'static str,
        at: impl Into<String>,
        msg: impl Into<String>,
    ) {
        self.0.push(Finding { level, file, at: at.into(), check, msg: msg.into() });
    }

    fn err(&mut self, file: &'static str, check: &'static str, at: impl Into<String>, msg: impl Into<String>) {
        self.add(Level::Error, file, check, at, msg);
    }

    fn warn(&mut self, file: &'static str, check: &'static str, at: impl Into<String>, msg: impl Into<String>) {
        self.add(Level::Warn, file, check, at, msg);
    }
}

/// Runs every check on the three files. A file that cannot be used stops its own checks only.
pub fn check(paths: &Paths, now: i64) -> Vec<Finding> {
    let mut rep = Report::default();
    let metrics = load(&mut rep, METRICS, &paths.metrics, Level::Error, data::parse, now);
    let flow = load(&mut rep, FLOW, &paths.flow, Level::Warn, data::parse_flow, now);
    let queue = load(&mut rep, QUEUE, &paths.queue, Level::Warn, data::parse_queue, now);
    if let Some((raw, m)) = &metrics {
        metrics_checks(&mut rep, raw, m);
        threshold_checks(&mut rep, raw, m);
    }
    if let Some((raw, f)) = &flow {
        flow_checks(&mut rep, raw, f);
    }
    if let Some((_, q)) = &queue {
        queue_checks(&mut rep, q);
    }
    identity(&mut rep, metrics.as_ref().map(|x| &x.1), flow.as_ref().map(|x| &x.1), queue.as_ref().map(|x| &x.1));
    rep.0
}

/// Reads one file and its shape. Returns the raw JSON and the parsed file when the shape is good enough to check.
/// A missing file is `missing` (an error for metrics, a warning for flow and queue).
fn load<T>(
    rep: &mut Report,
    file: &'static str,
    path: &Path,
    missing: Level,
    parse: fn(&str) -> Result<T, String>,
    now: i64,
) -> Option<(Value, T)> {
    let shown = path.display().to_string();
    let need = required(file);
    let body = match std::fs::read_to_string(path) {
        Ok(b) => b,
        Err(e) => {
            let why = if e.kind() == std::io::ErrorKind::NotFound { "no such file".to_string() } else { e.to_string() };
            rep.add(
                missing,
                file,
                "file-missing",
                &shown,
                format!("cannot read: {why}. Fix: copy the shape in {}", schema_url(file)),
            );
            return None;
        }
    };
    let raw: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            rep.err(file, "json-shape", &shown, format!("not valid JSON: {e}"));
            return None;
        }
    };
    if !raw.is_object() {
        rep.err(file, "json-shape", &shown, "the top level is not a JSON object");
        return None;
    }
    let absent: Vec<&str> = need.iter().copied().filter(|k| raw.get(*k).is_none()).collect();
    if !absent.is_empty() {
        rep.err(file, "sections", &shown, format!("missing section: {}", absent.join(", ")));
        return None;
    }
    generated_time(rep, file, &shown, &raw, now);
    match parse(&body) {
        Ok(parsed) => Some((raw, parsed)),
        Err(e) => {
            rep.err(file, "json-shape", &shown, format!("does not parse: {e}"));
            None
        }
    }
}

fn generated_time(rep: &mut Report, file: &'static str, at: &str, raw: &Value, now: i64) {
    let Some(text) = raw.get("generated").and_then(Value::as_str) else {
        rep.err(file, "generated", at, "generated is missing or not text");
        return;
    };
    match data::parse_iso(text) {
        None => rep.err(file, "generated", at, format!("\"{text}\" is not an ISO 8601 time")),
        Some(t) if t - now > FUTURE_SECS => {
            rep.err(file, "generated-future", at, format!("{text} is more than 5 minutes ahead of now"));
        }
        Some(_) => {}
    }
}

/// Each value that appears more than once, once, in order. Empty values are skipped.
fn duplicates<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut dup = BTreeSet::new();
    for v in values {
        if !v.is_empty() && !seen.insert(v) {
            dup.insert(v.to_string());
        }
    }
    dup.into_iter().collect()
}

/// At most 60 characters; a longer value is cut and ends with `…`.
fn short(t: &str) -> String {
    if t.chars().count() > 60 {
        format!("{}…", t.chars().take(59).collect::<String>())
    } else {
        t.to_string()
    }
}

fn some_text(t: &str) -> Option<&str> {
    (!t.is_empty()).then_some(t)
}

/// `1 card` or `3 cards`.
fn n_cards(n: u64) -> String {
    if n == 1 {
        "1 card".to_string()
    } else {
        format!("{n} cards")
    }
}

/// Control characters (Unicode Cc, including ESC, BEL and C1) as visible `\u{..}` escapes.
pub fn visible(line: &str) -> String {
    line.chars().map(|c| if c.is_control() { format!("\\u{{{:x}}}", c as u32) } else { c.to_string() }).collect()
}

fn list(set: &BTreeSet<&str>) -> String {
    set.iter().copied().collect::<Vec<_>>().join(", ")
}

fn metrics_checks(rep: &mut Report, raw: &Value, m: &Metrics) {
    // Read the file's own word: the merged overall hides a bad word when a metric is amber or red.
    let word = raw.get("health").and_then(|h| h.get("overall")).and_then(Value::as_str).unwrap_or("");
    if State::parse(word) == State::Unknown {
        rep.warn(METRICS, "overall-state", "health.overall", "not green, amber or red");
    }
    for id in duplicates(m.cards.iter().map(|c| c.id.as_str())) {
        rep.err(METRICS, "card-ids-unique", &id, "card id appears more than once");
    }
    for code in duplicates(m.cards.iter().filter_map(|c| c.code.as_deref())) {
        rep.err(METRICS, "card-codes-unique", &code, "card code appears more than once");
    }
    for c in &m.cards {
        let name = c.code.as_deref().unwrap_or(&c.id);
        if let (Some(total), Some(i), Some(o)) = (c.total_tokens, c.tokens_in, c.tokens_out) {
            match i.checked_add(o) {
                None => rep.err(METRICS, "total-tokens", name, format!("tokens_in {i} + tokens_out {o} overflow")),
                Some(want) if total != want => rep.err(
                    METRICS,
                    "total-tokens",
                    name,
                    format!("total_tokens {total} is not tokens_in {i} + tokens_out {o} = {want}"),
                ),
                Some(_) => {}
            }
        }
    }
    for r in &m.models {
        if let (Some(t), Some(f), Some(w), Some(rd)) = (r.tokens_in, r.fresh_in, r.cache_write, r.cache_read) {
            match f.checked_add(w).and_then(|x| x.checked_add(rd)) {
                None => rep.err(
                    METRICS,
                    "model-tokens",
                    &r.name,
                    format!("fresh_in {f} + cache_write {w} + cache_read {rd} overflow"),
                ),
                Some(want) if t != want => rep.err(
                    METRICS,
                    "model-tokens",
                    &r.name,
                    format!("tokens_in {t} is not fresh_in {f} + cache_write {w} + cache_read {rd} = {want}"),
                ),
                Some(_) => {}
            }
        }
        if let (Some(hit), Some(t), Some(rd)) = (r.cache_hit, r.tokens_in, r.cache_read) {
            if t > 0 {
                let want = rd as f64 / t as f64;
                if (hit - want).abs() > RATIO_TOL {
                    rep.warn(
                        METRICS,
                        "cache-hit",
                        &r.name,
                        format!("cache_hit {hit} is not cache_read / tokens_in = {want:.3}"),
                    );
                }
            }
        }
    }
    let total_cards = m.cards.len() as u64;
    for c in &m.cards {
        let name = c.code.as_deref().unwrap_or(&c.id);
        if let (Some(p), Some(model)) = (c.peak_prompt_tokens, m.card_model(c)) {
            if let Some(w) = m.window_of(&model) {
                if p > w {
                    rep.warn(
                        METRICS,
                        "context-fill",
                        name,
                        format!(
                            "peak_prompt_tokens {p} is above context_window {w} of {model}. Fix: check the exporter"
                        ),
                    );
                }
            }
        }
    }
    // A fill field of the wrong type reads as "no data" in the viewer. Name the first bad one, once per field.
    let cards = raw.get("cards").and_then(Value::as_array).into_iter().flatten().map(|c| {
        let name = c.get("code").or(c.get("card")).and_then(Value::as_str).unwrap_or("?").to_string();
        (name, c)
    });
    if let Some((name, v)) = bad_whole_field(cards, "peak_prompt_tokens") {
        rep.warn(
            METRICS,
            "fill-field",
            &name,
            format!("peak_prompt_tokens {v} is not a whole number of 0 or more. Fix: check the exporter"),
        );
    }
    let models = raw.get("models").and_then(Value::as_object).into_iter().flatten().map(|(k, v)| (k.clone(), v));
    if let Some((name, v)) = bad_whole_field(models, "context_window") {
        rep.warn(
            METRICS,
            "fill-field",
            &name,
            format!("context_window {v} is not a whole number of 0 or more. Fix: check the exporter"),
        );
    }
    let done = m.cards.iter().filter(|c| c.done).count() as u64;
    if let Some(n) = m.sys_u64("cards") {
        if n != total_cards {
            rep.err(
                METRICS,
                "system-cards",
                "system.cards",
                format!("system.cards is {n} but the file lists {}", n_cards(total_cards)),
            );
        }
    }
    if let Some(n) = m.sys_u64("done") {
        if n != done {
            rep.err(
                METRICS,
                "system-done",
                "system.done",
                format!("system.done is {n} but {} marked done", n_cards(done)),
            );
        }
    }
    let no_ack = m.cards.iter().filter(|c| c.done && !c.acked).count();
    if let Some(v) = m.done_without_ack() {
        if (v - no_ack as f64).abs() > 1e-9 {
            rep.err(
                METRICS,
                "done-without-ack",
                "health.metrics.done_without_ack",
                format!("value is {v} but {} done and not acked", n_cards(no_ack as u64)),
            );
        }
    }
    let roles = m.context_groups("per_role");
    let parts: Option<f64> = roles.iter().map(|g| g.cost_usd).sum();
    if let (Some(total), Some(parts)) = (m.context_total("per_card").and_then(|g| g.cost_usd), parts) {
        if !roles.is_empty() && (parts - total).abs() > COST_TOL {
            rep.err(
                METRICS,
                "role-cost",
                "context.per_role",
                format!("cost_usd of the roles sums to {parts:.2} but per_card cost_usd is {total:.2}"),
            );
        }
    }
}

/// The first (name, value) whose `key` is present, not null, and not a whole number >= 0.
fn bad_whole_field<'a>(mut items: impl Iterator<Item = (String, &'a Value)>, key: &str) -> Option<(String, Value)> {
    items.find_map(|(name, v)| {
        let f = v.get(key).filter(|x| !x.is_null())?;
        f.as_u64().is_none().then(|| (name, f.clone()))
    })
}

/// `thresholds` entries the viewer cannot use. Each one is ignored, and a warning names it.
fn threshold_checks(rep: &mut Report, raw: &Value, m: &Metrics) {
    let Some(section) = raw.get("thresholds") else { return };
    let Some(entries) = section.as_object() else {
        rep.warn(
            METRICS,
            "threshold-shape",
            "thresholds",
            "is not an object of metric limits. Fix: key the object by metric name, one entry per metric",
        );
        return;
    };
    for (name, entry) in entries {
        if !m.metrics.iter().any(|x| &x.name == name) {
            rep.warn(METRICS, "threshold-shape", name, "no metric of this name in health.metrics. Fix: rename the key to a metric in health.metrics, or remove the entry");
        }
        let Some(o) = entry.as_object() else {
            rep.warn(
                METRICS,
                "threshold-shape",
                name,
                "is not an object with good, bad and higher_is_better. Fix: give it those three keys",
            );
            continue;
        };
        let number = |key: &str| o.get(key).and_then(Value::as_f64);
        for key in ["good", "bad"] {
            match o.get(key) {
                None => {
                    rep.warn(METRICS, "threshold-shape", name, format!("{key} is missing. Fix: add {key} as a number"))
                }
                Some(_) if number(key).is_none() => rep.warn(
                    METRICS,
                    "threshold-shape",
                    name,
                    format!("{key} is not a number. Fix: write {key} as a JSON number"),
                ),
                Some(_) => {}
            }
        }
        if o.get("higher_is_better").and_then(Value::as_bool).is_none() {
            rep.warn(
                METRICS,
                "threshold-shape",
                name,
                "higher_is_better is not true or false. Fix: write true or false",
            );
        }
        if let (Some(g), Some(b)) = (number("good"), number("bad")) {
            if g == b {
                rep.warn(
                    METRICS,
                    "threshold-shape",
                    name,
                    "good equals bad; the entry is ignored. Fix: set good and bad to different numbers",
                );
            }
        }
    }
}

fn flow_checks(rep: &mut Report, raw: &Value, f: &Flow) {
    let find = |p: &str| f.cards.iter().find(|c| c.code == p || c.card == p);
    for id in duplicates(f.cards.iter().map(|c| c.card.as_str())) {
        rep.err(FLOW, "card-ids-unique", &id, "card id appears more than once");
    }
    for code in duplicates(f.cards.iter().map(|c| c.code.as_str())) {
        rep.err(FLOW, "card-codes-unique", &code, "card code appears more than once");
    }
    let known: Vec<String> = f.stages.clone().unwrap_or_else(|| STAGES.iter().map(|s| s.to_string()).collect());
    if f.format > 2 {
        rep.warn(
            FLOW,
            "format-known",
            "format",
            format!("format {} is newer than this check reads (1 and 2)", f.format),
        );
    }
    if let Some(v) = raw.get("format").filter(|v| !v.is_null()) {
        if v.as_u64().is_none_or(|n| n == 0) {
            rep.warn(FLOW, "format-shape", "format", "format must be a positive integer; it is read as 1");
        }
    }
    // Shape checks read the raw file: the parser drops what it cannot use, and these say so.
    if let Some(v) = raw.get("stages").filter(|v| !v.is_null()) {
        match v.as_array() {
            None => rep.warn(
                FLOW,
                "stages-shape",
                "stages",
                "stages must be a list of stage names; it is not a list, so the default columns are used",
            ),
            Some(a) => {
                if a.len() > data::MAX_STAGES {
                    rep.warn(
                        FLOW,
                        "stages-too-many",
                        "stages",
                        format!("stages lists {} names; loopview reads the first {}", a.len(), data::MAX_STAGES),
                    );
                }
                if a.iter().any(|s| !s.as_str().is_some_and(|s| s.chars().any(|c| !c.is_control()))) {
                    rep.warn(
                        FLOW,
                        "stages-shape",
                        "stages",
                        "stages must be a list of non-empty strings; other entries are ignored",
                    );
                }
            }
        }
    }
    if let Some(list) = &f.stages {
        for s in duplicates(list.iter().map(String::as_str)) {
            let s = short(&s);
            rep.warn(
                FLOW,
                "stages-unique",
                &s,
                format!("stage \"{s}\" appears more than once in stages; only its first column gets cards"),
            );
        }
    }
    // `f.stages` is already cut to the first MAX_STAGES names, so a name past that cut is read from the file.
    let raw_stages: Vec<String> = raw
        .get("stages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>()))
        .filter(|s| !s.is_empty())
        .collect();
    let past_viewer = |stage: &str| raw_stages.iter().position(|s| s == stage).is_some_and(|i| i >= data::MAX_STAGES);
    for c in &f.cards {
        if !c.stage.is_empty() && !c.stage.starts_with("blocked") {
            if past_viewer(&c.stage) {
                rep.err(FLOW, "stage-known", &c.code, format!("stage \"{}\" {PAST_MSG}", short(&c.stage)));
            } else if !known.contains(&c.stage) {
                let msg = match &f.stages {
                    Some(_) => format!("stage \"{}\" is not in stages", short(&c.stage)),
                    None => format!("stage \"{}\" is not a known stage ({})", short(&c.stage), known.join(", ")),
                };
                rep.err(FLOW, "stage-known", &c.code, msg);
            }
        }
        if let Some(list) = &f.stages {
            // The advisor is a side box, and done and queued cards go to their own columns: none need a stage in the list.
            let exempt = c.wire_stage == "advisor" || matches!(c.state.as_str(), "done" | "queued");
            if !exempt && past_viewer(&c.wire_stage) {
                rep.warn(FLOW, "wire-known", &c.code, format!("wire stage \"{}\" {PAST_MSG}", short(&c.wire_stage)));
            } else if !exempt && data::stage_index(list, &c.wire_stage).is_none() {
                rep.warn(
                    FLOW,
                    "wire-known",
                    &c.code,
                    format!("wire stage \"{}\" is not in stages; shown in the first column", short(&c.wire_stage)),
                );
            }
        }
        for p in &c.parents {
            if find(p).is_none() {
                rep.err(FLOW, "parent-exists", &c.code, format!("parent {p} names no card in this file"));
            }
        }
    }
    for c in raw.get("cards").and_then(Value::as_array).into_iter().flatten() {
        let (Some(id), Some(state)) = (c.get("card").and_then(Value::as_str), c.get("state").and_then(Value::as_str))
        else {
            continue;
        };
        if !data::STATES.contains(&state) {
            rep.warn(FLOW, "state-known", id, format!("state \"{state}\" is not one of {}", data::STATES.join(", ")));
        }
    }
    let held =
        f.cards.iter().filter(|c| c.parents.iter().any(|p| find(p).is_none_or(|x| x.state != "done"))).count() as u64;
    if f.held != held {
        rep.err(
            FLOW,
            "blocked-deps",
            "totals.blocked_deps",
            format!("blocked_deps is {} but {} with a parent that is not done", f.held, n_cards(held)),
        );
    }
    let owner: BTreeSet<&str> = f.owner.iter().map(String::as_str).collect();
    let on_you: BTreeSet<&str> = f.cards.iter().filter(|c| c.state == "on_you").map(|c| c.card.as_str()).collect();
    if owner != on_you {
        rep.err(
            FLOW,
            "owner-box",
            "side.owner.cards",
            format!("the owner box lists [{}] but cards on_you are [{}]", list(&owner), list(&on_you)),
        );
    }
    let advisor: BTreeSet<&str> = f.advisor.iter().map(String::as_str).collect();
    let wired: BTreeSet<&str> = f.cards.iter().filter(|c| c.wire_stage == "advisor").map(|c| c.card.as_str()).collect();
    if advisor != wired {
        rep.err(
            FLOW,
            "advisor-box",
            "side.advisor.cards",
            format!("the advisor box lists [{}] but cards on the advisor stage are [{}]", list(&advisor), list(&wired)),
        );
    }
}

fn queue_checks(rep: &mut Report, q: &Queue) {
    for id in duplicates(q.cards.iter().map(|c| c.id.as_str())) {
        rep.err(QUEUE, "card-ids-unique", &id, "card id appears more than once");
    }
    for code in duplicates(q.cards.iter().filter_map(|c| c.code.as_deref())) {
        rep.err(QUEUE, "card-codes-unique", &code, "card code appears more than once");
    }
    for (role, depth, _, running) in &q.roles {
        let waiting = q.cards.iter().filter(|c| c.queue == *role && c.group != "running").count() as u64;
        let flight = q.cards.iter().filter(|c| c.queue == *role && c.group == "running").count() as u64;
        if *depth != waiting {
            rep.err(
                QUEUE,
                "queue-depth",
                format!("queues.{role}"),
                format!("depth is {depth} but {} waiting in this queue", n_cards(waiting)),
            );
        }
        if *running != flight {
            rep.err(
                QUEUE,
                "queue-running",
                format!("queues.{role}"),
                format!("running is {running} but {} running in this queue", n_cards(flight)),
            );
        }
    }
    for c in &q.cards {
        if !q.roles.iter().any(|(role, ..)| *role == c.queue) {
            rep.warn(QUEUE, "queue-role-known", &c.id, format!("queue \"{}\" is not in queues", c.queue));
        }
    }
}

/// One file's view of a card: the file, and its code and title (None when the file gives none).
type Row<'a> = (&'static str, Option<&'a str>, Option<&'a str>);

/// A card id in two files must have the same code and the same title in both.
fn identity(rep: &mut Report, m: Option<&Metrics>, f: Option<&Flow>, q: Option<&Queue>) {
    let mut seen: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
    if let Some(m) = m {
        for c in &m.cards {
            seen.entry(c.id.as_str()).or_default().push((
                METRICS,
                c.code.as_deref(),
                c.title.as_deref().and_then(some_text),
            ));
        }
    }
    if let Some(f) = f {
        for c in &f.cards {
            // The flow parser falls back to the card id for a missing code, so an id as code means no code.
            let code = (c.code != c.card).then_some(c.code.as_str());
            seen.entry(c.card.as_str()).or_default().push((FLOW, code, some_text(&c.title)));
        }
    }
    if let Some(q) = q {
        for c in q.cards.iter().filter(|c| !c.id.is_empty()) {
            seen.entry(c.id.as_str()).or_default().push((QUEUE, c.code.as_deref(), some_text(&c.title)));
        }
    }
    for (id, rows) in &seen {
        let first = rows[0];
        for &(file, code, title) in &rows[1..] {
            let mut diffs = Vec::new();
            if let (Some(a), Some(b)) = (first.1, code) {
                if a != b {
                    diffs.push(format!("code {b} here, {a} in {}", first.0));
                }
            }
            if let (Some(a), Some(b)) = (first.2, title) {
                if a != b {
                    diffs.push(format!("title \"{b}\" here, \"{a}\" in {}", first.0));
                }
            }
            if !diffs.is_empty() {
                rep.err(file, "card-identity", *id, diffs.join("; "));
            }
        }
    }
}

/// `loopview --check`: prints one line per finding and a count line. Exit 1 when there is an error.
/// Control characters in a finding are printed as escapes, so a data file cannot change the terminal.
pub fn run(
    file: Option<PathBuf>,
    flow: Option<PathBuf>,
    queue: Option<PathBuf>,
    board: &str,
    now: i64,
    demo: bool,
) -> ExitCode {
    let findings = check(&Paths::resolve(file, flow, queue, board), now);
    let errors = findings.iter().filter(|f| f.level == Level::Error).count();
    let mut text = String::new();
    for f in &findings {
        let label = match f.level {
            Level::Error => "error",
            Level::Warn => "warn",
        };
        let line = format!("{label} {} {} ({}): {}", f.file, f.at, f.check, f.msg);
        text += &visible(&line);
        text.push('\n');
    }
    // One schema line per file with findings, not a suffix per finding: finding lines stay short at 80 columns.
    for file in FILES.iter().filter(|file| findings.iter().any(|f| f.file == **file)) {
        text += &format!("schema for {file}: {}\n", schema_url(file));
    }
    // The actions config is checked only when it exists. A missing file means actions are off, which is fine.
    let mut errors = errors;
    let warnings = findings.len() - errors;
    let actions_path = crate::actions::config_path();
    if let crate::actions::Load::Invalid(msg) = crate::actions::load_config(&actions_path, demo) {
        text += &visible(&format!("error {} (actions): {msg}", actions_path.display()));
        text.push('\n');
        errors += 1;
    }
    text += &format!("errors: {errors}, warnings: {warnings}\n");
    // write_all, not print!: a closed pipe must end quietly, as in plain.rs.
    let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
