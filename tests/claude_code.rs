//! Claude Code transcript ingest on synthetic fixtures (one per format version, one with malformed lines).
use std::path::Path;

use loopview::claude::{self, Session};
use loopview::data;

const DIR: &str = "tests/fixtures/claude_code";

fn session<'a>(all: &'a [Session], tail: &str) -> &'a Session {
    all.iter().find(|s| s.id.ends_with(tail)).expect("session in fixture")
}

#[test]
fn old_format_counts_turns_tools_errors_and_peak() {
    let i = claude::read_dir(Path::new(DIR));
    let s = session(&i.sessions, "000000000319");
    assert_eq!(s.model.as_deref(), Some("model-a"));
    assert_eq!((s.turns, s.tool_calls, s.tool_errors), (2, 2, Some(1)));
    // max(10+100+20, 5+200+10)
    assert_eq!(s.peak_prompt_tokens, Some(215));
    assert_eq!((s.tokens_in, s.tokens_out), (345, 12));
    assert_eq!(s.tools.get("Read"), Some(&1));
    assert_eq!(s.tools.get("Bash"), Some(&1));
}

#[test]
fn new_format_counts_a_split_response_once_and_skips_synthetic() {
    let i = claude::read_dir(Path::new(DIR));
    let s = session(&i.sessions, "000000000334");
    assert_eq!(s.model.as_deref(), Some("model-b"));
    // req_9 is split over three records; <synthetic> is skipped.
    assert_eq!(s.turns, 2);
    assert_eq!((s.tool_calls, s.tool_errors), (2, Some(1)));
    assert_eq!(s.tokens_in, (3 + 1000 + 50) + (4 + 1100));
    assert_eq!(s.tokens_out, 9 + 3);
    assert_eq!(s.peak_prompt_tokens, Some(1104));
}

#[test]
fn malformed_lines_are_skipped_and_counted() {
    let i = claude::read_dir(Path::new(DIR));
    assert_eq!((i.files, i.sessions.len(), i.malformed), (4, 4, 2));
    let s = session(&i.sessions, "0000000000ba");
    assert_eq!((s.turns, s.peak_prompt_tokens), (3, Some(9)));
}

#[test]
fn message_id_keys_a_response_with_no_request_id() {
    // msg_22 has no requestId and is split over two records: one turn, its usage counted once (max, not sum).
    let i = claude::read_dir(Path::new(DIR));
    let s = session(&i.sessions, "0000000000ba");
    assert_eq!(s.tokens_in, (1 + 2 + 3) + (2 + 3 + 4) + 5);
    assert_eq!(s.tokens_out, (4 + 5) + 1);
}

#[test]
fn plain_lists_each_session_on_one_line() {
    let i = claude::read_dir(Path::new(DIR));
    let text = loopview::plain::sessions(&i.sessions);
    assert!(text.starts_with("Agent sessions: 4\n"), "{text}");
    let line = text.lines().find(|l| l.starts_with("c00000ba-")).expect("line for session ba");
    assert_eq!(line, "c00000ba-0000-4000-8000-0000000000ba model-a turns 3 tools 0 errors 0 peak 9 health -");
    assert_eq!(loopview::plain::sessions(&[]), "");
}

#[test]
fn missing_dir_is_no_data() {
    assert_eq!(claude::read_dir(Path::new("tests/fixtures/no_such_dir")), claude::Ingest::default());
}

#[test]
fn session_peak_feeds_fill_and_the_metrics_file_wins() {
    let doc = |peak: &str| {
        format!(
            r#"{{"health":{{"overall":"green"}},"profiles":{{"w":{{"seen":"model-b"}}}},
"cards":[{{"card":"c1","executor":"w"{peak}}}],"models":{{"model-b":{{"context_window":2000}}}}}}"#
        )
    };
    let sessions = claude::read_dir(Path::new(DIR)).sessions;
    let mut m = data::parse(&doc("")).unwrap();
    m.sessions = sessions.clone();
    assert_eq!(m.model_peak("model-b"), Some(1104));
    assert_eq!(m.model_fill("model-b"), Some(0.552));
    let mut m = data::parse(&doc(r#","peak_prompt_tokens":500"#)).unwrap();
    m.sessions = sessions;
    assert_eq!(m.model_peak("model-b"), Some(500));
}

#[test]
fn sessions_are_newest_first() {
    let i = claude::read_dir(Path::new(DIR));
    assert!(i.sessions[0].id.ends_with("000000000001"));
    assert!(i.sessions.windows(2).all(|w| w[0].last_record >= w[1].last_record || w[1].last_record.is_none()));
}

/// A response split over records with one requestId gives one request row, with its tools and token sums.
#[test]
fn split_response_is_one_request_row() {
    let i = claude::read_dir(Path::new(DIR));
    let s = session(&i.sessions, "000000000334");
    assert_eq!(s.requests.len() as u64, s.turns);
    let r = &s.requests[0];
    assert_eq!((r.prompt, r.output), (1053, 9));
    let tools: Vec<&str> = r.tools.iter().map(|t| &**t).collect();
    assert_eq!(tools, ["Read", "Grep"]);
}

#[test]
fn plain_lists_requests_one_line_each_under_a_header() {
    let i = claude::read_dir(Path::new(DIR));
    let text = loopview::plain::requests(&i.sessions, 0, "UTC", None).unwrap();
    let mut lines = text.lines();
    assert!(
        lines.next().unwrap().starts_with("Requests of the newest 4 sessions, times in UTC: session time"),
        "{text}"
    );
    let want: u64 = i.sessions.iter().map(|s| s.turns).sum();
    assert_eq!(lines.clone().count() as u64, want, "{text}");
    assert!(lines.all(|l| l.split(' ').count() == 7), "{text}");
    assert!(text.contains("b0000334 10:00:00 model-b 1053 9 err Read,Grep\n"), "{text}");
    assert_eq!(loopview::plain::requests(&[], 0, "UTC", None).unwrap(), "");
}

/// The provider comes from the model prefix: a `claude-` model gives anthropic, and a model with no known prefix stays None.
#[test]
fn provider_comes_from_the_claude_model_prefix_only() {
    let i = claude::read_dir(Path::new("tests/fixtures/claude_code"));
    let with_claude =
        i.sessions.iter().find(|s| s.model.as_deref() == Some("claude-sonnet-4-5")).expect("claude model");
    assert_eq!(with_claude.provider.as_deref(), Some("anthropic"));
    let unknown = i.sessions.iter().find(|s| s.model.as_deref() == Some("model-a")).expect("unknown model");
    assert_eq!(unknown.provider, None, "a non-Claude model must stay null");
}
