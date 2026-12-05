//! Synthetic Codex usage-limit stop and Claude Code 429 records (key shapes from local transcripts, fake values).
//! Sources: Codex CLI 0.167.0 (cli_version), Claude Code 2.1.323 (version). Parser only: no new parsing (#225).
use std::path::Path;

use loopview::{claude, codex};

#[test]
fn codex_usage_limit_stop_file_parses_without_error() {
    // Read without error. The parser keeps no session for this file yet (#225 adds the mapping).
    let i = codex::read_dir(Path::new("tests/fixtures/limit_shapes/codex"));
    assert_eq!((i.files, i.malformed), (1, 0));
}

#[test]
fn claude_429_record_file_parses_without_error() {
    // Read without error. The parser keeps no session for this file yet (#225 adds the mapping).
    let i = claude::read_dir(Path::new("tests/fixtures/limit_shapes/claude"));
    assert_eq!((i.files, i.malformed), (1, 0));
}
