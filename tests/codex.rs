//! Codex CLI transcript ingest on synthetic fixtures (one per shape: base, subagent, no-git; one malformed line).
use std::path::Path;

use loopview::claude::{self, Session, Source};
use loopview::codex;

const DIR: &str = "tests/fixtures/codex";

fn session<'a>(all: &'a [Session], tail: &str) -> &'a Session {
    all.iter().find(|s| s.id.ends_with(tail)).expect("session in fixture")
}

#[test]
fn parses_sessions_tools_errors_and_skips_the_malformed_line() {
    let i = codex::read_dir(Path::new(DIR));
    assert_eq!((i.files, i.sessions.len(), i.malformed), (3, 3, 1));
    let s = session(&i.sessions, "0001");
    assert_eq!(s.source, Source::Codex);
    assert_eq!(s.model.as_deref(), Some("model-x"));
    assert_eq!(s.cwd.as_deref(), Some("/tmp/proj-a"));
    // resp_1 is repeated and token_count events are ignored: two requests.
    assert_eq!((s.turns, s.tool_calls, s.tool_errors), (2, 3, Some(1)));
    assert_eq!(s.tools.get("shell"), Some(&2));
    assert_eq!(&*s.requests[0].tools, [std::sync::Arc::from("shell"), std::sync::Arc::from("apply_patch")]);
    assert!(s.requests[0].error && !s.requests[1].error);
}

#[test]
fn prompt_is_input_tokens_only() {
    let i = codex::read_dir(Path::new(DIR));
    let s = session(&i.sessions, "0001");
    // Cached input is already inside input_tokens; it is not added again.
    assert_eq!(s.requests.iter().map(|r| r.prompt).collect::<Vec<_>>(), [1000, 1500]);
    assert_eq!((s.peak_prompt_tokens, s.tokens_in, s.tokens_out), (Some(1500), 2500, 50));
}

#[test]
fn subagent_file_keeps_its_own_id_and_no_git_file_reads() {
    let i = codex::read_dir(Path::new(DIR));
    let sub = session(&i.sessions, "0002");
    assert_eq!((sub.model.as_deref(), sub.turns, sub.peak_prompt_tokens), (Some("model-y"), 1, Some(400)));
    assert_eq!(session(&i.sessions, "0003").peak_prompt_tokens, Some(50));
}

#[test]
fn missing_dir_is_no_data() {
    assert_eq!(codex::read_dir(Path::new("tests/fixtures/no_such_dir")), claude::Ingest::default());
}

#[test]
fn plain_lists_both_sources_and_one_codex_session() {
    let mut all = claude::read_dir(Path::new("tests/fixtures/claude_code")).sessions;
    all.extend(codex::read_dir(Path::new(DIR)).sessions);
    let text = loopview::plain::sessions(&all);
    assert!(text.starts_with("Agent sessions: 7 (Claude Code 4, Codex 3)\n"), "{text}");
    assert!(
        text.contains("c0dex001-0000-4000-8000-000000000001 model-x turns 2 tools 3 errors 1 peak 1500 health -\n"),
        "{text}"
    );
    let req = loopview::plain::requests(&all, 0, "UTC", Some("c0dex001-0000-4000-8000-000000000001")).unwrap();
    assert!(req.contains("model-x") && req.contains("1500"), "{req}");
}

#[test]
fn cli_reads_both_sources_together() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--plain", "--codex", DIR, "--claude-code", "tests/fixtures/claude_code"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("Agent sessions: 7 (Claude Code 4, Codex 3)"), "{text}");
    let check =
        std::process::Command::new(env!("CARGO_BIN_EXE_loopview")).args(["--check", "--codex", DIR]).output().unwrap();
    let text = String::from_utf8_lossy(&check.stdout);
    assert!(text.contains("codex: 3 files, 3 sessions, 1 malformed lines skipped"), "{text}");
}

/// A Codex transcript with a `gpt-` model gives openai from the model prefix; an unknown model stays None.
#[test]
fn provider_comes_from_the_gpt_model_prefix_only() {
    let gpt = r#"{"type":"turn_context","payload":{"model":"gpt-5-codex"}}"#;
    let (s, _) = codex::read_file(std::io::Cursor::new(gpt), "gpt");
    assert_eq!(s.model.as_deref(), Some("gpt-5-codex"));
    assert_eq!(s.provider.as_deref(), Some("openai"));
    let (u, _) =
        codex::read_file(std::io::Cursor::new(r#"{"type":"turn_context","payload":{"model":"model-x"}}"#), "unk");
    assert_eq!(u.provider, None);
}
