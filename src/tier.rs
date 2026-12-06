//! `--tier summary|detail` on `--json` and `--mcp`. Detail is the full session row. Summary keeps the fields an agent
//! needs to triage: id, source, health, age and token totals. Set at start like `--scope`; no tool argument changes it.
//! Summary never adds text fields (title, cwd stay out).
use serde_json::{json, Value};

use crate::claude::{Session, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tier {
    /// The fields of one session in a short row. The default for a human at the terminal is Detail.
    Summary,
    #[default]
    Detail,
}

/// `--tier` value: `summary` or `detail`.
pub fn parse(text: &str) -> Result<Tier, String> {
    match text {
        "summary" => Ok(Tier::Summary),
        "detail" => Ok(Tier::Detail),
        _ => Err(format!("invalid --tier '{text}': use summary or detail")),
    }
}

/// One summary row. `age` is seconds since the last record, or null when there is none. `end_reason` and `pinned`
/// appear only when the session has them.
pub fn summary(s: &Session, pinned: bool, now: i64) -> Value {
    let source = match s.source {
        Source::Claude => "claude_code",
        Source::Codex => "codex",
        Source::Hermes => "hermes",
    };
    let mut row = json!({
        "id": s.id,
        "source": source,
        "health": s.health,
        "age": s.last_record.map(|t| (now - t).max(0)),
        "input_tokens": s.input_tokens,
        "output_tokens": s.output_tokens,
        "errors": s.tool_errors,
    });
    if let Some(reason) = s.end_reason {
        row["end_reason"] = json!(reason);
    }
    if pinned {
        row["pinned"] = json!(true);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_takes_the_two_names_only() {
        assert_eq!(parse("summary"), Ok(Tier::Summary));
        assert_eq!(parse("detail"), Ok(Tier::Detail));
        assert!(parse("full").is_err());
    }

    #[test]
    fn summary_has_the_pinned_key_list_and_no_text() {
        let s = Session { id: "a".into(), last_record: Some(90), tool_errors: 2, ..Default::default() };
        let row = summary(&s, false, 100);
        let mut keys: Vec<&str> = row.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["age", "errors", "health", "id", "input_tokens", "output_tokens", "source"]);
        assert_eq!(row["age"], 10);
    }

    #[test]
    fn age_is_null_without_a_record_and_end_reason_shows_only_when_set() {
        let s = Session { id: "a".into(), end_reason: Some("closed"), ..Default::default() };
        let row = summary(&s, true, 100);
        assert!(row["age"].is_null());
        assert_eq!(row["end_reason"], "closed");
        assert_eq!(row["pinned"], true);
    }
}
