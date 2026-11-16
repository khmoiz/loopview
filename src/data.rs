//! Reads the metrics file that `python3 -m loop metrics` writes. Read only; never writes.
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

    /// Lower ranks first. Unknown ranks as amber (loop/README.md).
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
    pub escalations: u64,
    pub executor: Option<String>,
    pub reviewers: Vec<String>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub cost_usd: Option<f64>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    pub generated: String,
    pub generated_epoch: Option<i64>,
    /// "live" or "all" (metrics.py); None for files written before the scope existed.
    pub scope: Option<String>,
    pub overall: State,
    pub metrics: Vec<Metric>,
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
}

/// Threshold text for the Health page (loop/README.md, Health table).
pub fn threshold(name: &str) -> &'static str {
    match name {
        "pass_at_1" => "green 0.6 or more; amber 0.4 or more",
        "escalation_rate" => "green 0.1 or less; amber 0.25 or less",
        "schema_fault_rate" => "green 0.05 or less; amber 0.15 or less",
        "unhooked_actions" => "green 0; amber 5 or less",
        "done_without_ack" => "green 0",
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
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn object(v: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    v.and_then(Value::as_object)
        .into_iter()
        .flat_map(|m| m.iter())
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
    let rest = s
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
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

pub fn parse(input: &str) -> Result<Metrics, String> {
    let root: Value = serde_json::from_str(input).map_err(|e| format!("not valid JSON ({e})"))?;
    if !root.is_object() {
        return Err("the top level is not a JSON object".to_string());
    }
    let health = root
        .get("health")
        .ok_or_else(|| "no health section".to_string())?;
    let overall = text(health, "overall").ok_or_else(|| "health.overall is missing".to_string())?;
    let metrics = object(health.get("metrics"))
        .map(|(name, m)| Metric {
            name: name.clone(),
            value: num(m, "value"),
            state: State::parse(m.get("state").and_then(Value::as_str).unwrap_or("")),
        })
        .collect();
    let mut cards = Vec::new();
    for c in root
        .get("cards")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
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
            escalations: uint(c, "escalations").unwrap_or(0),
            executor: text(c, "executor"),
            reviewers: strings(c, "reviewers"),
            tokens_in: uint(c, "tokens_in"),
            tokens_out: uint(c, "tokens_out"),
            cost_usd: num(c, "cost_usd"),
        });
    }
    let causes_obj = root.get("causes");
    let causes = ["executor", "orchestrator", "spec", "unknown"]
        .into_iter()
        .map(|k| (k, causes_obj.and_then(|c| uint(c, k))))
        .collect();
    let notes = strings(&root, "notes");
    Ok(Metrics {
        generated: text(&root, "generated")
            .or_else(|| text(health, "generated"))
            .unwrap_or_default(),
        generated_epoch: text(&root, "generated").and_then(|g| parse_iso(&g)),
        scope: text(&root, "scope"),
        overall: State::parse(&overall),
        metrics,
        system: root.get("system").cloned().unwrap_or(Value::Null),
        cards,
        executors: actors(root.get("executors")),
        reviewers: actors(root.get("reviewers")),
        profiles: object(root.get("profiles"))
            .map(|(name, p)| {
                let profile = Profile {
                    role: text(p, "role"),
                    configured: text(p, "configured"),
                    seen: text(p, "seen"),
                };
                (name.clone(), profile)
            })
            .collect(),
        causes,
        notes,
        areas: root.get("areas").cloned(),
        context: root.get("context").cloned(),
    })
}

/// The file the viewer reads when --file is not given: the live metrics when they exist, else all-time.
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
    const FIX: &str = "Fix: run python3 -m loop metrics";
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
    pub fn ranked_metrics(&self) -> Vec<&Metric> {
        let mut v: Vec<&Metric> = self.metrics.iter().collect();
        v.sort_by(|a, b| (a.state.rank(), &a.name).cmp(&(b.state.rank(), &b.name)));
        v
    }

    /// Whole hours since the file was generated. None when the time is not in the file.
    pub fn age_hours(&self, now: i64) -> Option<i64> {
        self.generated_epoch.map(|g| (now - g).max(0) / 3600)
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
        let mut out: Vec<Group> = object(Some(map))
            .map(|(name, g)| group_of(name, g))
            .collect();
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
        let rows = self
            .context
            .as_ref()
            .and_then(|c| c.get(key))
            .and_then(Value::as_array);
        rows.into_iter()
            .flatten()
            .filter_map(|r| Some((text(r, "id")?, uint(r, "tokens_in"), uint(r, "tokens_out"))))
            .collect()
    }

    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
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
        match (
            job.and_then(|r| text(r, "company")),
            job.and_then(|r| text(r, "role")),
        ) {
            (Some(company), Some(role)) => format!("{company} · {role}"),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => id.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_day_zero_is_the_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(
            days_from_civil(1970, 3, 1) - days_from_civil(1970, 2, 28),
            1
        );
    }
}
