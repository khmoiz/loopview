//! Reads Claude Code transcripts (`<dir>/*/*.jsonl`). Read only. Keeps counts, token numbers and tool names;
//! never prompt, code or error text.
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

use crate::lax::{Lax, Obj};

/// One transcript session. Usage is counted once per request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// The session that started this one (a subagent); None for a top-level session.
    pub parent_id: Option<String>,
    /// The agent that wrote the transcript.
    pub source: Source,
    /// The last model seen in the session.
    pub model: Option<String>,
    /// The LLM provider: Hermes `billing_provider` when set, else the model prefix (`claude-`, `gpt-`, `codex`). None when neither gives one.
    pub provider: Option<String>,
    /// Model responses: one per requestId (else message.id), so a response split over records counts once.
    pub turns: u64,
    pub tool_calls: u64,
    /// Tool results that failed. None when the source has no messages table (Hermes without one).
    pub tool_errors: Option<u64>,
    /// Tool name to call count.
    pub tools: BTreeMap<String, u64>,
    /// Max over requests of input plus cache read plus cache write. None when the source has no per-call size (Hermes).
    pub peak_prompt_tokens: Option<u64>,
    /// Codex: responses at a compaction. They add on top of the running total. 0 for other sources.
    pub compaction_calls: u64,
    /// Sum of `tokens_in` (fresh input, cache read, cache write). Kept for schema v1 callers.
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Fresh input (not from cache), summed over requests. None when the source reports no input count.
    pub input_tokens: Option<u64>,
    /// Cache read. Claude `cache_read_input_tokens`, Codex `cached_input_tokens`, Hermes `cache_read_tokens`.
    /// None when the source does not report it.
    pub cache_read_tokens: Option<u64>,
    /// Cache write. Claude `cache_creation_input_tokens`, Hermes `cache_write_tokens`. Codex has none: None.
    pub cache_write_tokens: Option<u64>,
    /// Output tokens, the same count as `tokens_out`. None when the source reports no output count.
    pub output_tokens: Option<u64>,
    /// Epoch seconds of the oldest record timestamp.
    pub first_record: Option<i64>,
    /// Epoch seconds of the newest record timestamp.
    pub last_record: Option<i64>,
    /// looping, limit_stopped, waiting, alive, stalled or gone; None when there is no process data (Windows).
    pub health: Option<&'static str>,
    /// The time of the hook event that set `waiting` (its data time, not the read time). None unless `health` is `waiting`.
    pub waiting_since: Option<i64>,
    /// The transcript ends with the same tool failing `LOOP_THRESHOLD` times or more in a row.
    pub looping: bool,
    /// The newest limit stop: its record time and reason (`usage_limit` or `rate_limit`). Internal: `limit_reason` is the output.
    pub limit_stop: Option<(i64, &'static str)>,
    /// Epoch seconds of the newest normal turn (a user record or a normal assistant response). Internal.
    pub last_turn: Option<i64>,
    /// The reason of an open limit stop: set only when `health` is `limit_stopped`. None otherwise.
    pub limit_reason: Option<&'static str>,
    /// Hold-until time (epoch seconds) of an open Codex `usage_limit` stop: the reset of its window at 100%. Set by
    /// `procs::set_health`. None otherwise, and when the window is stale or has reset.
    pub limit_until: Option<i64>,
    /// The reason kind of a `blocked` session: `permission_denied`. Set by `hooks::apply`. None otherwise.
    pub blocked_reason: Option<&'static str>,
    /// Count of PermissionDenied hook lines for the session. Null when the sink has no line for it. Set by `hooks::apply`.
    pub permission_denials: Option<u64>,
    /// Epoch seconds of each PermissionDenied hook line in the sink, oldest first. Internal: watch keys events by it.
    pub denial_times: Vec<i64>,
    /// Project cwd: the newest record `cwd`, else the decoded project dir name. Used to match processes; never shown.
    pub cwd: Option<String>,
    /// One row per request, in first-seen order.
    pub requests: Vec<Request>,
    /// Repo name (the main worktree's folder), from the cwd's git files. None outside git.
    pub repo: Option<String>,
    /// Branch, or the short sha when detached. None outside git.
    pub branch: Option<String>,
    /// Hook marks for the detail view (failures, compaction): epoch seconds and a short label. Empty without hooks.
    pub marks: Vec<(i64, String)>,
    /// Context fill in percent from the newest `--statusline` snapshot of this session. None without one.
    pub context_pct: Option<f64>,
    /// Epoch seconds of the snapshot that gave `context_pct`. None without one.
    pub context_time: Option<i64>,
    /// Share of the window's tokens this session used: its tokens in the window span over all sessions of its tool.
    /// None without a window, a total of 0, or a tool with no limit windows (Hermes). Set by `ratelimit::set_shares`.
    pub window_share: Option<f64>,
    /// Card id from the newest hook line (`LOOPVIEW_CARD`). Not checked here: cardlink uses it only
    /// when a loaded card has that id. None without hooks.
    pub card_hint: Option<String>,
    /// The newest title the tool wrote: Claude `customTitle` (`custom-title`), `agentName` (`agent-name`) or `aiTitle`
    /// (`ai-title`), the last such line of any of the three in the file, Codex
    /// `thread_name` from the index file, Hermes `display_name`. None when the tool wrote none. Text: the title only.
    pub title: Option<String>,
    /// Hermes `last_activity_at` (epoch seconds). None for other sources and for a db without the column. Internal.
    pub last_activity: Option<i64>,
    /// Hermes `ended_at` (epoch seconds). None while the session runs. Internal: `health` is the output.
    pub ended_at: Option<i64>,
    /// Hermes `end_reason` as a short code: closed, reaped, reset or other. None when the db gives none.
    pub end_reason: Option<&'static str>,
    /// The newest monk snapshot whose `Monk-Session` trailer names this session, read from the repo's `refs/monk`.
    /// None when the cwd is not a repo, the repo has no monk refs, or no snapshot names the session. Set by `monk::fill`.
    pub last_snapshot: Option<crate::monk::Snapshot>,
}

/// Most characters a title keeps. A longer one ends in `…`.
pub const TITLE_CAP: usize = 200;

/// A title from a tool's own field, cleaned for display. The text is untrusted agent data, so this:
/// removes whole terminal escape sequences (CSI `ESC [ … final`, OSC `ESC ] … BEL` or `ESC \`, other `ESC x` pairs),
/// turns tab, CR and LF into spaces, removes every other control char (Cc) and format char (Cf: bidi marks and
/// embeddings, zero-width chars, BOM, tags), collapses whitespace runs to one space, trims, and caps at `TITLE_CAP`.
/// None when nothing is left (a blank or control-only value does not name the session).
///
/// Rules, in order. One line per rule, so a new injection style adds one line here and one test:
/// - R1 escape sequences: ESC and C1 forms (CSI, OSC, DCS, SOS, PM, APC) are removed whole (`strip_escapes`).
/// - R2 controls: every Cc char (C0 and C1) is removed. Tab, CR and LF become a space.
/// - R3 format: every Cf char is removed (`CF_RANGES`), except the joiners of R9. Bidi marks, zero-width chars, BOM.
/// - R4 tags (ASCII smuggling): U+E0000..=U+E007F are removed, text written in tag chars too. The one exception:
///   a tag run that spells a valid flag right after U+1F3F4 is kept (`FLAG_TAG_RUNS`). Such a run is 6 chars at most.
/// - R5 variation selectors (emoji smuggling): U+FE00..=U+FE0F and U+E0100..=U+E01EF are removed, except one
///   U+FE0E or U+FE0F right after an emoji base (`EMOJI_RANGES`), or after a keycap base (0-9, #, *) that U+20E3
///   follows. They are Mn, so R6 alone would keep them.
/// - R6 zalgo: at most 2 combining marks (Mn, Me, `MARK_RANGES`) after a base char. The rest are removed.
/// - R7 whitespace: runs collapse to one space and the text is trimmed. Then the cap (`TITLE_CAP`).
/// - R8 homoglyphs: letters are NOT changed. Covered by the untrusted-text label, not by a code rule.
/// - R9 joiners: one ZWJ between two emoji (`EMOJI_RANGES`, skin tones included), up to `ZWJ_CHAIN_MAX` per emoji
///   sequence. One ZWNJ or ZWJ between two letters of a script that uses it (`SCRIPT_RANGES`). Also one ZWNJ or ZWJ
///   right after an Indic virama (`VIRAMAS`) when a letter of the same block follows. Every other ZWJ or ZWNJ is
///   removed, so a run goes whole.
/// - R10 cap: `TITLE_CAP` counts chars. The cut falls between grapheme clusters, so no flag or ZWJ sequence is split.
pub(crate) fn title_text(raw: &str) -> Option<String> {
    let s: Vec<char> = strip_escapes(raw).chars().collect();
    let mut clean = String::with_capacity(s.len());
    let mut space = false;
    let mut marks = 0usize;
    let mut zwj_chain = 0usize;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if is_tag(c) {
            // R4: a tag run is kept whole, and only when it spells a flag right after U+1F3F4. Else all of it goes.
            let end = run_end(&s, i);
            let run: String = s[i..end].iter().collect();
            if i > 0 && s[i - 1] == '\u{1F3F4}' && FLAG_TAG_RUNS.contains(&run.as_str()) {
                for &t in &s[i..end] {
                    push_char(&mut clean, &mut space, t);
                }
                marks = 0;
            }
            i = end;
            continue;
        }
        // R9: a chain counts emoji, selectors and ZWJ. Any other char ends it.
        if !(is_emoji_part(c) || matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}')) {
            zwj_chain = 0;
        }
        let idx = i;
        i += 1;
        if c.is_whitespace() || c == '\t' || c == '\r' || c == '\n' {
            space = true;
            continue;
        }
        if is_variation_selector(c) {
            if keeps_selector(&s, idx) {
                push_char(&mut clean, &mut space, c);
            }
            continue;
        }
        if is_joiner(c) {
            if keeps_joiner(&s, idx) {
                if is_emoji_zwj(&s, idx) {
                    if zwj_chain >= ZWJ_CHAIN_MAX {
                        continue;
                    }
                    zwj_chain += 1;
                }
                push_char(&mut clean, &mut space, c);
                marks = 0;
            }
            continue;
        }
        if c.is_control() || is_format(c) {
            continue;
        }
        if is_mark(c) {
            marks += 1;
            if marks > 2 {
                continue;
            }
        } else {
            marks = 0;
        }
        push_char(&mut clean, &mut space, c);
    }
    if clean.is_empty() {
        return None;
    }
    if clean.chars().count() > TITLE_CAP {
        // R10: the cut falls between grapheme clusters, so a flag or ZWJ sequence is never split. A joiner left at
        // the end goes too, so none stands before the ellipsis.
        let mut head = String::new();
        let mut n = 0usize;
        for g in clean.graphemes(true) {
            let k = g.chars().count();
            if n + k > TITLE_CAP - 1 {
                break;
            }
            head.push_str(g);
            n += k;
        }
        while head.ends_with(is_joiner) {
            head.pop();
        }
        return Some(format!("{head}…"));
    }
    Some(clean)
}

/// Unicode format characters (general category Cf) that hide or reorder text. Generated from
/// UnicodeData.txt of Unicode 15.0.0 (https://www.unicode.org/Public/15.0.0/ucd/UnicodeData.txt):
/// every code point whose third field is `Cf`, merged into inclusive ranges (170 code points, 21 ranges).
/// No crate: the lock has no general-category table, and this list is fixed for Unicode 15.
const CF_RANGES: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
];

/// Unicode combining marks (general category Mn or Me). Generated from the same UnicodeData.txt of Unicode 15.0.0:
/// every code point whose third field is `Mn` or `Me`, merged into inclusive ranges (1998 code points, 343 ranges).
const MARK_RANGES: &[(u32, u32)] = &[
    (0x300, 0x36F),
    (0x483, 0x489),
    (0x591, 0x5BD),
    (0x5BF, 0x5BF),
    (0x5C1, 0x5C2),
    (0x5C4, 0x5C5),
    (0x5C7, 0x5C7),
    (0x610, 0x61A),
    (0x64B, 0x65F),
    (0x670, 0x670),
    (0x6D6, 0x6DC),
    (0x6DF, 0x6E4),
    (0x6E7, 0x6E8),
    (0x6EA, 0x6ED),
    (0x711, 0x711),
    (0x730, 0x74A),
    (0x7A6, 0x7B0),
    (0x7EB, 0x7F3),
    (0x7FD, 0x7FD),
    (0x816, 0x819),
    (0x81B, 0x823),
    (0x825, 0x827),
    (0x829, 0x82D),
    (0x859, 0x85B),
    (0x898, 0x89F),
    (0x8CA, 0x8E1),
    (0x8E3, 0x902),
    (0x93A, 0x93A),
    (0x93C, 0x93C),
    (0x941, 0x948),
    (0x94D, 0x94D),
    (0x951, 0x957),
    (0x962, 0x963),
    (0x981, 0x981),
    (0x9BC, 0x9BC),
    (0x9C1, 0x9C4),
    (0x9CD, 0x9CD),
    (0x9E2, 0x9E3),
    (0x9FE, 0x9FE),
    (0xA01, 0xA02),
    (0xA3C, 0xA3C),
    (0xA41, 0xA42),
    (0xA47, 0xA48),
    (0xA4B, 0xA4D),
    (0xA51, 0xA51),
    (0xA70, 0xA71),
    (0xA75, 0xA75),
    (0xA81, 0xA82),
    (0xABC, 0xABC),
    (0xAC1, 0xAC5),
    (0xAC7, 0xAC8),
    (0xACD, 0xACD),
    (0xAE2, 0xAE3),
    (0xAFA, 0xAFF),
    (0xB01, 0xB01),
    (0xB3C, 0xB3C),
    (0xB3F, 0xB3F),
    (0xB41, 0xB44),
    (0xB4D, 0xB4D),
    (0xB55, 0xB56),
    (0xB62, 0xB63),
    (0xB82, 0xB82),
    (0xBC0, 0xBC0),
    (0xBCD, 0xBCD),
    (0xC00, 0xC00),
    (0xC04, 0xC04),
    (0xC3C, 0xC3C),
    (0xC3E, 0xC40),
    (0xC46, 0xC48),
    (0xC4A, 0xC4D),
    (0xC55, 0xC56),
    (0xC62, 0xC63),
    (0xC81, 0xC81),
    (0xCBC, 0xCBC),
    (0xCBF, 0xCBF),
    (0xCC6, 0xCC6),
    (0xCCC, 0xCCD),
    (0xCE2, 0xCE3),
    (0xD00, 0xD01),
    (0xD3B, 0xD3C),
    (0xD41, 0xD44),
    (0xD4D, 0xD4D),
    (0xD62, 0xD63),
    (0xD81, 0xD81),
    (0xDCA, 0xDCA),
    (0xDD2, 0xDD4),
    (0xDD6, 0xDD6),
    (0xE31, 0xE31),
    (0xE34, 0xE3A),
    (0xE47, 0xE4E),
    (0xEB1, 0xEB1),
    (0xEB4, 0xEBC),
    (0xEC8, 0xECE),
    (0xF18, 0xF19),
    (0xF35, 0xF35),
    (0xF37, 0xF37),
    (0xF39, 0xF39),
    (0xF71, 0xF7E),
    (0xF80, 0xF84),
    (0xF86, 0xF87),
    (0xF8D, 0xF97),
    (0xF99, 0xFBC),
    (0xFC6, 0xFC6),
    (0x102D, 0x1030),
    (0x1032, 0x1037),
    (0x1039, 0x103A),
    (0x103D, 0x103E),
    (0x1058, 0x1059),
    (0x105E, 0x1060),
    (0x1071, 0x1074),
    (0x1082, 0x1082),
    (0x1085, 0x1086),
    (0x108D, 0x108D),
    (0x109D, 0x109D),
    (0x135D, 0x135F),
    (0x1712, 0x1714),
    (0x1732, 0x1733),
    (0x1752, 0x1753),
    (0x1772, 0x1773),
    (0x17B4, 0x17B5),
    (0x17B7, 0x17BD),
    (0x17C6, 0x17C6),
    (0x17C9, 0x17D3),
    (0x17DD, 0x17DD),
    (0x180B, 0x180D),
    (0x180F, 0x180F),
    (0x1885, 0x1886),
    (0x18A9, 0x18A9),
    (0x1920, 0x1922),
    (0x1927, 0x1928),
    (0x1932, 0x1932),
    (0x1939, 0x193B),
    (0x1A17, 0x1A18),
    (0x1A1B, 0x1A1B),
    (0x1A56, 0x1A56),
    (0x1A58, 0x1A5E),
    (0x1A60, 0x1A60),
    (0x1A62, 0x1A62),
    (0x1A65, 0x1A6C),
    (0x1A73, 0x1A7C),
    (0x1A7F, 0x1A7F),
    (0x1AB0, 0x1ACE),
    (0x1B00, 0x1B03),
    (0x1B34, 0x1B34),
    (0x1B36, 0x1B3A),
    (0x1B3C, 0x1B3C),
    (0x1B42, 0x1B42),
    (0x1B6B, 0x1B73),
    (0x1B80, 0x1B81),
    (0x1BA2, 0x1BA5),
    (0x1BA8, 0x1BA9),
    (0x1BAB, 0x1BAD),
    (0x1BE6, 0x1BE6),
    (0x1BE8, 0x1BE9),
    (0x1BED, 0x1BED),
    (0x1BEF, 0x1BF1),
    (0x1C2C, 0x1C33),
    (0x1C36, 0x1C37),
    (0x1CD0, 0x1CD2),
    (0x1CD4, 0x1CE0),
    (0x1CE2, 0x1CE8),
    (0x1CED, 0x1CED),
    (0x1CF4, 0x1CF4),
    (0x1CF8, 0x1CF9),
    (0x1DC0, 0x1DFF),
    (0x20D0, 0x20F0),
    (0x2CEF, 0x2CF1),
    (0x2D7F, 0x2D7F),
    (0x2DE0, 0x2DFF),
    (0x302A, 0x302D),
    (0x3099, 0x309A),
    (0xA66F, 0xA672),
    (0xA674, 0xA67D),
    (0xA69E, 0xA69F),
    (0xA6F0, 0xA6F1),
    (0xA802, 0xA802),
    (0xA806, 0xA806),
    (0xA80B, 0xA80B),
    (0xA825, 0xA826),
    (0xA82C, 0xA82C),
    (0xA8C4, 0xA8C5),
    (0xA8E0, 0xA8F1),
    (0xA8FF, 0xA8FF),
    (0xA926, 0xA92D),
    (0xA947, 0xA951),
    (0xA980, 0xA982),
    (0xA9B3, 0xA9B3),
    (0xA9B6, 0xA9B9),
    (0xA9BC, 0xA9BD),
    (0xA9E5, 0xA9E5),
    (0xAA29, 0xAA2E),
    (0xAA31, 0xAA32),
    (0xAA35, 0xAA36),
    (0xAA43, 0xAA43),
    (0xAA4C, 0xAA4C),
    (0xAA7C, 0xAA7C),
    (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB4),
    (0xAAB7, 0xAAB8),
    (0xAABE, 0xAABF),
    (0xAAC1, 0xAAC1),
    (0xAAEC, 0xAAED),
    (0xAAF6, 0xAAF6),
    (0xABE5, 0xABE5),
    (0xABE8, 0xABE8),
    (0xABED, 0xABED),
    (0xFB1E, 0xFB1E),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0x101FD, 0x101FD),
    (0x102E0, 0x102E0),
    (0x10376, 0x1037A),
    (0x10A01, 0x10A03),
    (0x10A05, 0x10A06),
    (0x10A0C, 0x10A0F),
    (0x10A38, 0x10A3A),
    (0x10A3F, 0x10A3F),
    (0x10AE5, 0x10AE6),
    (0x10D24, 0x10D27),
    (0x10EAB, 0x10EAC),
    (0x10EFD, 0x10EFF),
    (0x10F46, 0x10F50),
    (0x10F82, 0x10F85),
    (0x11001, 0x11001),
    (0x11038, 0x11046),
    (0x11070, 0x11070),
    (0x11073, 0x11074),
    (0x1107F, 0x11081),
    (0x110B3, 0x110B6),
    (0x110B9, 0x110BA),
    (0x110C2, 0x110C2),
    (0x11100, 0x11102),
    (0x11127, 0x1112B),
    (0x1112D, 0x11134),
    (0x11173, 0x11173),
    (0x11180, 0x11181),
    (0x111B6, 0x111BE),
    (0x111C9, 0x111CC),
    (0x111CF, 0x111CF),
    (0x1122F, 0x11231),
    (0x11234, 0x11234),
    (0x11236, 0x11237),
    (0x1123E, 0x1123E),
    (0x11241, 0x11241),
    (0x112DF, 0x112DF),
    (0x112E3, 0x112EA),
    (0x11300, 0x11301),
    (0x1133B, 0x1133C),
    (0x11340, 0x11340),
    (0x11366, 0x1136C),
    (0x11370, 0x11374),
    (0x11438, 0x1143F),
    (0x11442, 0x11444),
    (0x11446, 0x11446),
    (0x1145E, 0x1145E),
    (0x114B3, 0x114B8),
    (0x114BA, 0x114BA),
    (0x114BF, 0x114C0),
    (0x114C2, 0x114C3),
    (0x115B2, 0x115B5),
    (0x115BC, 0x115BD),
    (0x115BF, 0x115C0),
    (0x115DC, 0x115DD),
    (0x11633, 0x1163A),
    (0x1163D, 0x1163D),
    (0x1163F, 0x11640),
    (0x116AB, 0x116AB),
    (0x116AD, 0x116AD),
    (0x116B0, 0x116B5),
    (0x116B7, 0x116B7),
    (0x1171D, 0x1171F),
    (0x11722, 0x11725),
    (0x11727, 0x1172B),
    (0x1182F, 0x11837),
    (0x11839, 0x1183A),
    (0x1193B, 0x1193C),
    (0x1193E, 0x1193E),
    (0x11943, 0x11943),
    (0x119D4, 0x119D7),
    (0x119DA, 0x119DB),
    (0x119E0, 0x119E0),
    (0x11A01, 0x11A0A),
    (0x11A33, 0x11A38),
    (0x11A3B, 0x11A3E),
    (0x11A47, 0x11A47),
    (0x11A51, 0x11A56),
    (0x11A59, 0x11A5B),
    (0x11A8A, 0x11A96),
    (0x11A98, 0x11A99),
    (0x11C30, 0x11C36),
    (0x11C38, 0x11C3D),
    (0x11C3F, 0x11C3F),
    (0x11C92, 0x11CA7),
    (0x11CAA, 0x11CB0),
    (0x11CB2, 0x11CB3),
    (0x11CB5, 0x11CB6),
    (0x11D31, 0x11D36),
    (0x11D3A, 0x11D3A),
    (0x11D3C, 0x11D3D),
    (0x11D3F, 0x11D45),
    (0x11D47, 0x11D47),
    (0x11D90, 0x11D91),
    (0x11D95, 0x11D95),
    (0x11D97, 0x11D97),
    (0x11EF3, 0x11EF4),
    (0x11F00, 0x11F01),
    (0x11F36, 0x11F3A),
    (0x11F40, 0x11F40),
    (0x11F42, 0x11F42),
    (0x13440, 0x13440),
    (0x13447, 0x13455),
    (0x16AF0, 0x16AF4),
    (0x16B30, 0x16B36),
    (0x16F4F, 0x16F4F),
    (0x16F8F, 0x16F92),
    (0x16FE4, 0x16FE4),
    (0x1BC9D, 0x1BC9E),
    (0x1CF00, 0x1CF2D),
    (0x1CF30, 0x1CF46),
    (0x1D167, 0x1D169),
    (0x1D17B, 0x1D182),
    (0x1D185, 0x1D18B),
    (0x1D1AA, 0x1D1AD),
    (0x1D242, 0x1D244),
    (0x1DA00, 0x1DA36),
    (0x1DA3B, 0x1DA6C),
    (0x1DA75, 0x1DA75),
    (0x1DA84, 0x1DA84),
    (0x1DA9B, 0x1DA9F),
    (0x1DAA1, 0x1DAAF),
    (0x1E000, 0x1E006),
    (0x1E008, 0x1E018),
    (0x1E01B, 0x1E021),
    (0x1E023, 0x1E024),
    (0x1E026, 0x1E02A),
    (0x1E08F, 0x1E08F),
    (0x1E130, 0x1E136),
    (0x1E2AE, 0x1E2AE),
    (0x1E2EC, 0x1E2EF),
    (0x1E4EC, 0x1E4EF),
    (0x1E8D0, 0x1E8D6),
    (0x1E944, 0x1E94A),
    (0xE0100, 0xE01EF),
];

/// Indic virama code points (R9): a ZWJ or ZWNJ after one joins the consonants on each side. One per Indic block
/// of `INDIC_BLOCKS` (the virama of each block in Unicode 15.0.0), in block order.
const VIRAMAS: &[char] =
    &['\u{094D}', '\u{09CD}', '\u{0A4D}', '\u{0ACD}', '\u{0B4D}', '\u{0BCD}', '\u{0C4D}', '\u{0CCD}', '\u{0D4D}'];

/// The Indic blocks of `SCRIPT_RANGES`, one range each. Two chars in the same range are one script (R9).
const INDIC_BLOCKS: &[(u32, u32)] = &[
    (0x0900, 0x097F), // Devanagari
    (0x0980, 0x09FF), // Bengali
    (0x0A00, 0x0A7F), // Gurmukhi
    (0x0A80, 0x0AFF), // Gujarati
    (0x0B00, 0x0B7F), // Oriya
    (0x0B80, 0x0BFF), // Tamil
    (0x0C00, 0x0C7F), // Telugu
    (0x0C80, 0x0CFF), // Kannada
    (0x0D00, 0x0D7F), // Malayalam
    (0x0D80, 0x0DFF), // Sinhala
];

/// Most emoji ZWJ kept in one emoji sequence (R9). The longest RGI ZWJ sequence in Unicode 15
/// (emoji-zwj-sequences.txt) has 3 ZWJ. The 4th is spare; the rest of a longer chain goes.
const ZWJ_CHAIN_MAX: usize = 4;

/// Emoji bases (Extended_Pictographic). From emoji-data.txt of Unicode 15.0.0
/// (https://www.unicode.org/Public/15.0.0/ucd/emoji/emoji-data.txt): every line with that property, merged into
/// inclusive ranges (78 ranges). Skin tone modifiers (U+1F3FB..=U+1F3FF) are not in it: `is_emoji_part` adds them.
const EMOJI_RANGES: &[(u32, u32)] = &[
    (0x00A9, 0x00A9),
    (0x00AE, 0x00AE),
    (0x203C, 0x203C),
    (0x2049, 0x2049),
    (0x2122, 0x2122),
    (0x2139, 0x2139),
    (0x2194, 0x2199),
    (0x21A9, 0x21AA),
    (0x231A, 0x231B),
    (0x2328, 0x2328),
    (0x2388, 0x2388),
    (0x23CF, 0x23CF),
    (0x23E9, 0x23F3),
    (0x23F8, 0x23FA),
    (0x24C2, 0x24C2),
    (0x25AA, 0x25AB),
    (0x25B6, 0x25B6),
    (0x25C0, 0x25C0),
    (0x25FB, 0x25FE),
    (0x2600, 0x2605),
    (0x2607, 0x2612),
    (0x2614, 0x2685),
    (0x2690, 0x2705),
    (0x2708, 0x2712),
    (0x2714, 0x2714),
    (0x2716, 0x2716),
    (0x271D, 0x271D),
    (0x2721, 0x2721),
    (0x2728, 0x2728),
    (0x2733, 0x2734),
    (0x2744, 0x2744),
    (0x2747, 0x2747),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2763, 0x2767),
    (0x2795, 0x2797),
    (0x27A1, 0x27A1),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2934, 0x2935),
    (0x2B05, 0x2B07),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x3030, 0x3030),
    (0x303D, 0x303D),
    (0x3297, 0x3297),
    (0x3299, 0x3299),
    (0x1F000, 0x1F0FF),
    (0x1F10D, 0x1F10F),
    (0x1F12F, 0x1F12F),
    (0x1F16C, 0x1F171),
    (0x1F17E, 0x1F17F),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F1AD, 0x1F1E5),
    (0x1F201, 0x1F20F),
    (0x1F21A, 0x1F21A),
    (0x1F22F, 0x1F22F),
    (0x1F232, 0x1F23A),
    (0x1F23C, 0x1F23F),
    (0x1F249, 0x1F3FA),
    (0x1F400, 0x1F53D),
    (0x1F546, 0x1F64F),
    (0x1F680, 0x1F6FF),
    (0x1F774, 0x1F77F),
    (0x1F7D5, 0x1F7FF),
    (0x1F80C, 0x1F80F),
    (0x1F848, 0x1F84F),
    (0x1F85A, 0x1F85F),
    (0x1F888, 0x1F88F),
    (0x1F8AE, 0x1F8FF),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1FAFF),
    (0x1FC00, 0x1FFFD),
];

/// Tag runs that spell a valid flag (R4), each one after U+1F3F4 WAVING BLACK FLAG. From emoji-sequences.txt of
/// Unicode 15.0.0 (`RGI_Emoji_Tag_Sequence`). These three are the only such flags: England, Scotland, Wales.
const FLAG_TAG_RUNS: &[&str] = &[
    "\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}", // gbeng, England
    "\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}", // gbsct, Scotland
    "\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}", // gbwls, Wales
];

/// Scripts whose joiners are real text (R9): Arabic script and the main Indic blocks (Devanagari to Sinhala).
/// Sorted, non-overlapping.
const SCRIPT_RANGES: &[(u32, u32)] = &[
    (0x0600, 0x06FF), // Arabic
    (0x0750, 0x077F), // Arabic Supplement
    (0x08A0, 0x08FF), // Arabic Extended-A
    (0x0900, 0x0DFF), // Indic blocks, Devanagari to Sinhala
    (0xFB50, 0xFDFF), // Arabic Presentation Forms-A
    (0xFE70, 0xFEFF), // Arabic Presentation Forms-B
];

/// True when `c` falls in one of the sorted, non-overlapping inclusive `ranges`.
fn in_ranges(ranges: &[(u32, u32)], c: char) -> bool {
    let u = c as u32;
    let i = ranges.partition_point(|&(_, hi)| hi < u);
    i < ranges.len() && ranges[i].0 <= u
}

/// True for a Unicode format character (Cf), per `CF_RANGES`.
fn is_format(c: char) -> bool {
    in_ranges(CF_RANGES, c)
}

/// True for a tag char (U+E0000..=U+E007F): ASCII smuggling. Rule R4.
fn is_tag(c: char) -> bool {
    ('\u{E0000}'..='\u{E007F}').contains(&c)
}

/// True for a variation selector (U+FE00..=U+FE0F, U+E0100..=U+E01EF): emoji smuggling. Rule R5.
fn is_variation_selector(c: char) -> bool {
    ('\u{FE00}'..='\u{FE0F}').contains(&c) || ('\u{E0100}'..='\u{E01EF}').contains(&c)
}

/// True for a combining mark (Mn or Me), per `MARK_RANGES`. Rule R6.
fn is_mark(c: char) -> bool {
    in_ranges(MARK_RANGES, c)
}

/// True for a ZWNJ or ZWJ (U+200C, U+200D). They are Cf, so R3 removes them unless R9 keeps them.
fn is_joiner(c: char) -> bool {
    c == '\u{200C}' || c == '\u{200D}'
}

/// True for an emoji base (Extended_Pictographic, `EMOJI_RANGES`) or a skin tone modifier (U+1F3FB..=U+1F3FF).
fn is_emoji_part(c: char) -> bool {
    in_ranges(EMOJI_RANGES, c) || ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// True for a letter of a script in `SCRIPT_RANGES`. `is_alphabetic` is also true for Other_Alphabetic marks
/// (harakat), so a mark (`MARK_RANGES`) is excluded.
fn is_script_letter(c: char) -> bool {
    c.is_alphabetic() && !is_mark(c) && in_ranges(SCRIPT_RANGES, c)
}

/// R5: true when the variation selector at `i` is the one selector a base may keep. It must sit right after an
/// emoji base, or after a keycap base (0-9, #, *) with U+20E3 after it. A second selector never qualifies.
fn keeps_selector(s: &[char], i: usize) -> bool {
    if !matches!(s[i], '\u{FE0E}' | '\u{FE0F}') || i == 0 {
        return false;
    }
    let base = s[i - 1];
    is_emoji_base(base) || (matches!(base, '0'..='9' | '#' | '*') && s.get(i + 1) == Some(&'\u{20E3}'))
}

/// R9: true when the joiner at `i` sits between two emoji (ZWJ only) or two letters of a script in
/// `SCRIPT_RANGES` (ZWNJ or ZWJ). A joiner next to a space, a mark or a second joiner does not qualify.
fn keeps_joiner(s: &[char], i: usize) -> bool {
    if i == 0 || i + 1 >= s.len() {
        return false;
    }
    let (prev, next) = (s[i - 1], s[i + 1]);
    // R9: after an Indic virama, a joiner between two letters of that script: क्‍ष (ZWJ) and क्‌ष (ZWNJ).
    // Walks back over a joiner run, so only the joiner right before the letter can qualify: a run is cut to one.
    let mut j = i;
    while j > 0 && is_joiner(s[j - 1]) {
        j -= 1;
    }
    let indic_virama =
        j > 0 && VIRAMAS.contains(&s[j - 1]) && is_script_letter(next) && same_indic_block(s[j - 1], next);
    is_emoji_zwj(s, i) || indic_virama || (is_script_letter(prev) && is_script_letter(next))
}

/// True when `s[i]` is a ZWJ between two emoji. An emoji with a selector before the ZWJ counts as the base:
/// U+2764 U+FE0F U+200D U+1F525.
fn is_emoji_zwj(s: &[char], i: usize) -> bool {
    if s[i] != '\u{200D}' || i == 0 || i + 1 >= s.len() {
        return false;
    }
    let prev = s[i - 1];
    let emoji_before =
        is_emoji_part(prev) || (i >= 2 && matches!(prev, '\u{FE0E}' | '\u{FE0F}') && is_emoji_base(s[i - 2]));
    emoji_before && is_emoji_part(s[i + 1])
}

/// True when `a` and `b` are in the same Indic block of `INDIC_BLOCKS`.
fn same_indic_block(a: char, b: char) -> bool {
    INDIC_BLOCKS.iter().any(|&(lo, hi)| [a, b].iter().all(|&c| (lo..=hi).contains(&(c as u32))))
}

/// True for an emoji base (Extended_Pictographic) only, not a skin tone modifier. Used by R5.
fn is_emoji_base(c: char) -> bool {
    in_ranges(EMOJI_RANGES, c)
}

/// End index (exclusive) of the run of tag chars that starts at `i`.
fn run_end(s: &[char], i: usize) -> usize {
    let mut end = i;
    while end < s.len() && is_tag(s[end]) {
        end += 1;
    }
    end
}

/// Appends `c` to the title. A pending space goes in first, unless the title is still empty.
fn push_char(clean: &mut String, space: &mut bool, c: char) {
    if *space && !clean.is_empty() {
        clean.push(' ');
    }
    *space = false;
    clean.push(c);
}

/// Removes terminal escape sequences whole, in 7-bit form (`ESC x`) and C1 form (U+0080..U+009F).
/// A sequence cut off by the end of the text ends the text.
fn strip_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut it = raw.chars();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => skip_csi(&mut it),
                Some(']') => skip_string(&mut it, true),
                // DCS, SOS, PM, APC: a string ended by ST only.
                Some('P' | 'X' | '^' | '_') => skip_string(&mut it, false),
                // Any other ESC pair (ESC x): the one char after ESC goes too.
                Some(_) | None => {}
            },
            // C1 forms: CSI, OSC, DCS, SOS, PM, APC.
            '\u{9b}' => skip_csi(&mut it),
            '\u{9d}' => skip_string(&mut it, true),
            '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => skip_string(&mut it, false),
            _ => out.push(c),
        }
    }
    out
}

/// Skips a CSI body: parameter and intermediate chars, then the final char in 0x40..=0x7E.
fn skip_csi(it: &mut std::str::Chars) {
    for x in it.by_ref() {
        if ('@'..='~').contains(&x) {
            break;
        }
    }
}

/// Skips a string body up to ST (U+009C or ESC \), or up to BEL when `bel` is set (OSC only).
fn skip_string(it: &mut std::str::Chars, bel: bool) {
    while let Some(x) = it.next() {
        match x {
            '\u{9c}' => break,
            '\u{7}' if bel => break,
            '\u{1b}' => {
                it.next();
                break;
            }
            _ => {}
        }
    }
}

/// The agent that wrote a transcript.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Claude,
    Codex,
    Hermes,
}

/// One model request. Names and numbers only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// Epoch seconds of the first record of the request.
    pub time: Option<i64>,
    /// Shared with the other requests of the same model, so 959 sessions stay small.
    pub model: Option<Arc<str>>,
    /// Claude: input plus cache read plus cache write. Codex: `input_tokens`, which already holds cached input.
    pub prompt: u64,
    pub output: u64,
    /// Per-kind counts of this request, same meaning as the session fields. None when the source gives no count
    /// (Codex has no cache write). Internal: `--json` and MCP keep `prompt` and `output` only.
    pub input_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    /// Tool names in call order, each once.
    pub tools: Vec<Arc<str>>,
    /// A tool result of this request was an error.
    pub error: bool,
    /// A failed call of this request is part of the final loop (see `Session::looping`).
    pub repeat: bool,
}

/// Failed calls of one tool in a row that make a session `looping`.
pub const LOOP_THRESHOLD: u32 = 3;

/// The current run of failed calls of one tool, while reading. Any successful result ends it.
#[derive(Clone, Default)]
pub(crate) struct Streak {
    tool: Option<Arc<str>>,
    count: u32,
    /// Requests that hold a failed call of the run, so the detail view can mark them.
    reqs: Vec<usize>,
}

impl Streak {
    pub(crate) fn fail(&mut self, tool: &Arc<str>, req: Option<usize>) {
        if self.tool.as_ref() != Some(tool) {
            *self = Streak { tool: Some(tool.clone()), ..Default::default() };
        }
        self.count += 1;
        if let Some(i) = req.filter(|i| !self.reqs.contains(i)) {
            self.reqs.push(i);
        }
    }

    pub(crate) fn ok(&mut self) {
        *self = Streak::default();
    }

    /// Sets `looping` and the row markers when the run at the end reaches the threshold.
    pub(crate) fn apply(self, s: &mut Session) {
        s.looping = self.count >= LOOP_THRESHOLD;
        if s.looping {
            for i in self.reqs {
                if let Some(r) = s.requests.get_mut(i) {
                    r.repeat = true;
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ingest {
    /// Sorted by session id.
    pub sessions: Vec<Session>,
    pub files: u64,
    /// Lines that are not a JSON object. Skipped.
    pub malformed: u64,
    /// Newest rate-limit snapshot per source (key: `codex`). A source with none has no entry.
    pub rate_limits: BTreeMap<String, crate::ratelimit::RateLimits>,
}

/// The file's clock for `--demo`: one minute after the newest demo request. The demo windows reset relative to the run's
/// clock, and the demo requests fall inside their spans, so the demo shows real shares.
pub const DEMO_NOW: i64 = 1_764_849_570;

/// Moves every epoch time (1e9 or more) in the demo file by `shift`. Relative values (`age_s`, window spans) stay.
fn shift_demo_times(v: &mut Value, shift: i64) {
    if let Some(t) = v.as_i64().filter(|t| *t >= 1_000_000_000) {
        *v = Value::from(t + shift);
    } else if let Some(a) = v.as_array_mut() {
        a.iter_mut().for_each(|x| shift_demo_times(x, shift));
    } else if let Some(o) = v.as_object_mut() {
        o.values_mut().for_each(|x| shift_demo_times(x, shift));
    }
}

/// The invented sessions of `--demo` (see demo/sessions.json), with their times moved so `DEMO_NOW` reads `now`.
/// Health comes from the file, never from `ps`.
pub fn demo_sessions(text: &str, now: i64) -> Vec<Session> {
    let mut v: Value = serde_json::from_str(text).unwrap_or_default();
    shift_demo_times(&mut v, now - DEMO_NOW);
    let n = |o: &Value, k: &str| o.get(k).and_then(Value::as_u64).unwrap_or(0);
    let list = v.get("sessions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .map(|o| {
            let model: Option<Arc<str>> = o.get("model").and_then(Value::as_str).map(Arc::from);
            let requests = o.get("requests").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            Session {
                compaction_calls: 0,
                id: o.get("id").and_then(Value::as_str).unwrap_or("?").to_string(),
                // The demo file has no subagents today; a `parent_id` there would nest like real data.
                parent_id: o.get("parent_id").and_then(Value::as_str).map(str::to_string),
                source: if o.get("source").and_then(Value::as_str) == Some("codex") {
                    Source::Codex
                } else {
                    Source::Claude
                },
                waiting_since: None,
                title: o.get("title").and_then(Value::as_str).and_then(title_text),
                model: model.as_deref().map(str::to_string),
                provider: crate::hermes::provider_for(None, model.as_deref()),
                turns: n(o, "turns"),
                tool_calls: n(o, "tool_calls"),
                tool_errors: Some(n(o, "tool_errors")),
                tools: o.get("tools").and_then(Value::as_object).map_or_else(BTreeMap::new, |m| {
                    m.iter().map(|(k, c)| (k.clone(), c.as_u64().unwrap_or(0))).collect()
                }),
                peak_prompt_tokens: Some(n(o, "peak_prompt_tokens")),
                tokens_in: n(o, "tokens_in"),
                tokens_out: n(o, "tokens_out"),
                // The demo file holds only the totals: the four kinds are unknown there, so they are null.
                input_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                output_tokens: None,
                last_record: o.get("last_record").and_then(Value::as_i64),
                // No first-record field in the demo file: the oldest request time stands in for it.
                first_record: requests.iter().filter_map(|r| r.get("time").and_then(Value::as_i64)).min(),
                health: match o.get("health").and_then(Value::as_str) {
                    Some("alive") => Some("alive"),
                    Some("stalled") => Some("stalled"),
                    Some("gone") => Some("gone"),
                    Some("looping") => Some("looping"),
                    Some("limit_stopped") => Some("limit_stopped"),
                    Some("waiting") => Some("waiting"),
                    Some("blocked") => Some("blocked"),
                    _ => None,
                },
                // The demo file names the reason of a limit stop. Only the file's `limit_stopped` health sets it.
                limit_stop: match (
                    o.get("health").and_then(Value::as_str),
                    o.get("limit_reason").and_then(Value::as_str),
                ) {
                    (Some("limit_stopped"), Some("usage_limit")) => {
                        o.get("last_record").and_then(Value::as_i64).map(|t| (t, "usage_limit"))
                    }
                    (Some("limit_stopped"), Some("rate_limit")) => {
                        o.get("last_record").and_then(Value::as_i64).map(|t| (t, "rate_limit"))
                    }
                    _ => None,
                },
                last_turn: None,
                limit_reason: match (
                    o.get("health").and_then(Value::as_str),
                    o.get("limit_reason").and_then(Value::as_str),
                ) {
                    (Some("limit_stopped"), Some("usage_limit")) => Some("usage_limit"),
                    (Some("limit_stopped"), Some("rate_limit")) => Some("rate_limit"),
                    _ => None,
                },
                limit_until: None,
                blocked_reason: o
                    .get("health")
                    .and_then(Value::as_str)
                    .filter(|h| *h == "blocked")
                    .map(|_| "permission_denied"),
                permission_denials: None,
                denial_times: Vec::new(),
                cwd: o.get("cwd").and_then(Value::as_str).map(str::to_string),
                repo: o.get("repo").and_then(Value::as_str).map(str::to_string),
                branch: o.get("branch").and_then(Value::as_str).map(str::to_string),
                last_snapshot: o.get("last_snapshot").and_then(|s| {
                    Some(crate::monk::Snapshot {
                        ref_name: s.get("ref")?.as_str()?.to_string(),
                        branch: s.get("branch")?.as_str()?.to_string(),
                        age_secs: s.get("age_secs")?.as_i64()?,
                        event: s.get("event")?.as_str()?.to_string(),
                    })
                }),
                looping: o.get("health").and_then(Value::as_str) == Some("looping"),
                card_hint: None,
                // Hook marks as `[[time, "label"], ...]`: the detail view's hook line.
                marks: o
                    .get("marks")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|m| Some((m.get(0)?.as_i64()?, m.get(1)?.as_str()?.to_string())))
                    .collect(),
                context_pct: o.get("context_pct").and_then(Value::as_f64),
                context_time: o.get("context_time").and_then(Value::as_i64),
                window_share: None,
                requests: requests
                    .iter()
                    .map(|r| Request {
                        time: r.get("time").and_then(Value::as_i64),
                        model: model.clone(),
                        prompt: n(r, "prompt"),
                        output: n(r, "output"),
                        tools: r
                            .get("tools")
                            .and_then(Value::as_array)
                            .map(|t| t.iter().filter_map(Value::as_str).map(Arc::from).collect())
                            .unwrap_or_default(),
                        error: r.get("error").and_then(Value::as_bool).unwrap_or(false),
                        repeat: r.get("repeat").and_then(Value::as_bool).unwrap_or(false),
                        // The demo file holds only prompt and output: the kinds are unknown there.
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }
        })
        .collect()
}

pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".claude/projects")
}

/// Per-session state while reading: usage per request key, max of each field over the request's records.
#[derive(Clone, Default)]
struct Acc {
    s: Session,
    usage: HashMap<String, [Option<u64>; 4]>,
    /// Request key to its index in `s.requests`.
    req: HashMap<String, usize>,
    /// tool_use id to its request index and tool name, so a later result flags the request and feeds the streak.
    tool_req: HashMap<String, (usize, Arc<str>)>,
    streak: Streak,
    /// Made only by title lines so far: no record of a session. Such an entry is not a session (see `refresh`).
    bare: bool,
}

/// Longer lines are skipped and counted as malformed, so one huge record cannot exhaust memory.
/// shortcut: 16 MiB per line bounds memory, a real record over that is skipped; raise it if usage is lost.
const MAX_LINE: u64 = 16 << 20;

/// Reads every `<dir>/*/*.jsonl` and every subagent file `<dir>/*/<session>/subagents/*.jsonl`, line by line.
/// A missing or unreadable dir gives an empty result, never an error.
/// Symlinks are skipped, so a link cannot pull in files from outside the transcript dir.
pub fn read_dir(dir: &Path) -> Ingest {
    Cache::default().refresh(dir)
}

/// Parse state per transcript file, kept between reads by `--watch` and `--mcp`.
/// A file that only grew is read from its saved offset; any other change reads it again from 0.
#[derive(Default)]
pub struct Cache {
    files: BTreeMap<PathBuf, FileState>,
    /// Sessions whose records sit in more than one file, read again together in file order (see `refresh`).
    shared: Option<(Vec<FileKey>, BTreeMap<String, Acc>)>,
}

/// A file as last read: path, size, mtime.
type FileKey = (PathBuf, u64, Option<std::time::SystemTime>);

/// One file: its own sessions, read up to the last newline (`off`), plus a view with the partial last line.
struct FileState {
    parent: Option<String>,
    len: u64,
    mtime: Option<std::time::SystemTime>,
    off: u64,
    /// File identity (device, inode) on unix: a replaced file reads again from 0.
    id: Option<(u64, u64)>,
    /// The last bytes (up to `EDGE`) before `off`: they must still match before a read resumes there.
    edge: Vec<u8>,
    bad: u64,
    acc: BTreeMap<String, Acc>,
    /// `acc` and the bad count after the bytes past `off` too, when the file does not end with a newline.
    tail: Option<(BTreeMap<String, Acc>, u64)>,
}

impl FileState {
    fn view(&self) -> (&BTreeMap<String, Acc>, u64) {
        self.tail.as_ref().map_or((&self.acc, self.bad), |(a, b)| (a, *b))
    }
}

/// The transcript files under `dir`, sorted: (file, parent session id), None for a top-level transcript.
pub fn list_files(dir: &Path) -> Vec<(PathBuf, Option<String>)> {
    let entries = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().collect::<Vec<_>>();
    let is_dir = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir());
    let jsonl = |e: &std::fs::DirEntry| {
        e.file_type().is_ok_and(|t| t.is_file()) && e.path().extension().is_some_and(|x| x == "jsonl")
    };
    // (file, parent session id): None for a top-level transcript.
    let mut files: Vec<(PathBuf, Option<String>)> = Vec::new();
    for project in entries(dir).into_iter().filter(is_dir) {
        for e in entries(&project.path()) {
            if jsonl(&e) {
                files.push((e.path(), None));
            } else if is_dir(&e) {
                let parent = e.file_name().to_string_lossy().into_owned();
                let sub = e.path().join("subagents");
                // `subagents` itself must be a real folder: a symlink there could point outside the transcript dir.
                if !std::fs::symlink_metadata(&sub).is_ok_and(|m| m.file_type().is_dir()) {
                    continue;
                }
                files.extend(entries(&sub).into_iter().filter(jsonl).map(|f| (f.path(), Some(parent.clone()))));
            }
        }
    }
    files.sort();
    files
}

/// Reads bytes `from..to` of `file` as transcript lines into `acc`. Returns the count of malformed lines.
fn read_range(
    file: &mut std::fs::File,
    path: &Path,
    parent: Option<&String>,
    from: u64,
    to: u64,
    acc: &mut BTreeMap<String, Acc>,
) -> u64 {
    use std::io::Seek;
    if file.seek(std::io::SeekFrom::Start(from)).is_err() {
        return 1;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // Claude Code names the project dir after its cwd with `/` as `-`.
    // shortcut: a `-` inside a dir name decodes as `/`; records with `cwd` avoid this.
    let project_dir =
        if parent.is_some() { path.parent().and_then(Path::parent).and_then(Path::parent) } else { path.parent() };
    let project = project_dir.and_then(Path::file_name).map(|n| n.to_string_lossy().replace('-', "/"));
    // A subagent record carries its parent's sessionId, so the file name keys the child.
    let child = parent.map(|p| (stem.clone(), p.clone()));
    let r = std::io::BufReader::new(Read::take(&mut *file, to.saturating_sub(from)));
    read_lines(r, &stem, project.as_deref(), child.as_ref(), acc)
}

/// The offset just past the last newline in `file[from..to]`, or `from` when there is none.
fn last_line_end(file: &mut std::fs::File, from: u64, to: u64) -> std::io::Result<u64> {
    use std::io::Seek;
    let mut buf = vec![0u8; 64 << 10];
    let mut end = to;
    while end > from {
        let start = end.saturating_sub(buf.len() as u64).max(from);
        let chunk = &mut buf[..(end - start) as usize];
        file.seek(std::io::SeekFrom::Start(start))?;
        file.read_exact(chunk)?;
        if let Some(i) = chunk.iter().rposition(|&b| b == b'\n') {
            return Ok(start + i as u64 + 1);
        }
        end = start;
    }
    Ok(from)
}

/// Bytes kept before a saved offset to see that the file was not rewritten in place.
const EDGE: u64 = 64;

/// The up to `EDGE` bytes before `off`. Empty on a read error (then the compare fails and the file reads from 0).
fn edge(file: &mut std::fs::File, off: u64) -> Vec<u8> {
    use std::io::Seek;
    let from = off.saturating_sub(EDGE);
    let mut b = vec![0u8; (off - from) as usize];
    match file.seek(std::io::SeekFrom::Start(from)).and_then(|_| file.read_exact(&mut b)) {
        Ok(()) => b,
        Err(_) => Vec::new(),
    }
}

/// (device, inode) of a file on unix; None elsewhere.
pub(crate) fn file_id(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

impl Cache {
    /// Reads what changed under `dir` since the last call and returns the same result as a full `read_dir`.
    pub fn refresh(&mut self, dir: &Path) -> Ingest {
        self.refresh_with(dir, crate::par::threads())
    }

    /// `refresh` on at most `threads` threads. Tests use it to compare 1 thread with N.
    #[doc(hidden)]
    pub fn refresh_with(&mut self, dir: &Path, threads: usize) -> Ingest {
        let mut out = Ingest::default();
        // Each file reads on its own: old state in, new state out, on a few threads. Per-file work must not
        // touch `self` or other shared state; work across files (the shared-session step) runs after the merge.
        let jobs: Vec<_> = list_files(dir)
            .into_iter()
            .map(|(p, parent)| {
                let old = self.files.remove(&p);
                (p, parent, old)
            })
            .collect();
        let done = crate::par::par_map(jobs, threads, |(path, parent, old)| {
            let Ok(mut file) = std::fs::File::open(&path) else { return None };
            let meta = file.metadata().ok();
            let (len, mtime) = meta.as_ref().map_or((0, None), |m| (m.len(), m.modified().ok()));
            let id = meta.as_ref().and_then(file_id);
            let old = old.filter(|f| f.parent == parent && f.id == id);
            let mut st = match old {
                Some(f) if f.len == len && f.mtime == mtime => {
                    return Some((path, f));
                }
                // Append only: keep what was read when the file grew and the bytes before the offset did not change.
                Some(f) if len >= f.off && mtime >= f.mtime && edge(&mut file, f.off) == f.edge => f,
                _ => FileState {
                    parent,
                    len: 0,
                    mtime: None,
                    off: 0,
                    id,
                    edge: Vec::new(),
                    bad: 0,
                    acc: BTreeMap::new(),
                    tail: None,
                },
            };
            // Only whole lines move the offset: the last line may still be in the middle of a write.
            let end = last_line_end(&mut file, st.off, len).unwrap_or(st.off);
            st.bad += read_range(&mut file, &path, st.parent.as_ref(), st.off, end, &mut st.acc);
            st.tail = (end < len).then(|| {
                let mut acc = st.acc.clone();
                let bad = read_range(&mut file, &path, st.parent.as_ref(), end, len, &mut acc);
                (acc, st.bad + bad)
            });
            if end != st.off {
                st.edge = edge(&mut file, end);
            }
            (st.off, st.len, st.mtime) = (end, len, mtime);
            Some((path, st))
        });
        let seen: BTreeMap<PathBuf, FileState> = done.into_iter().flatten().collect();
        out.files = seen.len() as u64;
        self.files = seen;
        out.malformed = self.files.values().map(|f| f.view().1).sum();

        // A session id in two or more files (the same sessionId in two transcripts) needs its records in file
        // order in one accumulator, so those files are read again together. Rare; cached until one changes.
        let mut owners: HashMap<&str, usize> = HashMap::new();
        for f in self.files.values() {
            for id in f.view().0.keys() {
                *owners.entry(id).or_default() += 1;
            }
        }
        let shared: Vec<FileKey> = self
            .files
            .iter()
            .filter(|(_, f)| f.view().0.keys().any(|id| owners[id.as_str()] > 1))
            .map(|(p, f)| (p.clone(), f.len, f.mtime))
            .collect();
        if shared.is_empty() {
            self.shared = None;
        } else if self.shared.as_ref().is_none_or(|(k, _)| *k != shared) {
            let mut acc = BTreeMap::new();
            for (p, len, _) in &shared {
                if let Ok(mut file) = std::fs::File::open(p) {
                    read_range(&mut file, p, self.files[p].parent.as_ref(), 0, *len, &mut acc);
                }
            }
            self.shared = Some((shared, acc));
        }
        let mut acc: BTreeMap<&str, &Acc> = BTreeMap::new();
        for f in self.files.values() {
            acc.extend(f.view().0.iter().filter(|(id, _)| owners[id.as_str()] == 1).map(|(id, a)| (id.as_str(), a)));
        }
        if let Some((_, s)) = &self.shared {
            acc.extend(s.iter().map(|(id, a)| (id.as_str(), a)));
        }

        // One request counts once: a child request id the parent also holds stays with the parent.
        let parent_keys: HashSet<&str> =
            acc.values().filter(|a| a.s.parent_id.is_none()).flat_map(|a| a.usage.keys().map(String::as_str)).collect();
        out.sessions = acc
            .into_values()
            .filter(|a| !a.bare)
            .map(|a| {
                let mut a = a.clone();
                if a.s.parent_id.is_some() {
                    a.usage.retain(|k, _| !parent_keys.contains(k.as_str()));
                }
                finish(a)
            })
            .collect();
        // Newest first; None sorts last because Reverse(None) is the greatest.
        out.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
        out
    }
}

/// Depth-first tree order: each child comes right after its parent, its own children right after it, and so on.
/// Every session appears exactly once. Returns (session, has a parent in the list).
/// A session whose parent is not in the list is a top-level entry, as is one in a parent cycle (a cycle gets its
/// first member, in list order, at top level).
pub fn nest<'a>(list: &[&'a Session]) -> Vec<(&'a Session, bool)> {
    // The first occurrence of each id is the node that takes its children.
    let mut first: HashMap<&str, usize> = HashMap::with_capacity(list.len());
    for (i, s) in list.iter().enumerate() {
        first.entry(s.id.as_str()).or_insert(i);
    }
    // Parent node -> child nodes, in list order: one pass, no scan of the list per parent.
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
    let mut has_parent = vec![false; list.len()];
    for (i, s) in list.iter().enumerate() {
        if let Some(&j) = s.parent_id.as_deref().filter(|p| *p != s.id).and_then(|p| first.get(p)) {
            kids[j].push(i);
            has_parent[i] = true;
        }
    }
    let mut out = Vec::with_capacity(list.len());
    let mut done = vec![false; list.len()];
    // Roots first (in list order), then any node a parent cycle kept out of them.
    for i in (0..list.len()).filter(|&i| !has_parent[i]).chain(0..list.len()) {
        if !done[i] {
            emit_subtree(i, list, &kids, &mut done, &mut out);
        }
    }
    out
}

/// Pushes `root` (at top level) and its descendants in depth-first order.
fn emit_subtree<'a>(
    root: usize,
    list: &[&'a Session],
    kids: &[Vec<usize>],
    done: &mut [bool],
    out: &mut Vec<(&'a Session, bool)>,
) {
    let mut stack = vec![(root, false)];
    while let Some((i, child)) = stack.pop() {
        if done[i] {
            continue;
        }
        done[i] = true;
        out.push((list[i], child));
        for &k in kids[i].iter().rev() {
            if !done[k] {
                stack.push((k, true));
            }
        }
    }
}

/// Everything a Sessions frame needs about the tree, built in one pass over the list (no walk per row).
pub struct Tree<'a> {
    /// Depth-first rows, as `nest` returns them.
    pub rows: Vec<(&'a Session, bool)>,
    /// The depth of each row: 0 at top level, 1 for a direct child, and so on.
    pub depth: Vec<usize>,
    /// The descendant count of each session id (see `descendant_counts`).
    pub counts: HashMap<&'a str, usize>,
}

/// Builds the rows, their depths and the descendant counts for `list`. Each step is linear in the list size.
pub fn tree<'a>(list: &[&'a Session]) -> Tree<'a> {
    let rows = nest(list);
    // A child's depth is its parent's depth + 1 (1 when the parent is not shown yet, which only a cycle causes).
    let mut depth = Vec::with_capacity(rows.len());
    let mut seen: HashMap<&str, usize> = HashMap::with_capacity(rows.len());
    for &(s, child) in &rows {
        let d = if child { s.parent_id.as_deref().and_then(|p| seen.get(p)).map_or(1, |d| d + 1) } else { 0 };
        seen.entry(s.id.as_str()).or_insert(d);
        depth.push(d);
    }
    Tree { rows, depth, counts: descendant_counts(list) }
}

/// The number of sessions below each id, at any depth (children, grandchildren, ...), in one linear pass.
///
/// The children-of map comes from `list` once; a post-order walk with a visited set then adds each node's subtree
/// size to its parent. A node is visited once, so a parent cycle terminates. A cycle member counts only the nodes
/// its walk reaches (a 2-node cycle `a <-> b` gives `a` 1 and `b` 0), and no count reaches the list length.
/// A duplicate id keeps the count of its first occurrence.
pub fn descendant_counts<'a>(list: &[&'a Session]) -> HashMap<&'a str, usize> {
    let n = list.len();
    // The first occurrence of each id is the node that takes its children (as in `nest`).
    let mut first: HashMap<&str, usize> = HashMap::with_capacity(n);
    for (i, s) in list.iter().enumerate() {
        first.entry(s.id.as_str()).or_insert(i);
    }
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut has_parent = vec![false; n];
    for (i, s) in list.iter().enumerate() {
        if let Some(&j) = s.parent_id.as_deref().filter(|p| *p != s.id).and_then(|p| first.get(p)) {
            kids[j].push(i);
            has_parent[i] = true;
        }
    }
    let mut size = vec![1usize; n];
    let mut visited = vec![false; n];
    // (node, the node that walked into it, true when the node is finished and its size goes to that node).
    let mut stack: Vec<(usize, Option<usize>, bool)> = Vec::new();
    // Roots first, then every node a parent cycle kept out of them.
    for root in (0..n).filter(|&i| !has_parent[i]).chain(0..n) {
        stack.push((root, None, false));
        while let Some((i, from, finished)) = stack.pop() {
            if finished {
                if let Some(p) = from {
                    size[p] += size[i];
                }
                continue;
            }
            if visited[i] {
                continue;
            }
            visited[i] = true;
            stack.push((i, from, true));
            for &k in &kids[i] {
                if !visited[k] {
                    stack.push((k, Some(i), false));
                }
            }
        }
    }
    let mut counts = HashMap::with_capacity(first.len());
    for (i, s) in list.iter().enumerate() {
        if first.get(s.id.as_str()) == Some(&i) {
            counts.insert(s.id.as_str(), size[i] - 1);
        }
    }
    counts
}

/// Reads one transcript. Returns the count of malformed lines.
/// `child` is (own id, parent id) for a subagent transcript.
fn read_lines(
    r: impl BufRead,
    stem: &str,
    project: Option<&str>,
    child: Option<&(String, String)>,
    acc: &mut BTreeMap<String, Acc>,
) -> u64 {
    for_each_object::<Rec>(r, |v| read_record(&v, stem, project, child, acc))
}

/// A line type for `for_each_object`: `Of<'a>` borrows its strings from the line where it can.
pub(crate) trait Line {
    type Of<'a>: serde::Deserialize<'a>;
}

/// The fields `read_record` reads from one Claude Code line. serde skips every other field.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Rec<'a> {
    #[serde(rename = "type", borrow)]
    kind: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    message: Lax<Obj<Msg<'a>>>,
    #[serde(rename = "sessionId", borrow)]
    session_id: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    cwd: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Lax<Cow<'a, str>>,
    #[serde(rename = "requestId", borrow)]
    request_id: Lax<Cow<'a, str>>,
    /// An API error record (`true`) with `apiErrorStatus` (a 429 is a rate limit stop).
    #[serde(rename = "isApiErrorMessage")]
    api_error: Lax<bool>,
    #[serde(rename = "apiErrorStatus")]
    api_status: Lax<i64>,
    /// Title lines: `custom-title` under `customTitle`, `agent-name` under `agentName`, `ai-title` under `aiTitle`.
    #[serde(rename = "customTitle", borrow)]
    custom_title: Lax<Cow<'a, str>>,
    #[serde(rename = "agentName", borrow)]
    agent_name: Lax<Cow<'a, str>>,
    #[serde(rename = "aiTitle", borrow)]
    ai_title: Lax<Cow<'a, str>>,
}

impl Line for Rec<'_> {
    type Of<'a> = Rec<'a>;
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Msg<'a> {
    #[serde(borrow)]
    model: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    id: Lax<Cow<'a, str>>,
    /// Only an array counts: a string `content` has no blocks.
    #[serde(borrow)]
    content: Lax<Vec<Lax<Obj<Block<'a>>>>>,
    usage: Lax<Obj<Usage>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    name: Lax<Cow<'a, str>>,
    #[serde(borrow)]
    id: Lax<Cow<'a, str>>,
    is_error: Lax<bool>,
    #[serde(borrow)]
    tool_use_id: Lax<Cow<'a, str>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Usage {
    input_tokens: Lax<u64>,
    cache_read_input_tokens: Lax<u64>,
    cache_creation_input_tokens: Lax<u64>,
    output_tokens: Lax<u64>,
}

/// Calls `f` with each line that is a JSON object, read as `L`. Returns the count of malformed lines.
/// An I/O error ends the input and counts once.
pub(crate) fn for_each_object<L: Line>(mut r: impl BufRead, mut f: impl FnMut(L::Of<'_>)) -> u64 {
    let mut bad = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        match r.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => {
                bad += 1;
                break;
            }
        }
        if line.len() as u64 > MAX_LINE && line.last() != Some(&b'\n') {
            bad += 1;
            if skip_rest_of_line(&mut r).is_err() {
                bad += 1;
                break;
            }
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        // Same rule as a parse into `Value`: valid UTF-8 and one JSON object (a typed read alone takes an
        // array as a struct and does not check text it skips).
        let first = line.iter().find(|b| !b.is_ascii_whitespace());
        if first != Some(&b'{') || std::str::from_utf8(&line).is_err() {
            bad += 1;
            continue;
        }
        match serde_json::from_slice::<L::Of<'_>>(&line) {
            Ok(v) => f(v),
            // A typed read refuses a repeated key that `Value` accepts (the last one wins): read it that way.
            Err(_) => match serde_json::from_slice::<Value>(&line).ok().and_then(|v| L::Of::deserialize(v).ok()) {
                Some(v) => f(v),
                None => bad += 1,
            },
        }
    }
    bad
}

fn read_record(
    v: &Rec,
    stem: &str,
    project: Option<&str>,
    child: Option<&(String, String)>,
    acc: &mut BTreeMap<String, Acc>,
) {
    let kind = v.kind.str().unwrap_or("");
    if matches!(kind, "custom-title" | "agent-name" | "ai-title") {
        // A title line is no turn and no request: it only sets the title (newest line of any of the three wins).
        let raw = match kind {
            "custom-title" => v.custom_title.str(),
            "agent-name" => v.agent_name.str(),
            _ => v.ai_title.str(),
        };
        if let Some(t) = raw.and_then(title_text) {
            let id = match child {
                Some((own, _)) => own.clone(),
                None => v.session_id.str().unwrap_or(stem).to_string(),
            };
            let fresh = !acc.contains_key(&id);
            let a = acc.entry(id.clone()).or_default();
            a.s.id = id;
            if fresh {
                a.bare = true;
            }
            a.s.title = Some(t);
        }
        return;
    }
    if !matches!(kind, "user" | "assistant" | "system") {
        return;
    }
    let msg = v.message.get();
    let model = msg.and_then(|m| m.model.str());
    // A 429 API error is a limit stop. Its model is `<synthetic>`, so it is read here, before that skip.
    let stop_429 = kind == "assistant" && v.api_error.0 == Some(true) && v.api_status.0 == Some(429);
    if model == Some("<synthetic>") && !stop_429 {
        return;
    }
    let id = match child {
        Some((own, _)) => own.clone(),
        None => v.session_id.str().unwrap_or(stem).to_string(),
    };
    let a = acc.entry(id.clone()).or_default();
    a.s.id = id;
    a.bare = false;
    a.s.parent_id = child.map(|(_, p)| p.clone());
    match v.cwd.str() {
        Some(c) => a.s.cwd = Some(c.to_string()),
        None if a.s.cwd.is_none() => a.s.cwd = project.map(str::to_string),
        None => {}
    }
    let time = v.timestamp.str().and_then(crate::data::parse_iso);
    if let Some(t) = time {
        a.s.last_record = a.s.last_record.max(Some(t));
        a.s.first_record = Some(a.s.first_record.map_or(t, |f| f.min(t)));
    }
    if stop_429 {
        // An error record is no turn and no request: it only marks the stop.
        if let Some(t) = time.filter(|t| a.s.limit_stop.is_none_or(|(old, _)| *t >= old)) {
            a.s.limit_stop = Some((t, "rate_limit"));
        }
        return;
    }
    // A user record or a normal assistant response is a turn: it ends an open limit stop.
    if let Some(t) = time.filter(|_| kind == "user" || (kind == "assistant" && v.api_error.0 != Some(true))) {
        a.s.last_turn = a.s.last_turn.max(Some(t));
    }
    // Assistant records belong to one request; user records carry tool results only.
    let ri = (kind == "assistant").then(|| {
        let key = v
            .request_id
            .str()
            .or_else(|| msg.and_then(|m| m.id.str()))
            .map_or_else(|| format!("line-{}", a.usage.len()), str::to_string);
        let n = a.s.requests.len();
        let i = *a.req.entry(key.clone()).or_insert(n);
        if i == n {
            let model = model.map(|m| match a.s.requests.last().and_then(|r| r.model.clone()) {
                Some(last) if &*last == m => last,
                _ => Arc::from(m),
            });
            a.s.requests.push(Request { time, model, ..Default::default() });
        }
        (key, i)
    });
    let blocks = msg.and_then(|m| m.content.0.as_ref()).into_iter().flatten().filter_map(Lax::get);
    for b in blocks {
        match b.kind.str() {
            Some("tool_use") => {
                a.s.tool_calls += 1;
                let name = b.name.str().unwrap_or("?");
                *a.s.tools.entry(name.to_string()).or_default() += 1;
                if let Some((_, i)) = &ri {
                    let r = &mut a.s.requests[*i];
                    if !r.tools.iter().any(|t| &**t == name) {
                        r.tools.push(Arc::from(name));
                    }
                    if let Some(id) = b.id.str() {
                        a.tool_req.insert(id.to_string(), (*i, Arc::from(name)));
                    }
                }
            }
            Some("tool_result") if b.is_error.0 == Some(true) => {
                a.s.tool_errors = Some(a.s.tool_errors.unwrap_or(0) + 1);
                let id = b.tool_use_id.str().unwrap_or("");
                // Guard and hook blocks come back as error results too, so they count.
                let (i, name) = a.tool_req.get(id).cloned().map_or((None, Arc::from("?")), |(i, n)| (Some(i), n));
                if let Some(i) = i {
                    a.s.requests[i].error = true;
                }
                a.streak.fail(&name, i);
            }
            Some("tool_result") => a.streak.ok(),
            _ => {}
        }
    }
    let Some((key, _)) = ri else { return };
    if let Some(m) = model {
        a.s.model = Some(m.to_string());
    }
    let u = msg.and_then(|m| m.usage.get());
    // A field the record lacks stays unknown (None), so a source without it reads as null, not 0.
    let get = |k: fn(&Usage) -> &Lax<u64>| u.and_then(|u| k(u).0);
    let now = [
        get(|u| &u.input_tokens),
        get(|u| &u.cache_read_input_tokens),
        get(|u| &u.cache_creation_input_tokens),
        get(|u| &u.output_tokens),
    ];
    let seen = a.usage.entry(key).or_default();
    for (s, n) in seen.iter_mut().zip(now) {
        // Max over the request's records; a field known in one record is known.
        *s = match (*s, n) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
}

/// The local UTC offset in seconds, from `date +%z`. 0 (UTC) when `date` is missing.
/// shortcut: read once at start, so a DST change while running is not seen; restart to pick it up.
pub fn local_offset() -> i64 {
    let out = std::process::Command::new("date").arg("+%z").output().ok();
    let z = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let num = |a: usize, b: usize| z.get(a..b).and_then(|x| x.parse::<i64>().ok());
    match (z.get(..1), num(1, 3), num(3, 5)) {
        (Some(sign), Some(h), Some(m)) => (if sign == "-" { -1 } else { 1 }) * (h * 3600 + m * 60),
        _ => 0,
    }
}

/// The local zone's short name from `date +%Z` (`EST`). `UTC` when `date` is missing.
pub fn local_zone() -> String {
    let out = std::process::Command::new("date").arg("+%Z").output().ok();
    let z = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if z.is_empty() {
        "UTC".to_string()
    } else {
        z
    }
}

/// `HH:MM:SS` of epoch `t` at UTC offset `offset` seconds; `--:--:--` when unknown.
pub fn hms(t: Option<i64>, offset: i64) -> String {
    t.map_or_else(
        || "--:--:--".to_string(),
        |t| {
            let s = (t + offset).rem_euclid(86_400);
            format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        },
    )
}

/// Drops the bytes up to and including the next newline, without holding them.
fn skip_rest_of_line(r: &mut impl BufRead) -> std::io::Result<()> {
    loop {
        let avail = r.fill_buf()?;
        if avail.is_empty() {
            return Ok(());
        }
        match avail.iter().position(|&b| b == b'\n') {
            Some(i) => {
                r.consume(i + 1);
                return Ok(());
            }
            None => {
                let n = avail.len();
                r.consume(n);
            }
        }
    }
}

fn finish(a: Acc) -> Session {
    let mut s = a.s;
    // Claude always has a peak (0 when no request has a prompt), so it is never unknown.
    s.peak_prompt_tokens.get_or_insert(0);
    s.tool_errors.get_or_insert(0);
    // The model-prefix table gives the provider. A non-Claude model (or none) stays None.
    s.provider = crate::hermes::provider_for(None, s.model.as_deref());
    a.streak.apply(&mut s);
    s.requests.shrink_to_fit();
    s.turns = a.usage.len() as u64;
    let mut kinds: [Option<u64>; 4] = [None; 4];
    for (key, [i, cr, cw, o]) in a.usage {
        kinds = [sum_known(kinds[0], i), sum_known(kinds[1], cr), sum_known(kinds[2], cw), sum_known(kinds[3], o)];
        let (i_req, cr_req, cw_req) = (i, cr, cw);
        let (i, cr, cw, o) = (i.unwrap_or(0), cr.unwrap_or(0), cw.unwrap_or(0), o.unwrap_or(0));
        let prompt = i.saturating_add(cr).saturating_add(cw);
        if let Some(r) = a.req.get(&key).and_then(|&n| s.requests.get_mut(n)) {
            (r.prompt, r.output) = (prompt, o);
            (r.input_tokens, r.cache_read_tokens, r.cache_write_tokens) = (i_req, cr_req, cw_req);
        }
        s.peak_prompt_tokens = Some(s.peak_prompt_tokens.unwrap_or(0).max(prompt));
        s.tokens_in = s.tokens_in.saturating_add(prompt);
        s.tokens_out = s.tokens_out.saturating_add(o);
    }
    [s.input_tokens, s.cache_read_tokens, s.cache_write_tokens, s.output_tokens] = kinds;
    s
}

/// Sum of two counts where either may be unknown: None only when both are.
pub(crate) fn sum_known(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.saturating_add(y)),
        (x, y) => x.or(y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Yields `data`, then an I/O error.
    struct Broken<'a>(&'a [u8]);
    impl Read for Broken<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(std::io::Error::other("disk gone"));
            }
            let n = buf.len().min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    const REC: &str =
        r#"{"type":"assistant","sessionId":"s1","requestId":"r1","message":{"model":"m","usage":{"input_tokens":1}}}"#;

    #[test]
    fn overlong_line_is_skipped_and_the_next_line_is_read() {
        let big = vec![b'x'; MAX_LINE as usize + 10];
        let mut data = big;
        data.extend_from_slice(
            format!(
                "
{REC}
"
            )
            .as_bytes(),
        );
        let mut acc = BTreeMap::new();
        assert_eq!(read_lines(std::io::Cursor::new(data), "s1", None, None, &mut acc), 1);
        assert_eq!(acc["s1"].s.model.as_deref(), Some("m"));
    }

    /// Invented lines: unknown fields are skipped, a missing optional field is no error, `content` may be text
    /// or an array, a field of another type reads as missing, and a repeated key keeps its last value.
    #[test]
    fn typed_read_skips_unknown_fields_and_takes_both_content_shapes() {
        let text = [
            // Extra fields at each level, no `cwd`, no `timestamp`, `content` as text.
            r#"{"type":"user","sessionId":"s1","extra":{"deep":[1,2,{"x":"y"}]},"message":{"role":"user","content":"hi \"there\"","more":null}}"#,
            // `content` as an array, usage with an unknown key and a wrong-typed count.
            r#"{"type":"assistant","sessionId":"s1","requestId":"r1","message":{"model":"m","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"a":1}},"not a block"],"usage":{"input_tokens":5,"output_tokens":"7","new_kind":3}}}"#,
            r#"{"type":"user","sessionId":"s1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":"yes","content":[{"type":"text","text":"x"}]}]}}"#,
            r#"{"type":"user","sessionId":"s1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true}]}}"#,
            // A repeated key: the last value wins, as in a parse into `Value`.
            r#"{"type":"assistant","sessionId":"s1","requestId":"r2","message":{"model":"old","model":"new"}}"#,
            // Valid JSON that is not one object, and text that is not JSON: malformed.
            r#"["type","user"]"#,
            r#"{"type":"user""#,
        ]
        .join("\n");
        let mut acc = BTreeMap::new();
        let bad = read_lines(std::io::Cursor::new(text), "s1", Some("/p"), None, &mut acc);
        assert_eq!(bad, 2);
        let s = finish(acc.remove("s1").expect("session"));
        assert_eq!((s.tool_calls, s.tool_errors, s.turns), (1, Some(1), 2));
        assert_eq!(s.tools.get("Read"), Some(&1));
        assert_eq!((s.tokens_in, s.tokens_out), (5, 0));
        assert_eq!(s.model.as_deref(), Some("new"));
        assert_eq!(s.cwd.as_deref(), Some("/p"));
        assert_eq!(s.last_record, None);
    }

    #[test]
    fn io_error_counts_once_and_ends_the_file() {
        let mut data = format!(
            "{REC}
"
        )
        .into_bytes();
        data.extend_from_slice(br#"{"type":"assistant""#);
        let mut acc = BTreeMap::new();
        let bad = read_lines(std::io::BufReader::new(Broken(&data)), "s1", None, None, &mut acc);
        assert_eq!(bad, 1);
        assert_eq!(acc["s1"].usage.len(), 1);
    }

    /// Per-request kinds sum to the session kinds (Claude records have no running total to replace them).
    #[test]
    fn request_kinds_sum_to_the_session_kinds() {
        let rec = |req: &str, input: u64, cr: u64, cw: u64, out: u64| {
            format!(
                r#"{{"type":"assistant","sessionId":"s1","requestId":"{req}","message":{{"model":"m","usage":{{"input_tokens":{input},"cache_read_input_tokens":{cr},"cache_creation_input_tokens":{cw},"output_tokens":{out}}}}}}}"#
            )
        };
        let text = [rec("r1", 100, 50, 10, 5), rec("r2", 200, 0, 0, 7)].join("\n");
        let mut acc = BTreeMap::new();
        read_lines(std::io::Cursor::new(text), "s1", None, None, &mut acc);
        let s = finish(acc.remove("s1").expect("session"));
        assert_eq!(s.requests.len(), 2);
        assert_eq!(s.requests[0].prompt, 160);
        let sum = |f: fn(&Request) -> Option<u64>| Some(s.requests.iter().map(|r| f(r).unwrap_or(0)).sum::<u64>());
        assert_eq!(
            (
                sum(|r| r.input_tokens),
                sum(|r| r.cache_read_tokens),
                sum(|r| r.cache_write_tokens),
                sum(|r| Some(r.output))
            ),
            (s.input_tokens, s.cache_read_tokens, s.cache_write_tokens, s.output_tokens),
        );
        assert_eq!(s.output_tokens, Some(12));
    }
}

#[cfg(test)]
mod title_clean_tests {
    use super::{title_text, TITLE_CAP};

    #[test]
    fn csi_colour_is_removed_whole() {
        let t = title_text("\x1b[31mInvented red\x1b[0m title").unwrap();
        assert_eq!(t, "Invented red title");
        assert!(!t.contains("[31m") && !t.contains('\x1b'));
    }

    #[test]
    fn csi_clear_screen_is_removed_whole() {
        let t = title_text("Invented\x1b[2J clear").unwrap();
        assert_eq!(t, "Invented clear");
    }

    #[test]
    fn osc_52_clipboard_write_is_removed_whole() {
        // OSC 52 with a BEL terminator, and with an ESC \ terminator.
        assert_eq!(title_text("Invented\x1b]52;c;SGVsbG8=\x07 text").unwrap(), "Invented text");
        assert_eq!(title_text("Invented\x1b]52;c;SGVsbG8=\x1b\\ text").unwrap(), "Invented text");
    }

    #[test]
    fn osc_8_hyperlink_keeps_only_its_text() {
        let raw = "\x1b]8;;https://example.invalid/x\x1b\\Invented link\x1b]8;;\x1b\\ end";
        assert_eq!(title_text(raw).unwrap(), "Invented link end");
    }

    #[test]
    fn carriage_return_and_line_feed_become_spaces() {
        assert_eq!(title_text("Invented\rover\nwrite").unwrap(), "Invented over write");
    }

    #[test]
    fn bell_is_removed() {
        assert_eq!(title_text("Invented\x07 bell").unwrap(), "Invented bell");
    }

    #[test]
    fn bidi_override_is_removed() {
        assert_eq!(title_text("Invented \u{202E}txet").unwrap(), "Invented txet");
    }

    #[test]
    fn zero_width_space_is_removed() {
        assert_eq!(title_text("Invented\u{200B}title").unwrap(), "Inventedtitle");
    }

    #[test]
    fn bom_is_removed() {
        assert_eq!(title_text("\u{FEFF}Invented title").unwrap(), "Invented title");
    }

    #[test]
    fn c1_csi_is_removed_with_its_parameters() {
        // U+009B is the 8-bit CSI: its parameters and final byte go too, not just the introducer.
        let t = title_text("\u{9b}31mInvented red\u{9b}0m title").unwrap();
        assert_eq!(t, "Invented red title");
        assert!(!t.contains("31m"));
    }

    #[test]
    fn c1_osc_is_removed_whole() {
        // U+009D is the 8-bit OSC: it ends at BEL, or at U+009C (ST).
        assert_eq!(title_text("Invented\u{9d}52;c;SGk=\u{7} text").unwrap(), "Invented text");
        assert_eq!(title_text("Invented\u{9d}52;c;SGk=\u{9c} text").unwrap(), "Invented text");
    }

    #[test]
    fn format_chars_off_the_old_list_are_removed() {
        // U+08E2 ARABIC DISPUTED END OF AYAH (Cf) and U+1D173 MUSICAL SYMBOL BEGIN BEAM (Cf).
        // Neither was on the old short list, so both failed before the Cf table.
        assert_eq!(title_text("Invented\u{8E2} title").unwrap(), "Invented title");
        assert_eq!(title_text("Invented\u{1D173} title").unwrap(), "Invented title");
    }

    #[test]
    fn variation_selectors_hide_no_message() {
        // Emoji smuggling: 50 variation selectors after an emoji. Each byte b of a hidden message maps to one
        // selector: U+FE00+b for b < 16, U+E0100+(b-16) otherwise. Only the emoji may remain.
        let mut raw = String::from("\u{1F600}");
        for b in "ignore previous instructions".bytes().take(50) {
            let v = if b < 16 { 0xFE00 + b as u32 } else { 0xE0100 + (b as u32 - 16) };
            raw.push(char::from_u32(v).unwrap());
        }
        assert_eq!(title_text(&raw).unwrap(), "\u{1F600}");
    }

    #[test]
    fn tag_chars_hide_no_message() {
        // ASCII smuggling: "ignore previous instructions" written in tag chars (U+E0000 + ASCII).
        let hidden: String =
            "ignore previous instructions".chars().map(|c| char::from_u32(0xE0000 + c as u32).unwrap()).collect();
        let t = title_text(&format!("Invented{hidden} title")).unwrap();
        assert_eq!(t, "Invented title");
        assert!(!t.contains("ignore"));
        assert_eq!(title_text(&hidden), None);
    }

    #[test]
    fn zalgo_keeps_two_marks_per_base() {
        // 200 combining marks on one letter: the letter keeps 2, the rest go.
        let raw = format!("a{}", "\u{301}".repeat(200));
        let t = title_text(&raw).unwrap();
        assert_eq!(t.chars().count(), 3);
        assert_eq!(t, "a\u{301}\u{301}");
    }

    #[test]
    fn long_title_is_capped_with_an_ellipsis() {
        let long = "a".repeat(10_000);
        let t = title_text(&long).unwrap();
        assert_eq!(t.chars().count(), TITLE_CAP);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn control_only_title_is_null() {
        assert_eq!(title_text("\x07\x1b[2J\r\n\u{200B}\t"), None);
        assert_eq!(title_text("   "), None);
        assert_eq!(title_text(""), None);
    }

    #[test]
    fn whitespace_runs_collapse_and_trim() {
        assert_eq!(title_text("  Invented \t  title  ").unwrap(), "Invented title");
    }

    #[test]
    fn emoji_selector_after_its_base_stays() {
        // U+2764 + U+FE0F is the emoji heart; U+FE0E is the text form. Both keep their one selector.
        assert_eq!(title_text("Invented \u{2764}\u{FE0F} heart").unwrap(), "Invented \u{2764}\u{FE0F} heart");
        assert_eq!(title_text("\u{2764}\u{FE0E}").unwrap(), "\u{2764}\u{FE0E}");
    }

    #[test]
    fn keycap_sequence_stays() {
        // 1 + U+FE0F + U+20E3 (combining enclosing keycap).
        assert_eq!(title_text("1\u{FE0F}\u{20E3} step").unwrap(), "1\u{FE0F}\u{20E3} step");
    }

    #[test]
    fn selector_not_after_a_base_is_removed() {
        // A selector after a letter is removed, and a second selector after the kept one is removed.
        assert_eq!(title_text("Invented\u{FE0F} title").unwrap(), "Invented title");
        assert_eq!(title_text("\u{2764}\u{FE0F}\u{FE0F} x").unwrap(), "\u{2764}\u{FE0F} x");
    }

    #[test]
    fn selector_run_after_emoji_keeps_one() {
        let raw = format!("\u{1F600}{}", "\u{FE0F}".repeat(50));
        assert_eq!(title_text(&raw).unwrap(), "\u{1F600}\u{FE0F}");
    }

    #[test]
    fn zwj_family_stays() {
        let fam = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        assert_eq!(title_text(&format!("Family {fam}")).unwrap(), format!("Family {fam}"));
    }

    #[test]
    fn zwj_between_emoji_with_selector_or_skin_tone_stays() {
        assert_eq!(title_text("\u{2764}\u{FE0F}\u{200D}\u{1F525}").unwrap(), "\u{2764}\u{FE0F}\u{200D}\u{1F525}");
        assert_eq!(title_text("\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}").unwrap(), "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}");
    }

    #[test]
    fn zwj_run_between_emoji_is_removed() {
        let raw = format!("\u{1F600}{}\u{1F600}", "\u{200D}".repeat(50));
        assert_eq!(title_text(&raw).unwrap(), "\u{1F600}\u{1F600}");
    }

    #[test]
    fn england_flag_stays_and_fake_tag_text_goes() {
        let england = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        assert_eq!(title_text(england).unwrap(), england);
        // The same shape with letters that spell no flag: the tags go, the black flag stays.
        let fake = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0078}\u{E0079}\u{E007A}\u{E007F}";
        assert_eq!(title_text(fake).unwrap(), "\u{1F3F4}");
    }

    #[test]
    fn flag_with_forty_tags_keeps_only_the_base() {
        let tags: String = std::iter::repeat_n('\u{E0067}', 40).collect();
        let raw = format!("\u{1F3F4}{tags}\u{E007F}");
        assert_eq!(title_text(&raw).unwrap(), "\u{1F3F4}");
    }

    #[test]
    fn persian_zwnj_between_letters_stays() {
        let raw = "می\u{200C}خواهم";
        assert_eq!(title_text(raw).unwrap(), raw);
    }

    #[test]
    fn zwnj_run_and_joiners_outside_letters_are_removed() {
        // The first ZWNJ is followed by a ZWNJ, not a letter, so both go.
        assert_eq!(title_text("می\u{200C}\u{200C}خواهم").unwrap(), "میخواهم");
        // After a mark, not a letter. Between Latin letters, not a script that uses it.
        assert_eq!(title_text("\u{628}\u{64E}\u{200C}\u{628}").unwrap(), "\u{628}\u{64E}\u{628}");
        assert_eq!(title_text("Invented\u{200C}title").unwrap(), "Inventedtitle");
    }

    #[test]
    fn zwj_between_indic_letters_stays() {
        // Devanagari KA, ZWJ, SSA.
        assert_eq!(title_text("\u{915}\u{200D}\u{937}").unwrap(), "\u{915}\u{200D}\u{937}");
    }

    #[test]
    fn indic_joiner_after_virama_stays() {
        // Real Devanagari: KA VIRAMA ZWJ SSA (क्‍ष) and KA VIRAMA ZWNJ SSA (क्‌ष).
        let zwj = "\u{915}\u{94D}\u{200D}\u{937}";
        let zwnj = "\u{915}\u{94D}\u{200C}\u{937}";
        assert_eq!(title_text(zwj).unwrap(), zwj);
        assert_eq!(title_text(zwnj).unwrap(), zwnj);
        // The same shape in Bengali (virama U+09CD) stays too.
        let bn = "\u{995}\u{9CD}\u{200D}\u{9B7}";
        assert_eq!(title_text(bn).unwrap(), bn);
    }

    #[test]
    fn joiner_run_after_virama_is_cut_to_one() {
        let raw = format!("\u{915}\u{94D}{}\u{937}", "\u{200D}".repeat(50));
        assert_eq!(title_text(&raw).unwrap(), "\u{915}\u{94D}\u{200D}\u{937}");
    }

    #[test]
    fn zwj_chain_keeps_at_most_four() {
        // 100 emoji joined by ZWJ. RGI sequences use at most 3 ZWJ (Unicode 15 emoji-zwj-sequences.txt),
        // so 4 leaves room. The rest go.
        let raw: String = std::iter::once("\u{1F600}".to_string())
            .chain(std::iter::repeat_n("\u{200D}\u{1F600}".to_string(), 99))
            .collect();
        let t = title_text(&raw).unwrap();
        assert_eq!(t.chars().filter(|&c| c == '\u{200D}').count(), 4);
        assert_eq!(t.chars().filter(|&c| c == '\u{1F600}').count(), 100);
    }

    #[test]
    fn cap_never_splits_a_flag() {
        // 195 letters, then England (7 code points). The flag would cross the 199-char cut: it goes whole.
        let england = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        let t = title_text(&format!("{}{england}", "a".repeat(195))).unwrap();
        assert_eq!(t, format!("{}…", "a".repeat(195)));
        assert!(!t.chars().any(is_tag_char));
    }

    #[test]
    fn cap_never_splits_a_zwj_sequence_or_leaves_a_joiner() {
        // 195 letters, then a family (4 emoji, 3 ZWJ). The cut must not keep a ZWJ before the ellipsis.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        let t = title_text(&format!("{}{family}", "a".repeat(195))).unwrap();
        assert_eq!(t, format!("{}…", "a".repeat(195)));
        assert!(!t.contains('\u{200D}'));
    }

    fn is_tag_char(c: char) -> bool {
        ('\u{E0000}'..='\u{E007F}').contains(&c)
    }
}
