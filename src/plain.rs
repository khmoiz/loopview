//! Plain text summary for pipes, --plain and scripts. No colour, no symbols.
use crate::data::{threshold, Metrics};

pub fn summary(m: &Metrics, now: i64) -> String {
    let mut out = format!("Overall health: {}.\n", m.overall.word());
    for metric in m.ranked_metrics() {
        let value = metric
            .value
            .map_or("no data".to_string(), |v| v.to_string());
        out += &format!(
            "{}: {} ({}; threshold {})\n",
            metric.name,
            value,
            metric.state.word(),
            threshold(&metric.name)
        );
    }
    match m.age_hours(now) {
        Some(h) if h > 24 => {
            out += &format!("Data age: {h} h (older than 24 h; run python3 -m loop metrics)\n")
        }
        Some(h) => out += &format!("Data age: {h} h\n"),
        None => out += "Data age: no data\n",
    }
    out
}
