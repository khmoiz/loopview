//! Reads the metrics file (see demo/metrics.json). Read only; never writes.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Green,
    Amber,
    Red,
    Unknown,
}

impl State {
    pub fn parse(s: &str) -> State {
        match s {
            "green" => State::Green,
            "amber" => State::Amber,
            "red" => State::Red,
            _ => State::Unknown,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            State::Green => "green",
            State::Amber => "amber",
            State::Red => "red",
            State::Unknown => "unknown",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            State::Green => "●",
            State::Amber => "▲",
            State::Unknown => "·",
            State::Red => "✕",
        }
    }

    /// How bad a state is for overall health: red 2, amber 1, otherwise 0.
    pub fn severity(self) -> u8 {
        match self {
            State::Red => 2,
            State::Amber => 1,
            State::Green | State::Unknown => 0,
        }
    }

    /// Lower ranks first. Unknown ranks as amber.
    pub fn rank(self) -> u8 {
        match self {
            State::Red => 0,
            State::Amber | State::Unknown => 1,
            State::Green => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    pub name: String,
    pub value: Option<f64>,
    pub state: State,
}

/// A limit set in the metrics file (`thresholds`). Green at or past `good`, red at or past `bad` on the other
/// side, amber between. Only a valid entry is kept; see `parse_limit`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub good: f64,
    pub bad: f64,
    pub higher_is_better: bool,
}

impl Limit {
    pub fn state(&self, v: f64) -> State {
        let (good_side, bad_side) =
            if self.higher_is_better { (v >= self.good, v <= self.bad) } else { (v <= self.good, v >= self.bad) };
        if good_side {
            State::Green
        } else if bad_side {
            State::Red
        } else {
            State::Amber
        }
    }

    /// The Threshold column text, e.g. "green 0.9 or more; red 0.5 or less".
    pub fn text(&self) -> String {
        if self.higher_is_better {
            format!("green {} or more; red {} or less", self.good, self.bad)
        } else {
            format!("green {} or less; red {} or more", self.good, self.bad)
        }
    }
}

/// The built-in pass@1 green line: the owner first-pass floor (R20), the same value as the first-pass block.
pub const PASS_AT_1_LIMIT: f64 = crate::firstpass::FLOOR;
/// The built-in pass@1 amber line (the threshold text of pass_at_1 below).
pub const PASS_AT_1_AMBER: f64 = 0.6;

/// The built-in pass@1 state: green from the floor, amber from the amber line, else red.
pub fn pass_at_1_state(v: f64) -> State {
    if v >= PASS_AT_1_LIMIT {
        State::Green
    } else if v >= PASS_AT_1_AMBER {
        State::Amber
    } else {
        State::Red
    }
}

/// The built-in limit of a metric when `thresholds` has no entry for it.
pub fn built_in_limit(name: &str) -> Option<f64> {
    match name {
        "pass_at_1" => Some(PASS_AT_1_LIMIT),
        "escalation_rate" => Some(0.1),
        "schema_fault_rate" => Some(0.05),
        _ => None,
    }
}

/// Reads one entry of `thresholds`. None when a number is missing or not finite, `higher_is_better` is not a
/// bool, or `good` equals `bad`. The viewer then ignores the entry and keeps the file's own states.
pub fn parse_limit(v: &Value) -> Option<Limit> {
    let good = v.get("good")?.as_f64().filter(|x| x.is_finite())?;
    let bad = v.get("bad")?.as_f64().filter(|x| x.is_finite())?;
    let higher_is_better = v.get("higher_is_better")?.as_bool()?;
    (good != bad).then_some(Limit { good, bad, higher_is_better })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardState {
    Green,
    Amber,
    Red,
    Open,
}

impl CardState {
    pub fn word(self) -> &'static str {
        match self {
            CardState::Green => "green",
            CardState::Amber => "amber",
            CardState::Red => "red",
            CardState::Open => "open",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            CardState::Red => 0,
            CardState::Amber => 1,
            CardState::Open => 2,
            CardState::Green => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub code: Option<String>,
    pub title: Option<String>,
    pub done: bool,
    pub acked: bool,
    pub tracked: bool,
    pub tries: u64,
    pub verdicts: Vec<String>,
    pub first_pass: Option<String>,
    /// From the gate (audit.gate) when the metrics file lists it per card; None when absent.
    pub done_without_ack: Option<bool>,
    /// The card was closed by an override (`closed_by_override`). Such a card is unconfirmed.
    pub closed_by_override: Option<bool>,
    /// The card's close time (ISO 8601), when the metrics file gives one. None when absent or not a valid ISO date-time.
    pub closed_at: Option<String>,
    pub escalations: u64,
    pub executor: Option<String>,
    pub reviewers: Vec<String>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub cost_usd: Option<f64>,
    /// Input plus output tokens of all the card's runs. None without a usage run.
    pub total_tokens: Option<u64>,
    pub tokens_per_run: Option<f64>,
    /// Largest prompt (input) token count of one run, from the exporter. None when the file has no field.
    pub peak_prompt_tokens: Option<u64>,
    /// True when one run's input plus output is above policy.HEAVY_RUN_TOKENS. None without a usage run.
    pub heavy: Option<bool>,
}

impl Card {
    pub fn state(&self) -> CardState {
        let last_failed = self.verdicts.last().map(String::as_str) == Some("fail");
        if self.escalations > 0 || (!self.done && last_failed) {
            CardState::Red
        } else if self.done && self.acked {
            CardState::Green
        } else if self.done {
            CardState::Amber
        } else {
            CardState::Open
        }
    }

    pub fn final_action(&self) -> &'static str {
        let last = self.verdicts.last().map(String::as_str);
        match (self.done, self.acked, self.tracked) {
            (true, true, _) => "acked",
            (true, false, true) => "done without ack",
            (true, false, false) => "done, untracked",
            _ if self.escalations > 0 => "escalated",
            _ if last == Some("fail") => "rework",
            _ if last == Some("pass") => "passed review",
            _ if self.tries > 0 => "in progress",
            _ => "open",
        }
    }

    /// "yes (N receipt rework)" when the first verdict passed after more than one receipt.
    pub fn first_pass_text(&self) -> String {
        match self.first_pass.as_deref() {
            Some("yes") if self.tries > 1 => {
                let n = self.tries - 1;
                format!("yes ({n} receipt rework{})", if n == 1 { "" } else { "s" })
            }
            Some(v) => v.to_string(),
            None => "no data".to_string(),
        }
    }

    /// Oldest first. The metrics file keeps counts and verdict order only, so receipts
    /// and refreshes are rebuilt from those counts.
    pub fn trail(&self) -> Vec<String> {
        let mut out = Vec::new();
        for i in 0..(self.tries as usize).max(self.verdicts.len()) {
            if i < self.tries as usize {
                out.push("receipt".to_string());
            }
            if let Some(v) = self.verdicts.get(i) {
                out.push(format!("verdict {v}"));
            }
        }
        if self.acked {
            out.push("refresh".to_string());
            out.push("ack".to_string());
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    pub name: String,
    pub cards: Option<u64>,
    pub first_pass: Option<f64>,
    pub mean_tries: Option<f64>,
    pub verdicts: Option<u64>,
    pub reject_rate: Option<f64>,
    pub cards_reviewed: Option<u64>,
}

/// A profile from the `profiles` section (metrics.py): its role, the model in its config, and the newest model seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub role: Option<String>,
    pub configured: Option<String>,
    pub seen: Option<String>,
}

/// One group of the `context` section (per role, model, step, try or card).
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub count: u64,
    pub tokens_in_mean: Option<f64>,
    pub tokens_out_mean: Option<f64>,
    pub cost_usd: Option<f64>,
}

/// One served model from the `models` section (metrics.py, P3-FLOW-DATA): one row per model that ran.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRow {
    pub name: String,
    pub runs: Option<u64>,
    pub cards: Option<u64>,
    pub profiles: Vec<String>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// Fresh input, cache writes and cache reads: the three parts of tokens_in.
    pub fresh_in: Option<u64>,
    pub cache_write: Option<u64>,
    pub cache_read: Option<u64>,
    /// cache_read / tokens_in. None when the model has no usage.
    pub cache_hit: Option<f64>,
    /// tokens_in per run that carries usage.
    pub tokens_per_run: Option<f64>,
    /// The model's context window in tokens, from the exporter. None when the file has no field.
    pub context_window: Option<u64>,
    /// Estimate at policy.PRICES. None when the model has no price (shown as unknown, never 0).
    pub est_cost_usd: Option<f64>,
    pub last_seen: Option<String>,
    /// Plain text, e.g. "fallback from claude-opus-5-5". Empty when nothing is flagged.
    pub flags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    pub generated: String,
    pub generated_epoch: Option<i64>,
    /// Hours after which the newest record makes the source `stale`. From `stale_after_hours`; 24 by default.
    pub stale_after_hours: i64,
    /// "live" or "all" (metrics.py); None for files written before the scope existed.
    pub scope: Option<String>,
    pub overall: State,
    pub metrics: Vec<Metric>,
    /// Valid entries of the optional `thresholds` section, by metric name.
    pub thresholds: BTreeMap<String, Limit>,
    pub system: Value,
    pub cards: Vec<Card>,
    pub executors: Vec<Actor>,
    pub reviewers: Vec<Actor>,
    /// Keyed by profile name. Files written before the section existed have none (show "no data").
    pub profiles: BTreeMap<String, Profile>,
    pub causes: Vec<(&'static str, Option<u64>)>,
    pub notes: Vec<String>,
    pub areas: Option<Value>,
    pub context: Option<Value>,
    /// Served models, sorted by name. Empty when the file has no `models` section.
    pub models: Vec<ModelRow>,
    /// Time to complete (metrics.py `durations`). None for files written before the section existed.
    pub durations: Option<Durations>,
    /// Agent sessions from `--claude-code` and `--codex`. Empty without them.
    pub sessions: Vec<crate::claude::Session>,
    /// Newest rate-limit snapshot per source (`codex`). Empty without a Codex transcript or a demo block.
    pub rate_limits: BTreeMap<String, crate::ratelimit::RateLimits>,
}

/// Stats of one row, in minutes. A row with no items is left out of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct DurStats {
    pub n: Option<u64>,
    pub shortest: Option<f64>,
    pub avg_short_10: Option<f64>,
    pub average: Option<f64>,
    pub avg_long_10: Option<f64>,
    pub longest: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Durations {
    pub cards: Option<DurStats>,
    /// Keyed by run profile, sorted.
    pub profiles: BTreeMap<String, DurStats>,
}

/// One card on the Flow page. `state` and `wire_stage` are read from the file when it
/// has them; otherwise they come from today's fields (see `flow_state` and `wire_of`).
#[derive(Clone, Debug, PartialEq)]
pub struct FlowCard {
    pub card: String,
    /// The card code, e.g. P3-GATE. Falls back to the card id.
    pub code: String,
    pub title: String,
    pub group: String,
    pub status: String,
    pub stage: String,
    pub action: String,
    pub reason: String,
    pub profile: Option<String>,
    pub served_model: Option<String>,
    /// `record`, `span` or `cfg`. `cfg` is the configured model, not one seen in a run.
    pub model_source: Option<String>,
    /// The card's model override (set-model). None when the card has no pin.
    pub model_pin: Option<String>,
    /// The profile's configured model.
    pub profile_default: Option<String>,
    /// True when the card is on a rework step (the engine picks a higher model).
    pub rework: bool,
    pub minutes_in_stage: Option<f64>,
    /// One of run, stuck, on_you, queued, parked, done.
    pub state: String,
    /// The wire column of a card: queued, plan, worker, reviewer, done, or advisor (a detour, not a column).
    pub wire_stage: String,
    /// For an advisor detour: the step the loop comes back from (`worker` or `reviewer`).
    pub detour_from: Option<String>,
    pub cause: String,
    pub next_action: String,
    pub next_stage: String,
    /// Reason of the last refused release. None when the card was not refused.
    pub refused: Option<String>,
    pub parents: Vec<String>,
    /// Parents not yet done: the WHY and AFTER cells name only these. Older files: all parents.
    pub open_parents: Vec<String>,
    /// Planning round (1 to 3) of a card on the plan stage. None when the file has none.
    pub round: Option<u64>,
    /// Kanban runs of the card. Two or more on an open card draw the rework arc.
    pub runs: u64,
}

/// The engine or the watch cron box: when it last ran, and its events and summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    pub last_run: Option<String>,
    pub last_events: Vec<String>,
    /// Engine summary: the last cycle time, the error count and the status.
    pub last_cycle: Option<String>,
    pub errors: u64,
    pub status: Option<String>,
    /// Engine: releases refused in the last cycle, as (code, reason).
    pub refused: Vec<(String, String)>,
    /// Engine: the card the engine released last.
    pub last_release: Option<String>,
    /// Watch: open alerts, the first one first.
    pub alerts: Vec<String>,
}

/// runs/loop/flow/<board>.json, read only. Stage names and side boxes follow demo/flow.json.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub board: String,
    pub generated: String,
    pub cards: Vec<FlowCard>,
    /// Card ids in the owner box (cards waiting for you) and the advisor box (Fable runs).
    pub owner: Vec<String>,
    pub advisor: Vec<String>,
    /// Cards held because a parent is not done (`totals.blocked_deps`). 0 when the file has none.
    pub held: u64,
    pub engine: Log,
    pub watch: Log,
    /// Groups named in the file's `groups` section, so a group with no cards still gets a lane.
    pub listed_groups: Vec<String>,
    /// Lane names, e.g. P3 = apply. Empty when the file has no `group_names`.
    pub group_names: BTreeMap<String, String>,
    /// Health from the file: (state, cause). None when the file has no `health`.
    pub health: Option<(String, String)>,
    /// The system block. None when the file has none.
    pub system: Option<System>,
    /// The file's `stages`: the wire columns in order. None when the file has none (today's five).
    pub stages: Option<Vec<String>>,
    /// The file's `format` (1 when absent). Above 2, the viewer still reads what it can.
    pub format: u64,
}

/// The most stages loopview reads. A longer `stages` list is cut to this.
pub const MAX_STAGES: usize = 16;

/// The wire columns when the file has no `stages`.
pub const DEFAULT_STAGES: [&str; 5] = ["queued", "plan", "executor", "reviewer", "done"];

/// The column of a wire stage in `stages`. Exact match only. None when the list has no such stage.
pub fn stage_index(stages: &[String], wire: &str) -> Option<usize> {
    stages.iter().position(|s| s == wire)
}

/// The memory gate, the local LLM and the agents, as the flow file names them. A null field is None.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub mem_free_pct: Option<f64>,
    pub gate_threshold_pct: Option<f64>,
    pub gate_ok: Option<bool>,
    pub llm_rss_gb: Option<f64>,
    pub llm_loaded: Option<bool>,
    pub agents: Option<u64>,
    pub agents_rss_gb: Option<f64>,
}

impl Flow {
    /// Distinct groups (LOOP, P2, P3, other) of the cards and of the `groups` section, sorted.
    pub fn groups(&self) -> Vec<String> {
        let mut g: Vec<String> =
            self.cards.iter().map(|c| c.group.clone()).chain(self.listed_groups.iter().cloned()).collect();
        g.sort();
        g.dedup();
        g
    }
}

pub const STATES: [&str; 6] = ["run", "stuck", "on_you", "queued", "parked", "done"];

/// The state of a card: the file's `state` when it is one of the five, else worked out from
/// today's fields (`stage`, `status`, the owner box). Queued is the fallback for the rest.
fn flow_state(c: &Value, id: &str, owner: &[String]) -> String {
    let raw = text(c, "state").unwrap_or_default();
    if STATES.contains(&raw.as_str()) {
        return raw;
    }
    let stage = text(c, "stage").unwrap_or_default();
    let status = text(c, "status").unwrap_or_default();
    let s = if stage == "done" || status == "done" {
        "done"
    } else if owner.iter().any(|o| o == id) {
        "on_you"
    } else if status == "triage" {
        "stuck"
    } else if status == "running" {
        "run"
    } else {
        "queued"
    };
    s.to_string()
}

/// The wire column of a card when the file does not name one. A queued card waits in orchestrator.
fn wire_of(state: &str, id: &str, advisor: &[String], stage: &str) -> String {
    let s = match state {
        "done" => "done",
        "on_you" => "owner",
        _ if advisor.iter().any(|a| a == id) => "advisor",
        _ if stage.is_empty() || stage.starts_with("blocked") || stage == "running" => "orchestrator",
        _ => stage,
    };
    s.to_string()
}

/// Model and source for the running row: `haiku (base)`, `sonnet (rework step)`, `sonnet (pin)`,
/// `sonnet (fallback)`, or `? (not recorded)` when no run holds the served model.
pub fn model_label(c: &FlowCard) -> String {
    let Some(served) = c.served_model.as_deref() else {
        return "? (not recorded)".to_string();
    };
    let family = ["haiku", "sonnet", "opus", "luna", "terra", "sol", "fable"]
        .into_iter()
        .find(|f| served.contains(f))
        .unwrap_or(served);
    let source = if c.rework {
        "rework step"
    } else if c.model_pin.as_deref() == Some(served) {
        "pin"
    } else if let Some(default) = c.profile_default.as_deref() {
        if served == default {
            "base"
        } else {
            "fallback"
        }
    } else {
        return "? (not recorded)".to_string();
    };
    format!("{family} ({source})")
}

/// Parses a flow file. Errors are one line that names the problem.
pub fn parse_flow(input: &str) -> Result<Flow, String> {
    let root: Value = serde_json::from_str(input).map_err(|e| format!("not valid JSON ({e})"))?;
    if !root.is_object() {
        return Err("the top level is not a JSON object".to_string());
    }
    let board = text(&root, "board").ok_or_else(|| "board is missing".to_string())?;
    let side = root.get("side");
    let ids = |key: &str| side.and_then(|s| s.get(key)).map_or(Vec::new(), |b| strings(b, "cards"));
    let owner = ids("owner");
    let advisor = ids("advisor");
    let mut cards = Vec::new();
    for c in root.get("cards").and_then(Value::as_array).into_iter().flatten() {
        let card = text(c, "card").ok_or_else(|| "a card has no id".to_string())?;
        let state = flow_state(c, &card, &owner);
        let stage = text(c, "stage").unwrap_or_default();
        let wire = text(c, "wire_stage").unwrap_or_else(|| wire_of(&state, &card, &advisor, &stage));
        cards.push(FlowCard {
            code: text(c, "code").unwrap_or_else(|| card.clone()),
            title: text(c, "title").unwrap_or_default(),
            group: text(c, "group").unwrap_or_else(|| "other".to_string()),
            status: text(c, "status").unwrap_or_default(),
            stage,
            action: text(c, "action").unwrap_or_default(),
            reason: text(c, "reason").unwrap_or_default(),
            profile: text(c, "profile"),
            served_model: text(c, "served_model"),
            model_source: text(c, "model_source"),
            model_pin: text(c, "model_pin"),
            profile_default: text(c, "profile_default"),
            rework: c.get("rework").and_then(Value::as_bool).unwrap_or(false),
            minutes_in_stage: num(c, "in_stage_minutes").or_else(|| num(c, "minutes_in_stage")),
            state,
            wire_stage: wire,
            detour_from: text(c, "detour_from"),
            cause: text(c, "cause").unwrap_or_default(),
            next_action: text(c, "next_action").unwrap_or_default(),
            next_stage: text(c, "next_stage").unwrap_or_default(),
            refused: text(c, "refused"),
            parents: strings(c, "parents"),
            open_parents: if c.get("open_parents").is_some() {
                strings(c, "open_parents")
            } else {
                strings(c, "parents")
            },
            round: uint(c, "round"),
            runs: uint(c, "runs").unwrap_or(0),
            card,
        });
    }
    let log = |key: &str| {
        let b = side.and_then(|s| s.get(key));
        let summary = b.and_then(|x| x.get("summary"));
        Log {
            last_run: b.and_then(|x| text(x, "last_run")),
            last_events: b.map_or(Vec::new(), |x| strings(x, "last_events")),
            last_cycle: summary.and_then(|s| text(s, "last_cycle")),
            errors: summary.and_then(|s| uint(s, "errors")).unwrap_or(0),
            status: summary.and_then(|s| text(s, "status")),
            refused: b
                .and_then(|x| x.get("refused"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| Some((text(r, "code")?, text(r, "reason").unwrap_or_default())))
                .collect(),
            last_release: b.and_then(|x| text(x, "last_release")),
            alerts: b.map_or(Vec::new(), |x| strings(x, "alerts")),
        }
    };
    let health = side
        .and_then(|s| s.get("health"))
        .and_then(|h| Some((text(h, "state")?, text(h, "cause").unwrap_or_default())));
    Ok(Flow {
        board,
        generated: text(&root, "generated").unwrap_or_default(),
        cards,
        owner,
        advisor,
        held: root.get("totals").and_then(|t| uint(t, "blocked_deps")).unwrap_or(0),
        engine: log("engine"),
        watch: log("watch"),
        listed_groups: root
            .get("groups")
            .and_then(Value::as_object)
            .map_or(Vec::new(), |g| g.keys().cloned().collect()),
        group_names: root.get("group_names").and_then(Value::as_object).map_or(BTreeMap::new(), |g| {
            g.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
        }),
        health,
        system: root.get("system").filter(|s| s.is_object()).map(system_of),
        stages: root
            .get("stages")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>()))
                    .filter(|s| !s.is_empty())
                    .take(MAX_STAGES)
                    .collect::<Vec<String>>()
            })
            .filter(|s| !s.is_empty()),
        format: uint(&root, "format").filter(|&n| n > 0).unwrap_or(1),
    })
}

fn system_of(v: &Value) -> System {
    let flag = |key: &str| v.get(key).and_then(Value::as_bool);
    System {
        mem_free_pct: num(v, "mem_free_pct"),
        gate_threshold_pct: num(v, "gate_threshold_pct"),
        gate_ok: flag("gate_ok"),
        llm_rss_gb: num(v, "llm_rss_gb"),
        llm_loaded: flag("llm_loaded"),
        agents: uint(v, "agents"),
        agents_rss_gb: num(v, "agents_rss_gb"),
    }
}

/// Reads a flow file. Errors name the path and the fix.
pub fn load_flow(path: &Path) -> Result<Flow, String> {
    const FIX: &str = "Fix: write this file, or try loopview --demo. Schema: https://github.com/khmoiz/loopview/blob/main/docs/schema/flow.schema.json";
    let shown = path.display();
    let body = std::fs::read_to_string(path).map_err(|e| {
        let reason = match e.kind() {
            std::io::ErrorKind::NotFound => "no such file".to_string(),
            _ => e.to_string(),
        };
        format!("cannot read {shown}: {reason}. {FIX}")
    })?;
    parse_flow(&body).map_err(|e| format!("{shown} is not a flow file: {e}. {FIX}"))
}

/// The flow file for a board (the loop instance): runs/loop/flow/<board>.json.
pub fn flow_file(board: &str) -> PathBuf {
    PathBuf::from("runs/loop/flow").join(format!("{board}.json"))
}

/// Where the viewer appends a failed reload, one line each. Relative to the repo, like the flow file.
pub fn log_file() -> PathBuf {
    PathBuf::from("runs/loop/flow/loopview.log")
}

/// Appends one line to the log. A write that fails is dropped: the log must never stop or print on the viewer.
pub fn append_log(path: &Path, when: i64, msg: &str) {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{when} {}", msg.replace('\n', " "));
    }
}

/// When a file was last written. None when it cannot be read: the viewer then treats it as unchanged.
pub fn mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// A board name becomes a file name, so only letters, digits, '-' and '_' are allowed.
pub fn valid_board(board: &str) -> bool {
    !board.is_empty() && board.len() <= 64 && board.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Threshold text for the Health page.
pub fn threshold(name: &str) -> &'static str {
    match name {
        "pass_at_1" => "green 0.9 or more; amber 0.6 or more",
        "escalation_rate" => "green 0.1 or less; amber 0.25 or less",
        "schema_fault_rate" => "green 0.05 or less; amber 0.15 or less",
        "unhooked_actions" => "green 0; amber 5 or less",
        "done_without_ack" => "green 0",
        "closed_by_override" => "amber above 0; permanent record",
        "review_cards" => "green 0; amber above 0",
        _ => "",
    }
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key)?.as_f64()
}

fn uint(v: &Value, key: &str) -> Option<u64> {
    v.get(key)?.as_u64()
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_string)
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn object(v: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    v.and_then(Value::as_object).into_iter().flat_map(|m| m.iter())
}

fn group_of(name: &str, g: &Value) -> Group {
    Group {
        name: name.to_string(),
        count: uint(g, "count").unwrap_or(0),
        tokens_in_mean: g.get("tokens_in").and_then(|t| num(t, "mean")),
        tokens_out_mean: g.get("tokens_out").and_then(|t| num(t, "mean")),
        cost_usd: num(g, "cost_usd"),
    }
}

fn actors(v: Option<&Value>) -> Vec<Actor> {
    object(v)
        .map(|(name, a)| Actor {
            name: name.clone(),
            cards: uint(a, "cards"),
            first_pass: num(a, "first_pass_acceptance"),
            mean_tries: num(a, "mean_tries_done"),
            verdicts: uint(a, "verdicts"),
            reject_rate: num(a, "reject_rate"),
            cards_reviewed: uint(a, "cards_reviewed"),
        })
        .collect()
}

/// Parses `YYYY-MM-DDTHH:MM:SS` with an optional fraction and a `Z` or `±HH:MM` offset.
pub fn parse_iso(s: &str) -> Option<i64> {
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, se) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let rest = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match rest {
        "" | "Z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let hh = rest.get(1..3)?.parse::<i64>().ok()?;
            let mm = rest.get(4..6)?.parse::<i64>().ok()?;
            sign * (hh * 3600 + mm * 60)
        }
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset)
}

/// The local clock `HH:MM:SS` of ISO time `s` at UTC offset `offset` seconds. None when `s` is not an ISO time.
/// Every human-facing clock goes through this and `claude::hms`, so the screen and `--plain` agree.
pub fn clock_of(s: &str, offset: i64) -> Option<String> {
    parse_iso(s).map(|t| crate::claude::hms(Some(t), offset))
}

/// `YYYY-MM-DD HH:MM` of epoch `t` in the local clock at UTC offset `offset` seconds.
pub fn local_stamp(t: i64, offset: i64) -> String {
    let iso = iso_utc(t + offset);
    format!("{} {}", &iso[..10], &iso[11..16])
}

/// The UTC time of epoch `t` as `YYYY-MM-DDTHH:MM:SSZ`, the form `parse_iso` reads (demo mode writes it).
pub fn iso_utc(t: i64) -> String {
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let secs = t.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Days since 1970-01-01 (Howard Hinnant's civil-date algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The Flow header's health: the flow file's `health` when it is at least as bad as the metrics overall, else
/// the metrics overall with the cause of its first metric in that state. Returns (state word, cause).
pub fn worst_health(file: Option<&(String, String)>, m: &Metrics) -> (String, String) {
    let worst = m.overall;
    if let Some((s, c)) = file {
        let known = State::parse(s);
        if known != State::Unknown && known.severity() >= worst.severity() {
            return (s.clone(), c.clone());
        }
    }
    let cause = m
        .metrics
        .iter()
        .find(|x| x.state == worst)
        .or_else(|| m.metrics.iter().find(|x| x.state != State::Green))
        .map(|x| format!("{} {}", x.name.replace('_', " "), x.value.map_or(String::new(), |v| v.to_string())))
        .unwrap_or_default();
    (worst.word().to_string(), cause.trim().to_string())
}

pub fn parse(input: &str) -> Result<Metrics, String> {
    let root: Value = serde_json::from_str(input).map_err(|e| format!("not valid JSON ({e})"))?;
    if !root.is_object() {
        return Err("the top level is not a JSON object".to_string());
    }
    let health = root.get("health").ok_or_else(|| "no health section".to_string())?;
    let overall = text(health, "overall").ok_or_else(|| "health.overall is missing".to_string())?;
    let thresholds: BTreeMap<String, Limit> =
        object(root.get("thresholds")).filter_map(|(name, v)| parse_limit(v).map(|l| (name.clone(), l))).collect();
    let metrics: Vec<Metric> = object(health.get("metrics"))
        .map(|(name, m)| {
            let value = num(m, "value");
            let mut state = State::parse(m.get("state").and_then(Value::as_str).unwrap_or(""));
            if let (Some(l), Some(v)) = (thresholds.get(name), value) {
                state = l.state(v);
            } else if let ("pass_at_1", Some(v)) = (name.as_str(), value) {
                state = pass_at_1_state(v);
            }
            Metric { name: name.clone(), value, state }
        })
        .collect();
    let mut cards = Vec::new();
    for c in root.get("cards").and_then(Value::as_array).into_iter().flatten() {
        let id = text(c, "card").ok_or_else(|| "a card has no id".to_string())?;
        cards.push(Card {
            id,
            code: text(c, "code"),
            title: text(c, "title"),
            done: c.get("done").and_then(Value::as_bool).unwrap_or(false),
            acked: c.get("acked").and_then(Value::as_bool).unwrap_or(false),
            tracked: c.get("tracked").and_then(Value::as_bool).unwrap_or(false),
            tries: uint(c, "tries").unwrap_or(0),
            verdicts: strings(c, "verdicts"),
            first_pass: text(c, "first_pass"),
            done_without_ack: c.get("done_without_ack").and_then(Value::as_bool),
            closed_by_override: c.get("closed_by_override").and_then(Value::as_bool),
            closed_at: text(c, "closed_at").filter(|s| valid_iso(s)),
            escalations: uint(c, "escalations").unwrap_or(0),
            executor: text(c, "executor"),
            reviewers: strings(c, "reviewers"),
            tokens_in: uint(c, "tokens_in"),
            tokens_out: uint(c, "tokens_out"),
            cost_usd: num(c, "cost_usd"),
            total_tokens: uint(c, "total_tokens"),
            tokens_per_run: num(c, "tokens_per_run"),
            peak_prompt_tokens: uint(c, "peak_prompt_tokens"),
            heavy: c.get("heavy").and_then(Value::as_bool),
        });
    }
    // Overall is the worst of the file's value and every metric state, so a red metric is never hidden.
    // An unknown word ranks below green: it never raises the overall state above green.
    let mut overall_state = match State::parse(&overall) {
        State::Unknown => State::Green,
        known => known,
    };
    for m in &metrics {
        if m.state.severity() > overall_state.severity() {
            overall_state = m.state;
        }
    }
    let causes_obj = root.get("causes");
    let causes = ["executor", "orchestrator", "spec", "unknown"]
        .into_iter()
        .map(|k| (k, causes_obj.and_then(|c| uint(c, k))))
        .collect();
    let notes = strings(&root, "notes");
    Ok(Metrics {
        generated: text(&root, "generated").or_else(|| text(health, "generated")).unwrap_or_default(),
        generated_epoch: text(&root, "generated").and_then(|g| parse_iso(&g)),
        stale_after_hours: uint(&root, "stale_after_hours").filter(|h| *h > 0).map_or(STALE_AFTER_HOURS, |h| h as i64),
        scope: text(&root, "scope"),
        overall: overall_state,
        metrics,
        thresholds,
        system: root.get("system").cloned().unwrap_or(Value::Null),
        cards,
        executors: actors(root.get("executors")),
        reviewers: actors(root.get("reviewers")),
        profiles: object(root.get("profiles"))
            .map(|(name, p)| {
                let profile =
                    Profile { role: text(p, "role"), configured: text(p, "configured"), seen: text(p, "seen") };
                (name.clone(), profile)
            })
            .collect(),
        causes,
        notes,
        areas: root.get("areas").cloned(),
        context: root.get("context").cloned(),
        models: object(root.get("models"))
            .map(|(name, m)| ModelRow {
                name: name.clone(),
                runs: uint(m, "runs"),
                cards: uint(m, "cards"),
                profiles: strings(m, "profiles"),
                tokens_in: uint(m, "tokens_in"),
                tokens_out: uint(m, "tokens_out"),
                fresh_in: uint(m, "fresh_in"),
                cache_write: uint(m, "cache_write"),
                cache_read: uint(m, "cache_read"),
                cache_hit: num(m, "cache_hit"),
                tokens_per_run: num(m, "tokens_per_run"),
                context_window: uint(m, "context_window"),
                est_cost_usd: num(m, "est_cost_usd"),
                last_seen: text(m, "last_seen"),
                flags: strings(m, "flags"),
            })
            .collect(),
        durations: root.get("durations").filter(|d| d.is_object()).map(durations_of),
        sessions: Vec::new(),
        rate_limits: BTreeMap::new(),
    })
}

fn durations_of(d: &Value) -> Durations {
    let stats = |v: &Value| DurStats {
        n: uint(v, "n"),
        shortest: num(v, "shortest"),
        avg_short_10: num(v, "avg_short_10"),
        average: num(v, "average"),
        avg_long_10: num(v, "avg_long_10"),
        longest: num(v, "longest"),
    };
    Durations {
        cards: d.get("cards").map(stats),
        profiles: object(d.get("profiles")).map(|(k, v)| (k.clone(), stats(v))).collect(),
    }
}

/// Default `stale_after_hours`: a source whose newest record is older than this is `stale`.
pub const STALE_AFTER_HOURS: i64 = 24;

/// A card done without an ack, or closed by an override. The per-card ack flag wins when the file has it.
pub fn is_unconfirmed(c: &Card) -> bool {
    c.closed_by_override == Some(true) || c.done_without_ack.unwrap_or(c.done && !c.acked)
}

/// True only for an ISO 8601 date-time: `YYYY-MM-DDTHH:MM:SS`, an optional fraction, then `Z` or `+HH:MM` / `-HH:MM`.
/// Any other byte (a control byte included) makes it false, so a bad close time is shown as no date.
pub fn valid_iso(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let shape = digits(0..4)
        && b.get(4) == Some(&b'-')
        && digits(5..7)
        && b.get(7) == Some(&b'-')
        && digits(8..10)
        && b.get(10) == Some(&b'T')
        && digits(11..13)
        && b.get(13) == Some(&b':')
        && digits(14..16)
        && b.get(16) == Some(&b':')
        && digits(17..19);
    if !shape {
        return false;
    }
    let n = |a: usize, z: usize| s[a..z].parse::<u32>().unwrap_or(99);
    let ranges = (1..=12).contains(&n(5, 7))
        && (1..=31).contains(&n(8, 10))
        && n(11, 13) <= 23
        && n(14, 16) <= 59
        && n(17, 19) <= 60;
    let mut rest = &b[19..];
    if rest.first() == Some(&b'.') {
        let frac = rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if frac == 0 {
            return false;
        }
        rest = &rest[1 + frac..];
    }
    let zone = match rest {
        [b'Z'] => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => [h1, h2, m1, m2].iter().all(|c| c.is_ascii_digit()),
        _ => false,
    };
    ranges && zone && parse_iso(s).is_some()
}

/// Metrics with no data: the base for `--claude-code` without a metrics file.
pub fn empty() -> Metrics {
    parse(r#"{"health":{"overall":"unknown"}}"#).expect("a fixed valid document")
}

pub fn default_file() -> PathBuf {
    let live = PathBuf::from("runs/loop/metrics/latest-live.json");
    if live.is_file() {
        live
    } else {
        PathBuf::from("runs/loop/metrics/latest.json")
    }
}

/// Reads and parses a metrics file. Errors are one line that names the path and the fix.
pub fn load(path: &Path) -> Result<Metrics, String> {
    const FIX: &str = "Fix: write this file, or try loopview --demo. Schema: https://github.com/khmoiz/loopview/blob/main/docs/schema/metrics.schema.json";
    let shown = path.display();
    let body = std::fs::read_to_string(path).map_err(|e| {
        let reason = match e.kind() {
            std::io::ErrorKind::NotFound => "no such file".to_string(),
            _ => e.to_string(),
        };
        format!("cannot read {shown}: {reason}. {FIX}")
    })?;
    parse(&body).map_err(|e| format!("{shown} is not a metrics file: {e}. {FIX}"))
}

impl Metrics {
    /// The one count of done cards with no ack. Health and Failures both read it, so they agree.
    pub fn done_without_ack(&self) -> Option<f64> {
        self.metrics.iter().find(|m| m.name == "done_without_ack").and_then(|m| m.value)
    }

    /// The limit line of a metric: its `thresholds` good value when it has one, else the built-in limit. The bar
    /// tick, its label and the pass@1 trend colour all read this one value.
    pub fn limit(&self, name: &str) -> Option<f64> {
        match self.thresholds.get(name) {
            Some(l) => Some(l.good),
            None => built_in_limit(name),
        }
    }

    /// The Threshold text of a metric: its `thresholds` entry when it has one, else the built-in text.
    pub fn threshold_text(&self, name: &str) -> String {
        match self.thresholds.get(name) {
            Some(l) => l.text(),
            None => threshold(name).to_string(),
        }
    }

    pub fn ranked_metrics(&self) -> Vec<&Metric> {
        let mut v: Vec<&Metric> = self.metrics.iter().collect();
        v.sort_by(|a, b| (a.state.rank(), &a.name).cmp(&(b.state.rank(), &b.name)));
        v
    }

    /// Whole hours since the file was generated. None when the time is not in the file.
    pub fn age_hours(&self, now: i64) -> Option<i64> {
        self.generated_epoch.map(|g| (now - g).max(0) / 3600)
    }

    /// Cards done without an ack (per card when the file has it, else done and not acked). Kept out of fresh rates.
    pub fn unconfirmed(&self) -> Vec<&Card> {
        self.cards.iter().filter(|c| is_unconfirmed(c)).collect()
    }

    /// Date (first 10 chars of closed_at) of the oldest unconfirmed card. None when no such card has a date.
    pub fn oldest_unconfirmed(&self) -> Option<String> {
        self.unconfirmed().iter().filter_map(|c| c.closed_at.as_deref()).min().map(|s| s.chars().take(10).collect())
    }

    /// Epoch of the newest record: the newest card closed_at, else the file's generated time.
    pub fn newest_record_epoch(&self) -> Option<i64> {
        self.cards.iter().filter_map(|c| c.closed_at.as_deref().and_then(parse_iso)).max().or(self.generated_epoch)
    }

    /// Whole hours since the newest record. None when no time is known.
    pub fn newest_age_hours(&self, now: i64) -> Option<i64> {
        self.newest_record_epoch().map(|e| (now - e).max(0) / 3600)
    }

    /// True when the newest record is older than `stale_after_hours`.
    pub fn is_stale(&self, now: i64) -> bool {
        self.newest_record_epoch().is_some_and(|e| now - e > self.stale_after_hours * 3600)
    }

    pub fn sys_f64(&self, key: &str) -> Option<f64> {
        num(&self.system, key)
    }

    pub fn sys_u64(&self, key: &str) -> Option<u64> {
        uint(&self.system, key)
    }

    /// One area section, e.g. `fill`. None when the section is missing (show "no data").
    pub fn area(&self, name: &str) -> Option<&Value> {
        self.areas.as_ref()?.get(name)
    }

    /// One total group (`per_card`, `per_job`). None when the section is missing.
    pub fn context_total(&self, key: &str) -> Option<Group> {
        let g = self.context.as_ref()?.get(key)?;
        Some(group_of(key, g))
    }

    /// Rows of a `context` group map (`per_role`, `per_model`, `per_step`), sorted by name.
    pub fn context_groups(&self, key: &str) -> Vec<Group> {
        let Some(map) = self.context.as_ref().and_then(|c| c.get(key)) else {
            return Vec::new();
        };
        let mut out: Vec<Group> = object(Some(map)).map(|(name, g)| group_of(name, g)).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// `per_try` keyed by try number, in numeric order: (try, mean tokens in).
    pub fn per_try(&self) -> Vec<(u64, f64)> {
        let mut out: Vec<(u64, f64)> = self
            .context_groups("per_try")
            .into_iter()
            .filter_map(|g| Some((g.name.parse().ok()?, g.tokens_in_mean?)))
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out
    }

    /// `top_cards` or `top_jobs`: (id, tokens in, tokens out). Null tokens stay None.
    pub fn top_rows(&self, key: &str) -> Vec<(String, Option<u64>, Option<u64>)> {
        let rows = self.context.as_ref().and_then(|c| c.get(key)).and_then(Value::as_array);
        rows.into_iter()
            .flatten()
            .filter_map(|r| Some((text(r, "id")?, uint(r, "tokens_in"), uint(r, "tokens_out"))))
            .collect()
    }

    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// The model a card ran on, through its executor's profile (as seen, else configured). None when either is missing.
    pub fn card_model(&self, c: &Card) -> Option<String> {
        c.executor.as_ref().and_then(|e| self.profiles.get(e)).and_then(|p| p.seen.clone().or(p.configured.clone()))
    }

    /// A model's context window. None when the model or its field is missing, or the window is 0.
    pub fn window_of(&self, model: &str) -> Option<u64> {
        self.models.iter().find(|m| m.name == model)?.context_window.filter(|w| *w > 0)
    }

    /// Largest peak prompt tokens over the model's cards, else over its transcript sessions (the metrics file
    /// wins on a conflict). None when neither has a value.
    pub fn model_peak(&self, model: &str) -> Option<u64> {
        self.cards
            .iter()
            .filter(|c| self.card_model(c).as_deref() == Some(model))
            .filter_map(|c| c.peak_prompt_tokens)
            .max()
            .or_else(|| {
                self.sessions
                    .iter()
                    .filter(|s| s.model.as_deref() == Some(model))
                    .filter_map(|s| s.peak_prompt_tokens)
                    .max()
            })
    }

    /// Fill of a model: its peak prompt tokens over its window. Not capped: above 1.0 means the exporter is wrong.
    pub fn model_fill(&self, model: &str) -> Option<f64> {
        Some(self.model_peak(model)? as f64 / self.window_of(model)? as f64)
    }

    /// The cards with the highest fill, highest first, ties by name: (name, model, peak, fill).
    pub fn top_fill(&self, n: usize) -> Vec<(String, String, u64, f64)> {
        let mut out: Vec<(String, String, u64, f64)> = self
            .cards
            .iter()
            .filter_map(|c| {
                let model = self.card_model(c)?;
                let peak = c.peak_prompt_tokens?;
                let fill = peak as f64 / self.window_of(&model)? as f64;
                Some((c.code.clone().unwrap_or_else(|| c.id.clone()), model, peak, fill))
            })
            .collect();
        out.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        out.truncate(n);
        out
    }

    /// The name for a card or job id: "LOOP-28 loop guard: ..." or "Company · Role". Unknown ids stay as they are.
    pub fn name(&self, id: &str) -> String {
        if let Some(c) = self.card(id) {
            return match (c.code.as_deref(), c.title.as_deref()) {
                (Some(code), Some(title)) if !title.is_empty() => format!("{code} {title}"),
                (Some(code), _) => code.to_string(),
                _ => id.to_string(),
            };
        }
        let job = self
            .context
            .as_ref()
            .and_then(|c| c.get("top_jobs"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|r| r.get("id").and_then(Value::as_str) == Some(id));
        match (job.and_then(|r| text(r, "company")), job.and_then(|r| text(r, "role"))) {
            (Some(company), Some(role)) => format!("{company} · {role}"),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => id.to_string(),
        }
    }
}

/// runs/loop/live/queue.json, read only (see demo/queue.json). A missing field stays empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    pub generated: String,
    /// Role queues in file order: (role, depth, oldest minutes, in flight).
    pub roles: Vec<(String, u64, Option<f64>, u64)>,
    /// Dead-letter ladder counts in ladder order: base, higher, top, advisor.
    pub tiers: Vec<(String, u64)>,
    pub cards: Vec<QueueCard>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueCard {
    pub id: String,
    pub code: Option<String>,
    pub title: String,
    pub queue: String,
    pub state: String,
    pub group: String,
    pub age_min: Option<f64>,
    pub why: String,
}

impl Queue {
    /// Open cards in one group (`owner`, `running`, `ready`).
    pub fn in_group(&self, group: &str) -> usize {
        self.cards.iter().filter(|c| c.group == group).count()
    }

    /// Open cards in none of the owner, running and ready groups (waiting on a reviewer or a parent, blocked).
    pub fn other(&self) -> usize {
        self.cards.len() - self.in_group("owner") - self.in_group("running") - self.in_group("ready")
    }
}

pub fn parse_queue(input: &str) -> Result<Queue, String> {
    let root: Value = serde_json::from_str(input).map_err(|e| format!("not valid JSON ({e})"))?;
    if !root.is_object() {
        return Err("the top level is not a JSON object".to_string());
    }
    let roles = root.get("queues").and_then(Value::as_object).into_iter().flatten().map(|(k, v)| {
        (k.clone(), uint(v, "depth").unwrap_or(0), num(v, "oldest_min"), uint(v, "running").unwrap_or(0))
    });
    let tiers = ["base", "higher", "top", "advisor"]
        .iter()
        .map(|k| (k.to_string(), root.get("tiers").and_then(|t| uint(t, k)).unwrap_or(0)));
    let cards = root.get("cards").and_then(Value::as_array).into_iter().flatten().map(|c| QueueCard {
        id: text(c, "id").unwrap_or_default(),
        code: text(c, "code"),
        title: text(c, "title").unwrap_or_default(),
        queue: text(c, "queue").unwrap_or_default(),
        state: text(c, "state").unwrap_or_default(),
        group: text(c, "group").unwrap_or_default(),
        age_min: num(c, "age_min"),
        why: text(c, "why").unwrap_or_default(),
    });
    Ok(Queue {
        generated: text(&root, "generated").unwrap_or_default(),
        roles: roles.collect(),
        tiers: tiers.collect(),
        cards: cards.collect(),
    })
}

/// A missing file gives "queue data missing"; the screen shows it and does not crash.
pub fn load_queue(path: &Path) -> Result<Queue, String> {
    let body = std::fs::read_to_string(path).map_err(|_| format!("queue data missing: {}", path.display()))?;
    parse_queue(&body).map_err(|e| format!("queue data unreadable: {e}"))
}

/// One file for the whole loop, not one per board.
pub fn queue_file() -> PathBuf {
    PathBuf::from("runs/loop/live/queue.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_day_zero_is_the_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 3, 1) - days_from_civil(1970, 2, 28), 1);
    }

    #[test]
    fn iso_utc_round_trips_through_parse_iso() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        for t in [1_764_590_400, 951_782_400 + 86_399, 1_700_000_123] {
            assert_eq!(parse_iso(&iso_utc(t)), Some(t));
        }
    }

    #[test]
    fn durations_are_read_when_present_and_none_when_absent() {
        let base = r#""health": {"overall": "green", "metrics": {}}"#;
        let with = format!(
            r#"{{{base}, "durations": {{"cards": {{"n": 10, "shortest": 1.0, "avg_short_10": 1.0, "average": 5.5, "avg_long_10": 10.0, "longest": 10.0}}, "profiles": {{"worker-haiku": {{"n": 4, "shortest": 2.0, "avg_short_10": 2.0, "average": 3.5, "avg_long_10": 5.0, "longest": 5.0}}}}}}}}"#
        );
        let m = parse(&with).expect("parses with durations");
        let d = m.durations.expect("durations read");
        let cards = d.cards.expect("cards row");
        assert_eq!(cards.n, Some(10));
        assert_eq!(cards.average, Some(5.5));
        assert_eq!(cards.longest, Some(10.0));
        let h = &d.profiles["worker-haiku"];
        assert_eq!((h.n, h.avg_long_10), (Some(4), Some(5.0)));

        let old = format!("{{{base}}}");
        let m = parse(&old).expect("an old file without durations still parses");
        assert_eq!(m.durations, None);
    }

    #[test]
    fn a_profile_with_no_items_is_not_listed() {
        let input = r#"{"health": {"overall": "green", "metrics": {}}, "durations": {"profiles": {}}}"#;
        let d = parse(input).unwrap().durations.unwrap();
        assert!(d.cards.is_none() && d.profiles.is_empty());
    }

    #[test]
    fn worker_takes_its_own_column_when_the_list_names_worker() {
        let stages: Vec<String> = ["queued", "plan", "worker", "executor", "done"].map(String::from).to_vec();
        assert_eq!(stage_index(&stages, "worker"), Some(2));
    }

    #[test]
    fn worker_has_no_column_when_the_list_has_no_worker() {
        let stages: Vec<String> = ["queued", "plan", "executor", "done"].map(String::from).to_vec();
        assert_eq!(stage_index(&stages, "worker"), None);
    }

    #[test]
    fn format_zero_is_read_as_one() {
        let f = parse_flow(r#"{"board": "b", "format": 0, "cards": []}"#).unwrap();
        assert_eq!(f.format, 1);
    }
}
