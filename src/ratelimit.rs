//! Codex rate-limit headroom: the newest `rate_limits` snapshot of a source, and how the header shows it.
//! Read only. Keeps percentages, window lengths, reset times and the reached-limit type. Never the account.
use std::collections::BTreeMap;

use serde_json::{json, Value};

/// One limit window: how much of it is used and when it resets.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub used_percent: f64,
    pub window_minutes: u64,
    /// Epoch seconds. None when the snapshot had no reset time.
    pub resets_at: Option<i64>,
}

/// One snapshot of a source's limits. `time` is the epoch of the record that held it.
#[derive(Clone, Debug, PartialEq)]
pub struct RateLimits {
    pub time: i64,
    pub primary: Option<Window>,
    pub secondary: Option<Window>,
    /// The limit that was hit (`rate_limit_reached_type`), or None.
    pub reached: Option<String>,
    pub plan: Option<String>,
}

/// Five hours, in minutes: the short window label `5h`.
pub const FIVE_HOURS: u64 = 300;
/// One week, in minutes: the long window label `wk`.
pub const WEEK: u64 = 10_080;

/// Reads a `rate_limits` object. `time` is the epoch of the record it came from. None when neither window is valid.
pub fn from_payload(v: &Value, time: i64) -> Option<RateLimits> {
    let window = |k: &str| -> Option<Window> {
        let w = v.get(k)?;
        let used_percent = w.get("used_percent")?.as_f64()?;
        let window_minutes = w.get("window_minutes")?.as_u64()?;
        let resets_at = w
            .get("resets_at")
            .and_then(Value::as_i64)
            .or_else(|| w.get("resets_in_seconds").and_then(Value::as_i64).map(|s| time + s));
        Some(Window { used_percent, window_minutes, resets_at })
    };
    let (primary, secondary) = (window("primary"), window("secondary"));
    if primary.is_none() && secondary.is_none() {
        return None;
    }
    let reached = match v.get("rate_limit_reached_type") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => Some("reached".to_string()),
    };
    let plan = v.get("plan_type").and_then(Value::as_str).map(str::to_string);
    Some(RateLimits { time, primary, secondary, reached, plan })
}

/// The `rate_limits` block of the demo file: one object per source, null when the source has none.
/// Each object carries its own `time`.
pub fn demo(root: &Value) -> BTreeMap<String, RateLimits> {
    let Some(obj) = root.get("rate_limits").and_then(Value::as_object) else { return BTreeMap::new() };
    obj.iter()
        .filter_map(|(k, v)| {
            let time = v.get("time").and_then(Value::as_i64)?;
            Some((k.clone(), from_payload(v, time)?))
        })
        .collect()
}

/// The window's label: `5h`, `wk`, or its length in minutes.
pub fn label(minutes: u64) -> String {
    match minutes {
        FIVE_HOURS => "5h".to_string(),
        WEEK => "wk".to_string(),
        m => format!("{m}m"),
    }
}

/// The header pieces, one per window, each with a flag for a reached limit. `full` adds the reset times.
/// The reset clock uses the wall-clock offset of `generated` (the metrics time), so no process starts.
pub fn segments(r: &RateLimits, generated: &str, full: bool) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for w in [&r.primary, &r.secondary].into_iter().flatten() {
        let mut text = format!("{} {:.0}%", label(w.window_minutes), w.used_percent);
        if full {
            if let Some(t) = w.resets_at {
                text.push_str(&format!(" resets {}", reset_text(t, generated, w.window_minutes)));
            }
        }
        let reached = r.reached.is_some();
        out.push((text, reached));
    }
    out
}

/// A short reset time: `HH:MM` for the 5h window, `Mon DD` for longer ones.
fn reset_text(t: i64, generated: &str, minutes: u64) -> String {
    if minutes < 24 * 60 {
        crate::data::clock_at(generated, t).map_or("--:--".to_string(), |c| c[..5].to_string())
    } else {
        let iso = crate::data::iso_utc(t);
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let m: usize = iso[5..7].parse().unwrap_or(1);
        format!("{} {}", month[m.saturating_sub(1).min(11)], &iso[8..10])
    }
}

/// `loopview --json` form of one source's snapshot. Keys match the Codex payload names.
pub fn json_value(r: &RateLimits) -> Value {
    let win = |w: &Option<Window>| {
        w.as_ref().map_or(
            Value::Null,
            |w| json!({"used_percent": w.used_percent, "window_minutes": w.window_minutes, "resets_at": w.resets_at}),
        )
    };
    json!({
        "time": r.time,
        "plan_type": r.plan,
        "rate_limit_reached_type": r.reached,
        "primary": win(&r.primary),
        "secondary": win(&r.secondary),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(reached: Value) -> Value {
        json!({
            "plan_type": "plus",
            "rate_limit_reached_type": reached,
            "primary": {"used_percent": 42.0, "window_minutes": 300, "resets_at": 1_764_862_800},
            "secondary": {"used_percent": 13.0, "window_minutes": 10080, "resets_in_seconds": 3600},
        })
    }

    #[test]
    fn reads_both_windows_and_reset_forms() {
        let r = from_payload(&payload(Value::Null), 1_764_850_000).expect("snapshot");
        assert_eq!(r.primary.as_ref().map(|w| w.resets_at), Some(Some(1_764_862_800)));
        assert_eq!(r.secondary.as_ref().map(|w| w.resets_at), Some(Some(1_764_853_600)));
        assert_eq!(r.plan.as_deref(), Some("plus"));
        assert_eq!(r.reached, None);
    }

    #[test]
    fn reached_type_is_kept_and_flagged() {
        let r = from_payload(&payload(json!("primary")), 1).expect("snapshot");
        assert_eq!(r.reached.as_deref(), Some("primary"));
        let segs = segments(&r, "2026-12-04T14:00:00Z", false);
        assert!(segs.iter().all(|(_, reached)| *reached));
    }

    #[test]
    fn snapshot_without_windows_is_none() {
        assert_eq!(from_payload(&json!({"plan_type": "plus"}), 1), None);
    }

    #[test]
    fn labels_and_segments() {
        assert_eq!(label(FIVE_HOURS), "5h");
        assert_eq!(label(WEEK), "wk");
        assert_eq!(label(60), "60m");
        let r = from_payload(&payload(Value::Null), 1_764_850_000).expect("snapshot");
        let short = segments(&r, "2026-12-04T14:00:00Z", false);
        assert_eq!(short, vec![("5h 42%".to_string(), false), ("wk 13%".to_string(), false)]);
        let full = segments(&r, "2026-12-04T14:00:00Z", true);
        assert_eq!(full[0].0, "5h 42% resets 15:40");
        assert_eq!(full[1].0, "wk 13% resets Dec 04");
    }

    #[test]
    fn demo_block_is_per_source_and_null_stays_out() {
        let root = json!({"rate_limits": {
            "codex": {"time": 500, "primary": {"used_percent": 1.0, "window_minutes": 300, "resets_at": 600}},
            "claude": null
        }});
        let m = demo(&root);
        assert_eq!(m.keys().collect::<Vec<_>>(), vec!["codex"]);
        assert_eq!(m["codex"].time, 500);
    }
}
