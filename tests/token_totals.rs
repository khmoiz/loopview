//! Per-session token totals on synthetic fixtures: split response, sidechain, partial last line, compacted
//! transcript, Codex cached input. Each case is its own folder under tests/fixtures/token_totals/.
//!
//! Cache read and cache write are not kept apart on `Session` (Claude folds both into `tokens_in`, Codex
//! folds cached input into `input_tokens`). The asserts therefore check the fresh part plus cache read plus
//! cache write against `tokens_in`, and the fixture values are chosen so a missing cache part fails the test.
use std::path::Path;

use loopview::claude::{self, Session};
use loopview::codex;

const ROOT: &str = "tests/fixtures/token_totals";

fn session<'a>(all: &'a [Session], tail: &str) -> &'a Session {
    all.iter().find(|s| s.id.ends_with(tail)).expect("session in fixture")
}

#[test]
fn split_response_with_one_request_id_counts_once_with_max_per_field() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_split")));
    let s = session(&i.sessions, "split-0001");
    assert_eq!(s.turns, 2, "req_a is split over three records and counts once");
    // req_a: input 3, cache read 1000, cache write 50, output max(1, 4, 9) = 9.
    // req_b: input 4, cache read 1100, cache write 0, output 3.
    let (fresh, cache_read, cache_write) = (3 + 4, 1000 + 1100, 50);
    assert_eq!(s.tokens_in, fresh + cache_read + cache_write);
    assert_eq!(s.tokens_in, 2157);
    assert_eq!(s.tokens_out, 9 + 3);
    assert_eq!(s.peak_prompt_tokens, 1104, "peak is the largest request: req_b (req_a is 1053)");
}

#[test]
fn sidechain_request_shared_with_parent_counts_once_in_the_parent() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_sidechain")));
    let parent = session(&i.sessions, "side-0001");
    assert!(parent.parent_id.is_none());
    // Parent: req_p1 (10 + 200 + 0 = 210, out 5) and req_p2 (11, out 2).
    assert_eq!((parent.turns, parent.tokens_in, parent.tokens_out), (2, 221, 7));

    let child = session(&i.sessions, "side-c1");
    assert_eq!(child.parent_id.as_deref(), Some("side-0001"));
    // Child: req_c1 (7 + 300 + 20 = 327, out 6). req_p1 is also in the parent, so it is left out here.
    assert_eq!((child.turns, child.tokens_in, child.tokens_out), (1, 327, 6));
}

#[test]
fn partial_last_line_is_malformed_and_adds_nothing() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_partial")));
    assert_eq!((i.files, i.malformed), (1, 1));
    let s = session(&i.sessions, "partial-0001");
    // req_x (5 + 40 + 2 = 47, out 3) and req_y (6, out 2). The cut-off req_z is not counted.
    assert_eq!(s.turns, 2);
    assert_eq!(s.tokens_in, (5 + 40 + 2) + 6);
    assert_eq!(s.tokens_out, 3 + 2);
}

#[test]
fn compacted_transcript_sums_every_request_across_the_boundary() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_compacted")));
    let s = session(&i.sessions, "compact-0001");
    // Before the boundary: req_1 (100 + 0 + 500), req_2 (1 + 600 + 0). After: req_3 (2 + 80 + 900).
    assert_eq!(s.turns, 3);
    let (fresh, cache_read, cache_write) = (100 + 1 + 2, 600 + 80, 500 + 900);
    assert_eq!(s.tokens_in, fresh + cache_read + cache_write);
    assert_eq!(s.tokens_in, 2183);
    assert_eq!(s.tokens_out, 20 + 30 + 40);
    assert_eq!(s.peak_prompt_tokens, 982);
}

#[test]
fn codex_cached_input_is_not_added_and_a_repeated_response_counts_once() {
    let i = codex::read_dir(Path::new(&format!("{ROOT}/codex_cached")));
    let s = session(&i.sessions, "tt-0001");
    // input_tokens already holds cached input: cached 800 + 1400 is inside 1000 + 1500, not added again.
    // resp_1 is repeated, and the token_count events carry cumulative totals: none of them count.
    assert_eq!(s.turns, 2);
    let (fresh, cache_read) = (1000 + 1500, 800 + 1400);
    assert_eq!(s.tokens_in, fresh, "cached input is inside input_tokens, so cache read adds nothing");
    assert_eq!(cache_read, 2200);
    assert_eq!(s.tokens_out, 50 + 30);
    assert_eq!(s.peak_prompt_tokens, 1500);
}
