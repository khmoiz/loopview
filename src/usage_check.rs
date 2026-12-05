//! `loopview --check --usage`: measures the usage numbers the viewer shows.
//! Window echo: each shown window (percent and reset) equals the newest snapshot in its source. Parse accuracy
//! (Codex only): each session's token total against `threads.tokens_used` in Codex's own sqlite. Read only.
//! Prints numbers only: no ids, paths or titles. Exit 1 only on a parse error, never on a low number.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde::Deserialize;
use serde_json::Value;

use crate::claude::{self, Session, Source};
use crate::codex;
use crate::data;
use crate::hooks;
use crate::ratelimit::{self, window_groups, window_kind, RateLimits, Window};

/// A session counts as within when its total differs from `tokens_used` by at most this share of `tokens_used`.
const TOL: f64 = 0.01;

/// Reset times at most this far apart (seconds) are one window (decision #254: the reset time jitters per record).
pub use crate::ratelimit::RESET_JITTER_S;

/// Coverage target: the share of the percent change that local tokens explain. Goal 99%.
const TARGET: f64 = 0.95;

/// Fewer closed windows than this: no fit, no number.
const MIN_WINDOWS: usize = 3;

/// Below this R^2 the tokens do not track the percent, so the share is not a measurement: no coverage printed.
pub const MIN_R2: f64 = 0.8;

/// One window snapshot: when it was observed, its percent, its reset time (epoch seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub time: i64,
    pub percent: f64,
    pub resets: i64,
}

/// One closed window: its percent change from the first to the last snapshot, and the span of those snapshots.
#[derive(Debug, PartialEq)]
pub struct Closed {
    pub change: f64,
    pub first: i64,
    pub last: i64,
}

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
    /// Sessions with a response at a compaction. loopview adds it; `tokens_used` leaves it out.
    pub compaction: u64,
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

/// Every statusline snapshot in the events file and its rotated `.1` copy, in file order. A second scan, separate from the viewer's.
fn claude_history(path: &Path) -> Vec<RateLimits> {
    let mut rotated = path.as_os_str().to_owned();
    rotated.push(".1");
    let mut out = Vec::new();
    for p in [PathBuf::from(rotated), path.to_path_buf()] {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if v.get("event").and_then(Value::as_str) != Some(hooks::STATUSLINE) {
                continue;
            }
            let Some(time) = v.get("time").and_then(Value::as_i64) else { continue };
            if let Some(r) = v.get("rate_limits").and_then(|r| ratelimit::from_payload(r, time)) {
                out.push(r);
            }
        }
    }
    out
}

/// The newest of the snapshots; on equal times the later one in the list wins.
fn newest(all: Vec<RateLimits>) -> Option<RateLimits> {
    let mut best: Option<RateLimits> = None;
    for r in all {
        if best.as_ref().is_none_or(|b| r.time >= b.time) {
            best = Some(r);
        }
    }
    best
}

fn newest_claude(path: &Path) -> Option<RateLimits> {
    newest(claude_history(path))
}

/// Every `token_count` rate-limit snapshot over all Codex rollouts under `dir`, in fixed path order.
fn codex_history(dir: &Path) -> Vec<RateLimits> {
    let mut files = Vec::new();
    jsonl_files(dir, 0, &mut files);
    // Fixed order: by path, so equal record times resolve the same way on every run.
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let Ok(file) = std::fs::File::open(&f) else { continue };
        for line in std::io::BufRead::lines(std::io::BufReader::new(file)).map_while(Result::ok) {
            if !line.contains("rate_limits") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(t) = v.get("timestamp").and_then(Value::as_str).and_then(data::parse_iso) else { continue };
            if let Some(r) = v.pointer("/payload/rate_limits").and_then(|r| ratelimit::from_payload(r, t)) {
                out.push(r);
            }
        }
    }
    out
}

/// Newest `token_count` rate-limit snapshot over every Codex rollout under `dir`, by record time.
fn newest_codex(dir: &Path) -> Option<RateLimits> {
    newest(codex_history(dir))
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

/// Groups snapshots into windows with `window_groups` and keeps the windows that reset at or before `now`.
pub fn closed_windows(snaps: Vec<Snap>, now: i64) -> Vec<Closed> {
    let keys: Vec<(i64, i64)> = snaps.iter().map(|s| (s.time, s.resets)).collect();
    let mut out = Vec::new();
    for idx in window_groups(&keys) {
        let group: Vec<&Snap> = idx.iter().map(|&i| &snaps[i]).collect();
        let reset = group.iter().map(|s| s.resets).max().expect("non-empty group");
        if reset <= now {
            let first = group.iter().min_by_key(|s| s.time).expect("non-empty group");
            let last = group.iter().max_by_key(|s| s.time).expect("non-empty group");
            out.push(Closed { change: last.percent - first.percent, first: first.time, last: last.time });
        }
    }
    out
}

/// Token kinds of one request or window, in fit order: fresh input, cache read, cache write, output. A kind the source
/// does not give is 0 (Codex has no cache write, so its cache write is always 0 and its weight is dropped).
pub type Kinds = [u64; 4];

/// Names of the kinds in `Kinds` order, for the weight line.
const KIND_NAMES: [&str; 4] = ["fresh input", "cache read", "cache write", "output"];

/// The weighted fit needs this many closed windows per weight (3 per active kind: 12 for 4 kinds).
const WINDOWS_PER_KIND: usize = 3;

/// One closed window: its token kinds summed over its requests, and its percent change.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub kinds: [f64; 4],
    pub change: f64,
}

impl Point {
    fn total(&self) -> f64 {
        self.kinds.iter().sum()
    }
}

/// Token kinds of the requests (time, kinds) whose time is in `first..=last`.
fn kinds_between(reqs: &[(i64, Kinds)], first: i64, last: i64) -> [f64; 4] {
    // The start is exclusive: a Codex snapshot at the first request's time already includes that request.
    let mut out = [0.0; 4];
    for (_, k) in reqs.iter().filter(|(t, _)| *t > first && *t <= last) {
        for (o, v) in out.iter_mut().zip(k) {
            *o += *v as f64;
        }
    }
    out
}

/// Gaussian elimination with partial pivoting. None when a pivot is below 1e-12 of the largest entry of `a`
/// (singular or near singular).
pub fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    let scale = a.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs()));
    if scale == 0.0 {
        return None;
    }
    for c in 0..n {
        let p = (c..n).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs()))?;
        if a[p][c].abs() <= 1e-12 * scale {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        let row_c = a[c].clone();
        for r in c + 1..n {
            let f = a[r][c] / row_c[c];
            for (x, y) in a[r][c..].iter_mut().zip(&row_c[c..]) {
                *x -= f * y;
            }
            b[r] -= f * b[c];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|j| a[r][j] * x[j]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

/// Least squares through the origin of the percent changes on the kinds `active`: one weight per kind, in percent per
/// token. Err when the matrix is singular. A negative weight is not an error here; the caller reports it.
pub fn weights(points: &[Point], active: &[usize]) -> Result<Vec<f64>, &'static str> {
    let n = active.len();
    let (mut a, mut b) = (vec![vec![0.0; n]; n], vec![0.0; n]);
    for p in points {
        for (i, &ki) in active.iter().enumerate() {
            b[i] += p.kinds[ki] * p.change;
            for (j, &kj) in active.iter().enumerate() {
                a[i][j] += p.kinds[ki] * p.kinds[kj];
            }
        }
    }
    solve(a, b).ok_or("kinds move together, the fit is singular")
}

/// The weighted model: the kinds that have data, their weights, the percent each window gets from them, and whether a
/// weight is negative (then the plain sum is used for coverage, and the weighted R^2 still prints).
#[derive(Debug)]
struct Weighted {
    active: Vec<usize>,
    w: Vec<f64>,
    pred: Vec<f64>,
    negative: bool,
}

fn weighted(points: &[Point]) -> Result<Weighted, String> {
    let active: Vec<usize> = (0..4).filter(|&j| points.iter().any(|p| p.kinds[j] > 0.0)).collect();
    if active.is_empty() {
        return Err("no token kinds".to_string());
    }
    let need = WINDOWS_PER_KIND * active.len();
    if points.len() < need {
        return Err(format!("{} windows, weights need {need}", points.len()));
    }
    let w = weights(points, &active)?;
    let pred = points.iter().map(|p| active.iter().zip(&w).map(|(&j, w)| p.kinds[j] * w).sum()).collect();
    let negative = w.iter().any(|&v| v < 0.0);
    Ok(Weighted { active, w, pred, negative })
}

fn changes(points: &[Point]) -> Vec<f64> {
    points.iter().map(|p| p.change).collect()
}

/// The percent each window gets from the plain sum: its tokens over `k` (0 when `k` is 0).
fn plain_pred(points: &[Point], k: f64) -> Vec<f64> {
    points.iter().map(|p| if k > 0.0 { p.total() / k } else { 0.0 }).collect()
}

/// R^2 of a percent prediction: 1 minus the residual sum of squares over the sum of squared changes. None without change.
/// Both models are least squares through the origin, so the zero prediction is a candidate and R^2 is never below 0.
fn r2(pred: &[f64], y: &[f64]) -> Option<f64> {
    let syy: f64 = y.iter().map(|v| v * v).sum();
    (syy > 0.0).then(|| 1.0 - pred.iter().zip(y).map(|(p, v)| (v - p).powi(2)).sum::<f64>() / syy)
}

/// Plain sum: percent on the window totals, least squares through the origin: `p_hat = c * t` with
/// `c = sum(t*p) / sum(t*t)`. Returns `k = 1 / c` (tokens per percent) and the R^2 of `p_hat`, on the percent scale.
pub fn fit(points: &[Point]) -> (f64, Option<f64>) {
    let tp: f64 = points.iter().map(|p| p.total() * p.change).sum();
    let tt: f64 = points.iter().map(|p| p.total() * p.total()).sum();
    let c = if tt > 0.0 { tp / tt } else { 0.0 };
    let k = if c > 0.0 { 1.0 / c } else { 0.0 };
    (k, r2(&plain_pred(points, k), &changes(points)))
}

/// Share of the percent change that the predicted percents explain. Each window counts at most its own change.
pub fn coverage(pred: &[f64], y: &[f64]) -> Option<f64> {
    let whole: f64 = y.iter().sum();
    let explained: f64 = pred.iter().zip(y).map(|(p, v)| p.min(*v)).sum();
    (whole > 0.0).then(|| explained / whole)
}

fn fmt_r2(r: Option<f64>) -> String {
    r.map_or_else(|| "no data".to_string(), |r| format!("{r:.3}"))
}

/// One coverage line for a provider and window kind. Fewer than `MIN_WINDOWS` windows: no number. The plain sum and the
/// weighted model are both fitted; the one with the higher R^2 is used, and the R^2 floor applies to it.
pub fn coverage_line(label: &str, points: &[Point]) -> String {
    let independent = "independent: the provider's own percent";
    if points.len() < MIN_WINDOWS {
        return format!("{label}: not enough windows, {independent}");
    }
    let y = changes(points);
    let (k, r2_plain) = fit(points);
    let plain = plain_pred(points, k);
    let weighted = weighted(points);
    let r2_weighted = weighted.as_ref().ok().and_then(|w| r2(&w.pred, &y));
    // A negative weight keeps the weighted R^2 on the line, but the plain sum is the model used for coverage.
    let usable = weighted.as_ref().is_ok_and(|w| !w.negative);
    let use_weighted = usable
        && match (r2_weighted, r2_plain) {
            (Some(w), Some(p)) => w > p,
            (Some(_), None) => true,
            _ => false,
        };
    let (model, pred, r2_used) = match (&weighted, use_weighted) {
        (Ok(w), true) => {
            let parts: Vec<String> =
                w.active.iter().zip(&w.w).map(|(&j, v)| format!("{} {:.3}", KIND_NAMES[j], v * 1e6)).collect();
            (format!("weighted, percent per million tokens: {}", parts.join(", ")), w.pred.clone(), r2_weighted)
        }
        _ => (format!("plain sum, k = {k:.1} tokens per percent"), plain, r2_plain),
    };
    let note = match &weighted {
        Err(why) => format!(" (weighted not used: {why})"),
        Ok(w) if w.negative => " (weighted not used: a weight is negative)".to_string(),
        Ok(_) if !use_weighted => " (weighted R^2 not higher)".to_string(),
        Ok(_) => String::new(),
    };
    let rp = fmt_r2(r2_plain);
    let rw = match &weighted {
        Ok(_) => fmt_r2(r2_weighted),
        Err(_) => "not fitted".to_string(),
    };
    // Weak fit (or no tokens to fit): the share is not a measurement, so no coverage number and no verdict.
    if r2_used.is_none_or(|r| r < MIN_R2) {
        return format!(
            "{label}: fit too weak to judge (R^2 plain {rp}, R^2 weighted {rw}, {} windows){note}, {independent}",
            points.len()
        );
    }
    let cov_text = match coverage(&pred, &y).filter(|_| use_weighted || k > 0.0) {
        None => "coverage = no data".to_string(),
        Some(cov) => {
            let verdict = if cov >= TARGET {
                "on target".to_string()
            } else {
                "below target, likely gap: another machine, the web app or an unknown tool".to_string()
            };
            format!("coverage = {:.1}% (target 95%: {verdict})", cov * 100.0)
        }
    };
    format!(
        "{label}: model = {model}{note}, R^2 plain = {rp}, R^2 weighted = {rw}, windows = {}, {cov_text}, {independent}",
        points.len()
    )
}

/// The coverage lines of one source: always the two window kinds, so a source with no history still shows its lines.
/// `reqs` are the (time, kinds) of the requests of that source's tool.
pub fn coverage_lines(
    provider: &str,
    tool: &str,
    snaps: &BTreeMap<&str, Vec<Snap>>,
    reqs: &[(i64, Kinds)],
    now: i64,
) -> Vec<String> {
    ["5h", "weekly"]
        .into_iter()
        .map(|kind| {
            let closed = closed_windows(snaps.get(kind).cloned().unwrap_or_default(), now);
            let points: Vec<Point> = closed
                .iter()
                .map(|c| Point { kinds: kinds_between(reqs, c.first, c.last), change: c.change })
                .filter(|p| p.change > 0.0)
                .collect();
            coverage_line(&format!("{tool} {kind} ({provider})"), &points)
        })
        .collect()
}

/// Adds each window's snapshot to its window kind (`5h` or `weekly`). Windows of another length or with no reset time are skipped.
fn add_snaps(out: &mut BTreeMap<&str, Vec<Snap>>, history: &[RateLimits]) {
    for r in history {
        for w in [&r.primary, &r.secondary].into_iter().flatten() {
            if let (Some(kind), Some(resets)) = (window_kind(w.window_minutes), w.resets_at) {
                out.entry(kind).or_default().push(Snap { time: r.time, percent: w.used_percent, resets });
            }
        }
    }
}

/// Token kinds of the requests of the sessions of one agent tool, per request: (time, kinds). A kind the source does not
/// give counts as 0; the fresh input falls back to the prompt less the cache kinds. Requests with no time are skipped.
fn requests(sessions: &[&Session], tool: &str) -> Vec<(i64, Kinds)> {
    sessions
        .iter()
        .filter(|s| match s.source {
            Source::Claude => tool == "claude-code",
            Source::Codex => tool == "codex",
            Source::Hermes => false,
        })
        .flat_map(|s| s.requests.iter())
        .filter_map(|r| {
            let (cr, cw) = (r.cache_read_tokens.unwrap_or(0), r.cache_write_tokens.unwrap_or(0));
            let fresh = r.input_tokens.unwrap_or(r.prompt.saturating_sub(cr + cw));
            Some((r.time?, [fresh, cr, cw, r.output]))
        })
        .collect()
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

/// Why parse misses are expected: the sessions with a compaction call. Empty at 0.
pub fn compaction_note(n: u64) -> String {
    if n == 0 {
        String::new()
    } else {
        format!(", {n} sessions add a compaction call that tokens_used leaves out")
    }
}

/// The Codex lines. Same source: `tokens_used` is Codex's running total, which loopview also reads, so these lines
/// show that loopview reads that total. They are not an accuracy figure. Plus the sessions with no db row and the live
/// sessions Codex has not written yet.
pub fn parity_lines(p: &Parity) -> Vec<String> {
    let ratio = (p.db_sum > 0).then(|| p.loopview_sum as f64 / p.db_sum as f64);
    vec![
        format!(
            "codex parse: {}/{} sessions within 1% of Codex tokens_used ({}){}, same source, not independent",
            p.within,
            p.compared,
            percent(p.within, p.compared),
            compaction_note(p.compaction)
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
    format!("codex per-response sum: {share} of the running total (below 100%: a compaction removed older rows; above 100%: rows the running total leaves out)")
}

/// The coverage lines for Claude Code and Codex: each source's window history against its local tokens.
fn coverage_section(codex_sessions: &[Session], codex_dir: &Path, events: &Path, now: i64) -> Vec<String> {
    let claude_ingest = claude::read_dir(&claude::default_dir());
    let all: Vec<&Session> = codex_sessions.iter().chain(claude_ingest.sessions.iter()).collect();
    let (claude_hist, codex_hist) = (claude_history(events), codex_history(codex_dir));
    let (mut claude_snaps, mut codex_snaps) = (BTreeMap::new(), BTreeMap::new());
    add_snaps(&mut claude_snaps, &claude_hist);
    add_snaps(&mut codex_snaps, &codex_hist);
    let mut out = coverage_lines("anthropic", "claude-code", &claude_snaps, &requests(&all, "claude-code"), now);
    out.extend(coverage_lines("openai", "codex", &codex_snaps, &requests(&all, "codex"), now));
    out.extend(backtest_lines("anthropic", "claude-code", &claude_hist));
    out.extend(backtest_lines("openai", "codex", &codex_hist));
    out
}

/// One back-test line for a provider, tool and window kind: the back-tested windows, the share within 5 points,
/// the max error and the gate. Numbers only, no target. `no data` when no window was back-tested.
pub fn backtest_line(label: &str, history: &[RateLimits], kind: &str) -> String {
    let (n, within, max, skipped) = ratelimit::backtest(history, kind);
    let g = ratelimit::gate(n, within, max);
    let share = if n == 0 { "no data".to_string() } else { format!("{:.1}%", within as f64 * 100.0 / n as f64) };
    let max_text = max.map_or("no data".to_string(), |m| format!("{m:.1} points"));
    let verdict = match g.reason {
        None => "gate pass".to_string(),
        Some(why) => format!("gate fail: {why}"),
    };
    format!("{label} backtest: windows = {n} (skipped {skipped}), share within 5 points = {share}, max error = {max_text}, {verdict}")
}

/// The back-test lines of one source: both window kinds, so a source with no history still shows its lines.
pub fn backtest_lines(provider: &str, tool: &str, history: &[RateLimits]) -> Vec<String> {
    ["5h", "weekly"]
        .into_iter()
        .map(|kind| backtest_line(&format!("{tool} {kind} ({provider})"), history, kind))
        .collect()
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
                let mut p = parity(&sessions, &map);
                p.compaction = ingest.sessions.iter().filter(|s| s.compaction_calls > 0).count() as u64;
                for line in parity_lines(&p) {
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
    for line in coverage_section(&ingest.sessions, &codex_dir, &events, now) {
        println!("{line}");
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
            prior: None,
            gate: None,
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
            Parity {
                compared: 2,
                within: 1,
                loopview_sum: 2_025,
                db_sum: 2_000,
                missing: 1,
                live_unwritten: 0,
                compaction: 0
            }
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
            Parity {
                compared: 1,
                within: 1,
                loopview_sum: 1_000,
                db_sum: 1_000,
                missing: 1,
                live_unwritten: 2,
                compaction: 0
            }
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
        let p = Parity {
            compared: 100,
            within: 88,
            loopview_sum: 1005,
            db_sum: 1000,
            missing: 0,
            live_unwritten: 0,
            compaction: 0,
        };
        let lines = parity_lines(&p);
        assert!(lines[0].contains("within 1% of Codex tokens_used (88.0%), same source, not independent"));
        assert!(lines[1].contains("1.005, same source, not independent"));
        assert!(!lines.iter().any(|l| l.contains("target 99%") || l.contains("on target")));
        assert_eq!(records_line(900, 1000), "codex per-response sum: 90.0% of the running total (below 100%: a compaction removed older rows; above 100%: rows the running total leaves out)");
        assert_eq!(records_line(0, 0), "codex per-response sum: no data of the running total (below 100%: a compaction removed older rows; above 100%: rows the running total leaves out)");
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

    /// A closed window with these kinds (fresh input, cache read, cache write, output) and this percent change.
    fn pt(kinds: [f64; 4], change: f64) -> Point {
        Point { kinds, change }
    }

    /// Synthetic: each window's tokens are exactly k * percent. Coverage is 100%, R^2 is 1.
    #[test]
    fn coverage_full_when_tokens_match_the_percent() {
        let points = [
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([20_000.0, 0.0, 0.0, 0.0], 20.0),
            pt([5_000.0, 0.0, 0.0, 0.0], 5.0),
        ];
        let (k, r2) = fit(&points);
        assert!((k - 1_000.0).abs() < 1e-9);
        assert!((r2.expect("r2") - 1.0).abs() < 1e-9);
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(line.contains("model = plain sum, k = 1000.0 tokens per percent"), "{line}");
        assert!(line.contains("coverage = 100.0% (target 95%: on target)"), "{line}");
    }

    /// Synthetic: two of four equal windows have all their tokens, two have none. Under the ruling both models predict
    /// percent through the origin. Plain: c = sum(t*p) / sum(t*t) = (2 * 10000 * 10) / (2 * 10000^2) = 0.001, so
    /// p_hat = 10, 10, 0, 0. SSE = 200, sum(p^2) = 400, R^2 = 1 - 200/400 = 0.5 (below the floor): no share is printed.
    /// One active kind makes the weighted model the same fit, so it does not beat the plain sum.
    #[test]
    fn coverage_half_with_weak_fit_prints_no_share() {
        let points = [
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([0.0; 4], 10.0),
            pt([0.0; 4], 10.0),
        ];
        let (k, r2) = fit(&points);
        assert!((k - 1_000.0).abs() < 1e-9);
        assert!((r2.expect("r2") - 0.5).abs() < 1e-9);
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(
            line.starts_with(
                "codex 5h (openai): fit too weak to judge (R^2 plain 0.500, R^2 weighted 0.500, 4 windows) (weighted R^2 not higher)"
            ),
            "{line}"
        );
        assert!(!line.contains("coverage =") && !line.contains("target 95%") && !line.contains("likely gap"), "{line}");
    }

    /// Scale: the R^2 is taken on the percent, the scale the fit predicts. Hand-checked: t = (1, 10), p = (10, 1).
    /// c = (1*10 + 10*1) / (1 + 100) = 20/101 = 0.19802. p_hat = (0.19802, 1.98020). SSE = 9.80198^2 + 0.98020^2 =
    /// 96.0788 + 0.9608 = 97.0396. R^2 = 1 - 97.0396 / 101 = 0.03921. The old formula (tokens on percent) gives -23.5.
    #[test]
    fn r2_is_on_the_percent_scale_and_never_negative() {
        let points = [pt([1.0, 0.0, 0.0, 0.0], 10.0), pt([10.0, 0.0, 0.0, 0.0], 1.0)];
        let (_, r2) = fit(&points);
        let r2 = r2.expect("r2");
        assert!((r2 - 0.03921).abs() < 1e-4, "{r2}");
        assert!(r2 >= 0.0);
    }

    /// Synthetic: good fit (R^2 0.964) and 89.3% coverage: below target, the gap is named.
    /// Plain: c = (3 * 10000 * 10 + 15000 * 10) / (3 * 10000^2 + 15000^2) = 450000 / 5.25e8 = 0.000857, so
    /// p_hat = 8.57, 8.57, 8.57, 12.86. SSE = 14.29, R^2 = 1 - 14.29 / 400 = 0.964. Coverage = (3 * 8.57 + 10) / 40 = 89.3%.
    #[test]
    fn coverage_good_fit_below_target_names_the_gap() {
        let points = [
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([10_000.0, 0.0, 0.0, 0.0], 10.0),
            pt([15_000.0, 0.0, 0.0, 0.0], 10.0),
        ];
        let (_, r2) = fit(&points);
        assert!(r2.expect("r2") >= MIN_R2);
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(line.contains("coverage = 89.3% (target 95%: below target, likely gap:"), "{line}");
    }

    /// Synthetic: two closed windows. Fewer than 3: no fit and no number.
    #[test]
    fn coverage_too_few_windows_prints_no_number() {
        let line = coverage_line(
            "codex 5h (openai)",
            &[pt([1_000.0, 0.0, 0.0, 0.0], 10.0), pt([2_000.0, 0.0, 0.0, 0.0], 20.0)],
        );
        assert!(line.starts_with("codex 5h (openai): not enough windows"), "{line}");
        assert!(!line.contains("k =") && !line.contains("coverage") && !line.contains("R^2"));
    }

    /// No history for a source (Claude with no events file): both lines say not enough windows.
    #[test]
    fn coverage_lines_with_no_history_say_not_enough_windows() {
        let lines = coverage_lines("anthropic", "claude-code", &BTreeMap::new(), &[], 10_000);
        assert_eq!(
            lines,
            vec![
                "claude-code 5h (anthropic): not enough windows, independent: the provider's own percent",
                "claude-code weekly (anthropic): not enough windows, independent: the provider's own percent",
            ]
        );
    }

    /// Synthetic windows whose percent is exactly 1e-5 per fresh token, 1e-6 per cache read token and 2e-5 per output
    /// token. Windows with heavy cache reads and light output (and the reverse) make the plain sum misfit; the weights
    /// recover the rates exactly.
    fn cheap_cache_windows() -> Vec<Point> {
        let fresh = [90e3, 5e3, 70e3, 10e3, 80e3, 20e3, 60e3, 3e3, 50e3, 30e3, 40e3, 25e3];
        let cache = [100e3, 3e6, 200e3, 2.5e6, 100e3, 2e6, 300e3, 3.5e6, 200e3, 1.5e6, 1e6, 2.8e6];
        let out = [100e3, 100e3, 160e3, 40e3, 120e3, 60e3, 180e3, 20e3, 80e3, 140e3, 60e3, 30e3];
        (0..12)
            .map(|i| pt([fresh[i], cache[i], 0.0, out[i]], fresh[i] * 1e-5 + cache[i] * 1e-6 + out[i] * 2e-5))
            .collect()
    }

    /// Cache reads are cheap: the weighted fit passes the R^2 floor and the plain sum does not.
    #[test]
    fn cheap_cache_reads_pass_the_floor_only_with_weights() {
        let points = cheap_cache_windows();
        let (_, r2_plain) = fit(&points);
        assert!(r2_plain.expect("r2") < MIN_R2, "{r2_plain:?}");
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(
            line.contains(
                "model = weighted, percent per million tokens: fresh input 10.000, cache read 1.000, output 20.000"
            ),
            "{line}"
        );
        assert!(line.contains("coverage = 100.0% (target 95%: on target)"), "{line}");
        assert!(!line.contains("fit too weak") && !line.contains("cache write"), "{line}");
    }

    /// Seven windows: no weights, the plain sum, and the line says why.
    #[test]
    fn too_few_windows_for_weights_uses_the_plain_sum_with_a_note() {
        let points = &cheap_cache_windows()[..7];
        assert_eq!(weighted(points).err().as_deref(), Some("7 windows, weights need 9"));
        let line = coverage_line("codex 5h (openai)", points);
        assert!(line.contains("(weighted not used: 7 windows, weights need 9)"), "{line}");
    }

    /// Cache writes are always 2 * fresh input: two kinds move together, the matrix is singular, the plain sum is used.
    #[test]
    fn proportional_kinds_are_singular_so_the_plain_sum_is_used() {
        let points: Vec<Point> = cheap_cache_windows()
            .iter()
            .map(|p| pt([p.kinds[0], p.kinds[1], 2.0 * p.kinds[0], p.kinds[3]], p.change))
            .collect();
        let why = weighted(&points).expect_err("singular");
        assert!(why.contains("singular"), "{why}");
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(line.contains("weighted not used: kinds move together, the fit is singular"), "{line}");
    }

    /// Output counts against the percent (its exact fit is -0.5 per output token): a negative weight, so the plain sum.
    #[test]
    fn negative_weight_uses_the_plain_sum() {
        let fresh = [20_000.0, 30_000.0, 40_000.0, 50_000.0, 60_000.0, 70_000.0, 80_000.0, 90_000.0];
        let out = [2_000.0, 9_000.0, 5_000.0, 8_000.0, 3_000.0, 7_000.0, 4_000.0, 6_000.0];
        let points: Vec<Point> = (0..8).map(|i| pt([fresh[i], 0.0, 0.0, out[i]], fresh[i] - 0.5 * out[i])).collect();
        assert!(weighted(&points).expect("fit").negative);
        let line = coverage_line("codex 5h (openai)", &points);
        assert!(line.contains("(weighted not used: a weight is negative)"), "{line}");
        assert!(line.contains("R^2 weighted = 1.000"), "{line}");
        assert!(!line.contains("weighted, percent"), "{line}");
    }

    /// Hand-checked: rows (1,0)->2, (0,1)->3 and (1,1)->5 give the weights 2 and 3 exactly.
    /// Normal equations [[2,1],[1,2]] w = [7,8]: w = (7*2 - 8)/3 = 2 and (2*8 - 7)/3 = 3.
    #[test]
    fn solver_fits_two_kinds_by_hand() {
        let points = [pt([1.0, 0.0, 0.0, 0.0], 2.0), pt([0.0, 0.0, 0.0, 1.0], 3.0), pt([1.0, 0.0, 0.0, 1.0], 5.0)];
        let w = weights(&points, &[0, 3]).expect("weights");
        assert!((w[0] - 2.0).abs() < 1e-9 && (w[1] - 3.0).abs() < 1e-9, "{w:?}");
    }

    #[test]
    fn solver_reports_singular_and_near_singular() {
        assert!(solve(vec![vec![1.0, 2.0], vec![2.0, 4.0]], vec![1.0, 2.0]).is_none());
        assert!(solve(vec![vec![1.0, 2.0], vec![2.0, 4.0 + 1e-15]], vec![1.0, 2.0]).is_none());
    }

    #[test]
    fn reset_jitter_joins_windows_within_sixty_seconds() {
        let snap = |time, percent, resets| Snap { time, percent, resets };
        let snaps = vec![
            snap(100, 10.0, 5_000),
            snap(200, 30.0, 5_030), // jitter of 30 s: same window as the 5000 snapshots
            snap(300, 5.0, 5_200),  // 200 s later: another window
            snap(400, 9.0, 5_200),
            snap(500, 40.0, 7_000), // reset in the future: not closed
        ];
        assert_eq!(
            closed_windows(snaps, 6_000),
            vec![Closed { change: 20.0, first: 100, last: 200 }, Closed { change: 4.0, first: 300, last: 400 },]
        );
    }

    #[test]
    fn drift_chain_of_thirty_seconds_is_one_window_and_a_61_second_jump_is_two() {
        let snap = |time, percent, resets| Snap { time, percent, resets };
        let drift =
            vec![snap(100, 10.0, 5_000), snap(200, 20.0, 5_030), snap(300, 30.0, 5_060), snap(400, 40.0, 5_090)];
        assert_eq!(closed_windows(drift, 6_000), vec![Closed { change: 30.0, first: 100, last: 400 }]);
        let jump = vec![snap(100, 10.0, 5_000), snap(200, 20.0, 5_030), snap(300, 30.0, 5_091)];
        assert_eq!(
            closed_windows(jump, 6_000),
            vec![Closed { change: 10.0, first: 100, last: 200 }, Closed { change: 0.0, first: 300, last: 300 }]
        );
    }

    /// Requests count when their time is inside the window: the start is exclusive (a snapshot at a request's time
    /// already holds it), the end inclusive.
    #[test]
    fn tokens_count_requests_inside_the_window_span() {
        let reqs: [(i64, Kinds); 5] = [
            (99, [1, 0, 0, 0]),
            (100, [10, 0, 0, 0]),
            (150, [100, 20, 3, 4]),
            (200, [1_000, 0, 0, 0]),
            (201, [10_000, 0, 0, 0]),
        ];
        assert_eq!(kinds_between(&reqs, 100, 200), [1_100.0, 20.0, 3.0, 4.0]);
    }
}
