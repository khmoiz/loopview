//! Per-session token totals on synthetic fixtures: split response, sidechain, partial last line, compacted
//! transcript, Codex cached input. Each case is its own folder under tests/fixtures/token_totals/.
//!
//! Each session keeps the four kinds apart (`input_tokens` fresh, `cache_read_tokens`, `cache_write_tokens`,
//! `output_tokens`). A kind the source does not report is None. Every case asserts each kind, and that
//! `tokens_in` equals the sum of the three input kinds, with None counted as 0.
use std::path::Path;

use loopview::claude::{self, Session};
use loopview::codex;

const ROOT: &str = "tests/fixtures/token_totals";

fn session<'a>(all: &'a [Session], tail: &str) -> &'a Session {
    all.iter().find(|s| s.id.ends_with(tail)).expect("session in fixture")
}

/// The four kinds of a session: (input, cache read, cache write, output).
fn kinds(s: &Session) -> (Option<u64>, Option<u64>, Option<u64>, Option<u64>) {
    (s.input_tokens, s.cache_read_tokens, s.cache_write_tokens, s.output_tokens)
}

/// The three input kinds summed, None counted as 0. Must equal `tokens_in`.
fn input_sum(s: &Session) -> u64 {
    [s.input_tokens, s.cache_read_tokens, s.cache_write_tokens].iter().map(|k| k.unwrap_or(0)).sum()
}

#[test]
fn split_response_with_one_request_id_counts_once_with_max_per_field() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_split")));
    let s = session(&i.sessions, "split-0001");
    assert_eq!(s.turns, 2, "req_a is split over three records and counts once");
    // req_a: input 3, cache read 1000, cache write 50, output max(1, 4, 9) = 9.
    // req_b: input 4, cache read 1100, cache write 0, output 3.
    assert_eq!(kinds(s), (Some(3 + 4), Some(1000 + 1100), Some(50), Some(9 + 3)));
    assert_eq!(s.tokens_in, 2157);
    assert_eq!(input_sum(s), s.tokens_in);
    assert_eq!(s.tokens_out, 9 + 3);
    assert_eq!(s.peak_prompt_tokens, 1104, "peak is the largest request: req_b (req_a is 1053)");
}

#[test]
fn sidechain_request_shared_with_parent_counts_once_in_the_parent() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_sidechain")));
    let parent = session(&i.sessions, "side-0001");
    assert!(parent.parent_id.is_none());
    // Parent: req_p1 (10, cache read 200, cache write 0, out 5) and req_p2 (11, 0, 0, out 2).
    assert_eq!(kinds(parent), (Some(10 + 11), Some(200), Some(0), Some(5 + 2)));
    assert_eq!((parent.turns, parent.tokens_in, parent.tokens_out), (2, 221, 7));
    assert_eq!(input_sum(parent), parent.tokens_in);

    let child = session(&i.sessions, "side-c1");
    assert_eq!(child.parent_id.as_deref(), Some("side-0001"));
    // Child: req_c1 (7, cache read 300, cache write 20, out 6). req_p1 is also in the parent, so it is left out here.
    assert_eq!(kinds(child), (Some(7), Some(300), Some(20), Some(6)));
    assert_eq!((child.turns, child.tokens_in, child.tokens_out), (1, 327, 6));
    assert_eq!(input_sum(child), child.tokens_in);
}

#[test]
fn partial_last_line_is_malformed_and_adds_nothing() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_partial")));
    assert_eq!((i.files, i.malformed), (1, 1));
    let s = session(&i.sessions, "partial-0001");
    // req_x (5, cache read 40, cache write 2, out 3) and req_y (6, 0, 0, out 2). The cut-off req_z is not counted.
    assert_eq!(s.turns, 2);
    assert_eq!(kinds(s), (Some(5 + 6), Some(40), Some(2), Some(3 + 2)));
    assert_eq!(s.tokens_in, (5 + 40 + 2) + 6);
    assert_eq!(input_sum(s), s.tokens_in);
    assert_eq!(s.tokens_out, 3 + 2);
}

#[test]
fn compacted_transcript_sums_every_request_across_the_boundary() {
    let i = claude::read_dir(Path::new(&format!("{ROOT}/claude_compacted")));
    let s = session(&i.sessions, "compact-0001");
    // Before the boundary: req_1 (100, 0, 500, out 20), req_2 (1, 600, 0, out 30). After: req_3 (2, 80, 900, out 40).
    assert_eq!(s.turns, 3);
    assert_eq!(kinds(s), (Some(100 + 1 + 2), Some(600 + 80), Some(500 + 900), Some(20 + 30 + 40)));
    assert_eq!(s.tokens_in, 2183);
    assert_eq!(input_sum(s), s.tokens_in);
    assert_eq!(s.tokens_out, 20 + 30 + 40);
    assert_eq!(s.peak_prompt_tokens, 982);
}

#[test]
fn codex_cached_input_is_inside_input_and_a_repeated_response_counts_once() {
    let i = codex::read_dir(Path::new(&format!("{ROOT}/codex_cached")));
    let s = session(&i.sessions, "tt-0001");
    // resp_1: input 1000, cached 800. resp_2: input 1500, cached 1400. The cached part is taken out of input,
    // so the fresh part is 200 + 100 and the cache read is 800 + 1400. The total stays input_tokens.
    // Codex has no cache write field: null, not 0.
    // resp_1 is repeated, and the token_count events carry cumulative totals: none of them count.
    assert_eq!(s.turns, 2);
    assert_eq!(kinds(s), (Some(200 + 100), Some(800 + 1400), None, Some(50 + 30)));
    assert_eq!(s.tokens_in, 1000 + 1500, "cached input is inside input_tokens, so the total is unchanged");
    assert_eq!(input_sum(s), s.tokens_in);
    assert_eq!(s.tokens_out, 50 + 30);
    assert_eq!(s.peak_prompt_tokens, 1500);
}

/// Codex's own running total (`info.total_token_usage`, last record) is the thread total. The per-response
/// records alone miss the history before a compaction.
#[test]
fn codex_compacted_history_counts_the_running_total() {
    let i = codex::read_dir(Path::new(&format!("{ROOT}/codex_compacted")));
    let s = session(&i.sessions, "cmp-0001");
    // Records sum to 200 + 20. The running total is 5400 input (4200 cached) and 540 output.
    assert_eq!((s.tokens_in, s.tokens_out), (5400, 540));
    assert_eq!(kinds(s), (Some(1200), Some(4200), None, Some(540)));
    assert_eq!(input_sum(s), s.tokens_in);
}

/// A request record before the first running total is not in that total: the total wins.
#[test]
fn codex_request_before_the_first_total_is_not_counted_twice() {
    let i = codex::read_dir(Path::new(&format!("{ROOT}/codex_subagent")));
    let s = session(&i.sessions, "sub-0001");
    // Records sum to 1380. The running total is 1000 input (500 cached) and 50 output.
    assert_eq!((s.tokens_in, s.tokens_out), (1000, 50));
    assert_eq!(input_sum(s), s.tokens_in);
}

/// A fork's copied parent request is not in the child's running total: the child counts its own requests once.
#[test]
fn codex_forked_copy_of_the_parent_request_is_not_counted() {
    let i = codex::read_dir(Path::new(&format!("{ROOT}/codex_fork")));
    let s = session(&i.sessions, "fork-0001");
    // Records sum to 950 (the copied 840 is in them). The running total is 100 input and 10 output.
    assert_eq!((s.tokens_in, s.tokens_out), (100, 10));
    assert_eq!(input_sum(s), s.tokens_in);
}
