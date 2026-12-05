//! `loopview --check --usage`: measures the usage numbers the viewer shows.
//! Window echo: each shown window (percent and reset) equals the newest snapshot in its source. Parse accuracy
//! (Codex only): each session's token total against `threads.tokens_used` in Codex's own sqlite. Read only.
//! Prints numbers only: no ids, paths or titles. Exit 1 only on a parse error, never on a low number.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde::Deserialize;
use serde_json::Value;

use crate::codex;
use crate::data;
use crate::hooks;
use crate::ratelimit::{self, RateLimits, Window};

/// A session counts as within when its total differs from `tokens_used` by at most this share of `tokens_used`.
const TOL: f64 = 0.01;

/// A session whose last record is this recent (seconds) counts as live: Codex may not have written its total yet.
const LIVE_SECS: i64 = 600;

/// Printed for Hermes: its usage comes from the same state.db that loopview reads, so it is no second count.
pub const HERMES_LINE: &str = "hermes: same source, not independent";
/// Printed for Claude Code: no second count of its tokens exists on disk.
pub const CLAUDE_LINE: &str = "claude-code: no independent source";

/// `tokens_used` as Codex defines it, printed with the numbers so the comparison is read as like with like.
pub const TOKENS_USED_DEF: &str =
    "tokens_used = input (cached included) + output (reasoning included) of the last token_count total";

/// Window echo counts: windows whose shown value equals the newest snapshot, and all compared windows.
#[derive(Debug, Default, PartialEq)]
pub struct Echo {
    pub matched: u64,
    pub total: u64,
}

/// Parse accuracy counts over the sessions that have a `tokens_used` above zero.
#[derive(Debug, Default, PartialEq)]
pub struct Parity {
    pub compared: u64,
    pub within: u64,
    pub loopview_sum: u64,
    pub db_sum: u64,
    /// Sessions with no row in the Codex db. Not compared.
    pub missing: u64,
    /// Live sessions (last record under 10 minutes old) whose total is not in the db yet. Not compared, not a miss.
    pub live_unwritten: u64,
}

#[derive(Deserialize)]
struct Thread {
    id: String,
    tokens_used: i64,
}

/// The two fixed lines for the sources that have no independent count.
pub fn source_lines() -> [&'static str; 2] {
    [HERMES_LINE, CLAUDE_LINE]
}

/// Same shown value as the viewer prints (percent to whole number, same reset time). The window is read at `now`.
fn same(shown: Option<&Window>, expected: &Window) -> bool {
    shown.is_some_and(|s| {
        format!("{:.0}", s.used_percent) == format!("{:.0}", expected.used_percent) && s.resets_at == expected.resets_at
    })
}

/// Compares the shown snapshot of each source with its expected snapshot, slot by slot. Both are read at `now`.
pub fn echo(shown: &BTreeMap<&str, RateLimits>, expected: &BTreeMap<&str, RateLimits>, now: i64) -> Echo {
    let mut out = Echo::default();
    for (src, exp) in expected {
        let exp = exp.at(now);
        let got = shown.get(src).map(|s| s.at(now));
        let pairs = [
            (&exp.primary, got.as_ref().and_then(|s| s.primary.as_ref())),
            (&exp.secondary, got.as_ref().and_then(|s| s.secondary.as_ref())),
        ];
        for (want, have) in pairs {
            let Some(want) = want else { continue };
            out.total += 1;
            if same(have, want) {
                out.matched += 1;
            }
        }
    }
    out
}

/// Parse accuracy: `sessions` are (loopview total, id, live) and `db` maps id to `tokens_used`. A live session
/// whose total is not in the db yet (no row, or a different total) is `live_unwritten`: Codex has not written it.
pub fn parity(sessions: &[(String, u64, bool)], db: &HashMap<String, i64>) -> Parity {
    let mut out = Parity::default();
    for (id, lv, live) in sessions {
        match db.get(id) {
            Some(&d) if d > 0 => {
                let d = d as u64;
                if *live && lv.abs_diff(d) as f64 > TOL * d as f64 {
                    out.live_unwritten += 1;
                    continue;
                }
                out.compared += 1;
                out.loopview_sum += lv;
                out.db_sum += d;
                if lv.abs_diff(d) as f64 <= TOL * d as f64 {
                    out.within += 1;
                }
            }
            Some(_) => {}
            None if *live => out.live_unwritten += 1,
            None => out.missing += 1,
        }
    }
    out
}

/// The `tokens_used` rows from sqlite3 JSON output. Empty output (zero rows) is an empty map.
pub fn parse_threads(bytes: &[u8]) -> Result<HashMap<String, i64>, String> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(HashMap::new());
    }
    let rows: Vec<Thread> = serde_json::from_slice(bytes).map_err(|e| format!("unreadable codex rows: {e}"))?;
    Ok(rows.into_iter().map(|t| (t.id, t.tokens_used)).collect())
}

/// Newest statusline snapshot in the events file and its rotated `.1` copy. A second scan, separate from the viewer's.
fn newest_claude(path: &Path) -> Option<RateLimits> {
    let mut rotated = path.as_os_str().to_owned();
    rotated.push(".1");
    let mut best: Option<RateLimits> = None;
    for p in [PathBuf::from(rotated), path.to_path_buf()] {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if v.get("event").and_then(Value::as_str) != Some(hooks::STATUSLINE) {
                continue;
            }
            let Some(time) = v.get("time").and_then(Value::as_i64) else { continue };
            let Some(r) = v.get("rate_limits").and_then(|r| ratelimit::from_payload(r, time)) else { continue };
            if best.as_ref().is_none_or(|b| time >= b.time) {
                best = Some(r);
            }
        }
    }
    best
}

/// Newest `token_count` rate-limit snapshot over every Codex rollout under `dir`, by record time.
fn newest_codex(dir: &Path) -> Option<RateLimits> {
    let mut files = Vec::new();
    jsonl_files(dir, 0, &mut files);
    // Fixed order: by path. On equal record times the later file, then the later record, wins.
    files.sort();
    let mut best: Option<RateLimits> = None;
    for f in files {
        let Ok(file) = std::fs::File::open(&f) else { continue };
        for line in std::io::BufRead::lines(std::io::BufReader::new(file)).map_while(Result::ok) {
            if !line.contains("rate_limits") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(t) = v.get("timestamp").and_then(Value::as_str).and_then(data::parse_iso) else { continue };
            let Some(r) = v.pointer("/payload/rate_limits").and_then(|r| ratelimit::from_payload(r, t)) else {
                continue;
            };
            if best.as_ref().is_none_or(|b| t >= b.time) {
                best = Some(r);
            }
        }
    }
    best
}

/// `*.jsonl` under `dir`, three levels deep like the viewer's Codex reader. Symlinks are skipped.
fn jsonl_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() && depth < 4 {
            jsonl_files(&p, depth + 1, out);
        } else if t.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

/// The newest `state_<n>.sqlite` next to the sessions folder (Codex keeps its thread table there).
fn codex_db(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir.parent()?)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n: u64 = name.strip_prefix("state_")?.strip_suffix(".sqlite")?.parse().ok()?;
            Some((n, e.path()))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, p)| p)
}

/// Reads `id` and `tokens_used` from the threads table, read only. A db that cannot be read is an error.
fn read_threads(db: &Path) -> Result<HashMap<String, i64>, String> {
    let path = db.display().to_string().replace('%', "%25").replace('?', "%3F").replace('#', "%23").replace(' ', "%20");
    let out = Command::new("sqlite3")
        .args(["-readonly", "-json"])
        .arg(format!("file:{path}?mode=ro"))
        .arg("SELECT id, tokens_used FROM threads")
        .output()
        .map_err(|e| format!("cannot run sqlite3: {e}"))?;
    if !out.status.success() {
        return Err("sqlite3 could not read the codex db".to_string());
    }
    parse_threads(&out.stdout)
}

fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        "no data".to_string()
    } else {
        format!("{:.1}%", part as f64 * 100.0 / whole as f64)
    }
}

/// Target status of one metric: no data, on target, or below target.
fn verdict(ok: Option<bool>) -> &'static str {
    match ok {
        None => "no data",
        Some(true) => "on target",
        Some(false) => "below target",
    }
}

/// The window echo line. Target 100%. Same source: a second reader of the same file, not a second count.
pub fn echo_line(e: &Echo) -> String {
    let ok = (e.total > 0).then_some(e.matched == e.total);
    format!(
        "window echo: {}/{} match ({}), target 100%: {}, same source, not independent",
        e.matched,
        e.total,
        percent(e.matched, e.total),
        verdict(ok)
    )
}

/// The Codex lines. Same source: `tokens_used` is Codex's running total, which loopview also reads, so these lines
/// show that loopview reads that total. They are not an accuracy figure. Plus the sessions with no db row and the live
/// sessions Codex has not written yet.
pub fn parity_lines(p: &Parity) -> Vec<String> {
    let ratio = (p.db_sum > 0).then(|| p.loopview_sum as f64 / p.db_sum as f64);
    vec![
        format!(
            "codex parse: {}/{} sessions within 1% of Codex tokens_used ({}), same source, not independent",
            p.within,
            p.compared,
            percent(p.within, p.compared)
        ),
        format!(
            "codex token ratio (loopview / tokens_used): {}, same source, not independent",
            ratio.map_or("no data".to_string(), |r| format!("{r:.3}"))
        ),
        format!("codex sessions with no db row: {}", p.missing),
        format!("codex sessions live, db not written yet: {} (not counted)", p.live_unwritten),
    ]
}

/// The per-response sums over all Codex sessions, as a share of their running totals. A report: no target, never a
/// failure. It is independent of the running total: the per-request records alone.
pub fn records_line(records: u64, total: u64) -> String {
    let share =
        if total == 0 { "no data".to_string() } else { format!("{:.1}%", records as f64 * 100.0 / total as f64) };
    format!("codex per-response sum: {share} of the running total (per-request rows explain this share; compaction removes the rest)")
}

/// `--check --usage`: prints the numbers and returns the exit code (1 only on a parse error).
pub fn run(now: i64) -> ExitCode {
    let codex_dir = codex::default_dir();
    let events = hooks::events_path();
    let ingest = codex::read_dir(&codex_dir);

    let mut shown = BTreeMap::new();
    if let Some(r) = hooks::read_statusline(&events).rate_limits {
        shown.insert("claude", r);
    }
    if let Some(r) = ingest.rate_limits.get(codex::SOURCE) {
        shown.insert("codex", r.clone());
    }
    let mut expected = BTreeMap::new();
    if let Some(r) = newest_claude(&events) {
        expected.insert("claude", r);
    }
    if let Some(r) = newest_codex(&codex_dir) {
        expected.insert("codex", r);
    }
    println!("{}", echo_line(&echo(&shown, &expected, now)));

    let mut code = ExitCode::SUCCESS;
    match codex_db(&codex_dir) {
        None => println!("codex parse: no codex db"),
        Some(db) => match read_threads(&db) {
            Err(msg) => {
                eprintln!("loopview: parse error: {msg}");
                code = ExitCode::FAILURE;
            }
            Ok(map) => {
                let sessions: Vec<(String, u64, bool)> = ingest
                    .sessions
                    .iter()
                    .map(|s| {
                        let live = s.last_record.is_some_and(|t| now - t < LIVE_SECS);
                        (s.id.clone(), s.tokens_in + s.tokens_out, live)
                    })
                    .collect();
                for line in parity_lines(&parity(&sessions, &map)) {
                    println!("{line}");
                }
                let records: u64 =
                    ingest.sessions.iter().map(|s| s.requests.iter().map(|r| r.prompt + r.output).sum::<u64>()).sum();
                let total: u64 = ingest.sessions.iter().map(|s| s.tokens_in + s.tokens_out).sum();
                println!("{}", records_line(records, total));
                println!("{TOKENS_USED_DEF}");
            }
        },
    }
    for line in source_lines() {
        println!("{line}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(used: f64, resets: Option<i64>) -> Window {
        Window {
            used_percent: used,
            window_minutes: Some(300),
            resets_at: resets,
            stale: false,
            provider: None,
            tool: None,
            observed_at: None,
            age_s: None,
        }
    }

    fn snap(used: f64, resets: i64) -> RateLimits {
        RateLimits { time: 1_000, primary: Some(win(used, Some(resets))), secondary: None, reached: None, plan: None }
    }

    fn map(items: Vec<(&'static str, RateLimits)>) -> BTreeMap<&'static str, RateLimits> {
        items.into_iter().collect()
    }

    #[test]
    fn echo_matches_when_percent_and_reset_are_equal() {
        let shown = map(vec![("codex", snap(20.0, 5_000))]);
        let exp = map(vec![("codex", snap(20.2, 5_000))]);
        assert_eq!(echo(&shown, &exp, 1_000), Echo { matched: 1, total: 1 });
    }

    #[test]
    fn echo_mismatch_on_percent_or_reset_is_counted() {
        let exp = map(vec![("codex", snap(21.0, 5_000))]);
        assert_eq!(echo(&map(vec![("codex", snap(20.0, 5_000))]), &exp, 1_000), Echo { matched: 0, total: 1 });
        assert_eq!(echo(&map(vec![("codex", snap(21.0, 6_000))]), &exp, 1_000), Echo { matched: 0, total: 1 });
        assert_eq!(echo(&BTreeMap::new(), &exp, 1_000), Echo { matched: 0, total: 1 });
    }

    #[test]
    fn parity_within_one_percent_and_outside() {
        let db: HashMap<String, i64> =
            [("a", 1_000), ("b", 1_000), ("c", 0)].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let sessions = vec![
            ("a".to_string(), 1_005, false), // 0.5 % off: within
            ("b".to_string(), 1_020, false), // 2 % off: outside
            ("c".to_string(), 7, false),     // db zero: not compared
            ("d".to_string(), 7, false),     // no db row
        ];
        let p = parity(&sessions, &db);
        assert_eq!(
            p,
            Parity { compared: 2, within: 1, loopview_sum: 2_025, db_sum: 2_000, missing: 1, live_unwritten: 0 }
        );
        assert_eq!(percent(p.within, p.compared), "50.0%");
    }

    /// A live session that Codex has not written to its db yet is named, not counted as a miss. A live session that
    /// matches is compared like any other.
    #[test]
    fn live_session_not_yet_in_the_db_is_named_not_a_miss() {
        let db: HashMap<String, i64> =
            [("a", 1_000), ("b", 1_000)].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let sessions = vec![
            ("a".to_string(), 400, true),   // live, db behind: not written yet
            ("b".to_string(), 1_000, true), // live, matches: compared
            ("c".to_string(), 90, true),    // live, no db row yet
            ("d".to_string(), 90, false),   // ended, no db row: missing
        ];
        let p = parity(&sessions, &db);
        assert_eq!(
            p,
            Parity { compared: 1, within: 1, loopview_sum: 1_000, db_sum: 1_000, missing: 1, live_unwritten: 2 }
        );
        assert!(parity_lines(&p).iter().any(|l| l == "codex sessions live, db not written yet: 2 (not counted)"));
    }

    #[test]
    fn parse_threads_reads_rows_and_rejects_bad_json() {
        let ok = parse_threads(br#"[{"id":"t1","tokens_used":42}]"#).expect("rows");
        assert_eq!(ok.get("t1"), Some(&42));
        assert!(parse_threads(b"").expect("empty").is_empty());
        assert!(parse_threads(b"[{oops").is_err());
    }

    #[test]
    fn source_lines_are_fixed() {
        assert_eq!(source_lines(), ["hermes: same source, not independent", "claude-code: no independent source"]);
    }

    #[test]
    fn equal_times_take_the_later_record() {
        let dir = std::env::temp_dir().join(format!("loopview-usage-tie-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("events.jsonl");
        let line = |used: f64| {
            format!(
                r#"{{"time":2000,"event":"statusline","session":"s1","rate_limits":{{"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":5000}},"secondary":null}}}}"#
            )
        };
        std::fs::write(&path, [line(11.0), line(22.0)].join("\n") + "\n").expect("write");
        let got = newest_claude(&path).expect("snapshot");
        assert_eq!(got.primary.map(|w| w.used_percent), Some(22.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn metric_lines_state_target_and_independence() {
        let e = Echo { matched: 2, total: 2 };
        assert!(echo_line(&e).contains("target 100%: on target, same source, not independent"));
        assert!(echo_line(&Echo { matched: 1, total: 2 }).contains("target 100%: below target"));
        assert!(echo_line(&Echo::default()).contains("target 100%: no data"));
        let p = Parity { compared: 100, within: 88, loopview_sum: 1005, db_sum: 1000, missing: 0, live_unwritten: 0 };
        let lines = parity_lines(&p);
        assert!(lines[0].contains("within 1% of Codex tokens_used (88.0%), same source, not independent"));
        assert!(lines[1].contains("1.005, same source, not independent"));
        assert!(!lines.iter().any(|l| l.contains("target 99%") || l.contains("on target")));
        assert_eq!(records_line(900, 1000), "codex per-response sum: 90.0% of the running total (per-request rows explain this share; compaction removes the rest)");
        assert_eq!(records_line(0, 0), "codex per-response sum: no data of the running total (per-request rows explain this share; compaction removes the rest)");
    }

    #[test]
    fn newest_claude_snapshot_wins_by_time() {
        let dir = std::env::temp_dir().join(format!("loopview-usage-claude-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("events.jsonl");
        let line = |t: i64, used: f64| {
            format!(
                r#"{{"time":{t},"event":"statusline","session":"s1","rate_limits":{{"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":5000}},"secondary":null}}}}"#
            )
        };
        std::fs::write(&path, [line(2_000, 30.0), line(1_500, 10.0)].join("\n") + "\n").expect("write");
        let got = newest_claude(&path).expect("snapshot");
        assert_eq!((got.time, got.primary.map(|w| w.used_percent)), (2_000, Some(30.0)));
        let _ = std::fs::remove_file(&path);
    }
}
