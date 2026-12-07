//! First-pass rate per PR loop, read from the review gate's verdict file (software-factory `verdict-record.schema.json`).
//! One JSON line per gate run. A PR counts only when it has a PASS or CHANGES verdict. It passes first time when
//! every record of it passes: a record's `first_pass` bool when present, else no CHANGES role in that record. No network call.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::data::parse_iso;

/// Default green floor (owner floor). A metrics file `thresholds.first_pass.good` replaces it.
pub const FLOOR: f64 = 0.9;
/// The rate window: the newest this many items per repo.
pub const LAST_N: usize = 20;

/// The first-pass floor the viewer uses: `thresholds.first_pass.good` of the metrics file, else the owner floor.
/// `--plain`, `--json`, the Health page and MCP `health` all read it here.
pub fn floor_of(m: &crate::data::Metrics) -> f64 {
    m.thresholds.get("first_pass").map_or(FLOOR, |l| l.good)
}

/// One PR with a verdict: (newest time, PR number, first pass, CHANGES roles, first reject causes per record).
type Entry = (i64, u64, bool, BTreeSet<String>, Vec<String>, Option<bool>);

/// One PR of one repo, over every record of that PR.
struct Item {
    time: i64,
    /// At least one record has a PASS or CHANGES role.
    has_verdict: bool,
    /// Every record passes first time.
    first: bool,
    changes: BTreeSet<String>,
    causes: Vec<String>,
    /// `fixes_pr`: None when no record of the PR has the field (old record), else whether one names a fixed PR.
    fixes: Option<bool>,
}

/// The first-pass numbers of one repo (one PR loop).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub repo: String,
    /// PRs with a verdict: the denominator.
    pub count: usize,
    pub passed: usize,
    pub last_count: usize,
    pub last_passed: usize,
    /// PRs with no PASS or CHANGES verdict. Not in `count`.
    pub no_verdict: usize,
    /// The role with the most PRs that had a CHANGES verdict. None when no PR had one.
    pub top_role: Option<String>,
    /// PRs with a CHANGES verdict per role, all-time.
    pub changes_by_role: BTreeMap<String, usize>,
    /// First reject causes per record, all-time. `unknown` = old record without the field. `null` values are not counted.
    pub causes: BTreeMap<String, usize>,
    /// The same, over the records of the last `LAST_N` PRs.
    pub last_causes: BTreeMap<String, usize>,
    /// Reviewer model per role, per record: role -> model -> count. `null` = no model.
    pub models: BTreeMap<String, BTreeMap<String, usize>>,
    /// Escaped defects: PRs in the last `LAST_N` with a `Fixes-PR: #N` line. None when no PR there has the field yet.
    pub escaped: Option<usize>,
    /// PRs in the last `LAST_N` with a `fixes_pr` field of any value: the M in `escaped N of M`.
    pub escaped_known: usize,
}

impl Row {
    pub fn all_rate(&self) -> Option<f64> {
        (self.count > 0).then(|| self.passed as f64 / self.count as f64)
    }
    pub fn last_rate(&self) -> Option<f64> {
        (self.last_count > 0).then(|| self.last_passed as f64 / self.last_count as f64)
    }
    /// "red" when the last-N rate is below the floor, else "green". "no data" with no items.
    /// "amber" instead of "green" when the escaped count is unknown: first pass alone is never green (R39).
    pub fn state(&self, floor: f64) -> &'static str {
        match self.last_rate() {
            None => "no data",
            Some(r) if r < floor => "red",
            Some(_) if self.escaped.is_none() => "amber",
            Some(_) => "green",
        }
    }
    /// `escaped 1 of 2`, or `escaped unknown` when no PR in the window has the field.
    pub fn escaped_text(&self) -> String {
        self.escaped.map_or("escaped unknown".to_string(), |n| format!("escaped {n} of {}", self.escaped_known))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdicts {
    pub rows: Vec<Row>,
    /// Lines that are not valid verdict records. Skipped, and counted.
    pub malformed: usize,
    /// Epoch of the newest valid record.
    pub newest: Option<i64>,
    /// Records with a `fixes_pr` value that is not a PR number. Kept for first pass; that field reads as unknown.
    pub fixes_pr_bad: usize,
}

/// The verdict file: `FACTORY_VERDICTS`, else `~/.local/state/software-factory/verdicts.jsonl`.
pub fn verdict_file() -> PathBuf {
    if let Some(p) = std::env::var_os("FACTORY_VERDICTS").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".local/state/software-factory/verdicts.jsonl")
}

/// A record's `first_pass` field: absent (old file), null (no verdict for the PR), or a bool.
#[derive(Clone, Copy)]
enum FirstPass {
    Absent,
    Null,
    Value(bool),
}

/// One valid record: (repo, pr, time, roles, first_pass, cause, model_served). None when any field breaks the schema.
/// cause: None for null, else the tag (`unknown` when absent). model_served: None when absent.
/// fixes_pr: Ok(None) when absent, Ok(Some(false)) for null, Ok(Some(true)) for a PR number, Err for a bad value.
type Record = (
    String,
    u64,
    i64,
    BTreeMap<String, String>,
    FirstPass,
    Option<String>,
    Option<Vec<(String, String)>>,
    Result<Option<bool>, ()>,
);

fn record(line: &str) -> Option<Record> {
    let v: Value = serde_json::from_str(line).ok()?;
    let repo = v.get("repo")?.as_str()?.to_string();
    let (owner, name) = repo.split_once('/')?;
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if !ok(owner) || !ok(name) {
        return None;
    }
    let pr = v.get("pr")?.as_u64().filter(|p| *p >= 1)?;
    let head = v.get("head")?.as_str()?;
    if head.len() != 40 || !head.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    v.get("round")?.as_object()?;
    let time = parse_iso(v.get("time")?.as_str()?)?;
    let mut roles = BTreeMap::new();
    for (role, verdict) in v.get("roles")?.as_object()? {
        let verdict = verdict.as_str()?;
        if !matches!(verdict, "PASS" | "CHANGES" | "missing") {
            return None;
        }
        roles.insert(role.clone(), verdict.to_string());
    }
    // software-factory #98 and #99. Absent on older records: the CHANGES rule applies then. null: no verdict.
    let first_pass = match v.get("first_pass") {
        None => FirstPass::Absent,
        Some(Value::Null) => FirstPass::Null,
        Some(b) => FirstPass::Value(b.as_bool()?),
    };
    // software-factory #111 (PR #117). Absent on old records: `unknown`. null: no cause, not counted.
    let cause = match v.get("first_reject_cause") {
        None => Some("unknown".to_string()),
        Some(Value::Null) => None,
        Some(c) => Some(clean(c.as_str()?)),
    };
    let served = match v.get("model_served") {
        None => None,
        Some(m) => Some(
            m.as_object()?.iter().map(|(r, m)| (r.clone(), m.as_str().map_or("null".to_string(), clean))).collect(),
        ),
    };
    // The PR body's `Fixes-PR: #N` line (software-factory #125). Absent on old records: unknown, not 0.
    let fixes = match v.get("fixes_pr") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(false)),
        // A bad value (not a PR number) keeps the record for first pass. Only this field is unknown, and counted.
        Some(n) => n.as_u64().filter(|n| *n >= 1).map(|_| Some(true)).ok_or(()),
    };
    Some((repo, pr, time, roles, first_pass, cause, served, fixes))
}

/// A free-text value from a verdict comment, cleaned once here: no control characters (so no escape codes), 40 characters at most.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// Counts as `--json` rows: `unknown` and `null` both become a JSON null value.
fn counts_json(m: &BTreeMap<String, usize>) -> Vec<Value> {
    m.iter()
        .map(|(k, n)| {
            let value = if k == "unknown" || k == "null" { Value::Null } else { json!(k) };
            json!({"value": value, "count": n})
        })
        .collect()
}

/// The per-repo rows of `--json` and MCP `health`.
pub fn rows_json(v: &Verdicts, floor: f64) -> Vec<Value> {
    v.rows
        .iter()
        .map(|r| {
            let models: BTreeMap<&String, Vec<Value>> =
                r.models.iter().map(|(role, m)| (role, counts_json(m))).collect();
            json!({
                "repo": r.repo,
                "state": r.state(floor),
                "count": r.count,
                "passed": r.passed,
                "all_rate": r.all_rate(),
                "last_count": r.last_count,
                "last_passed": r.last_passed,
                "last_rate": r.last_rate(),
                "no_verdict": r.no_verdict,
                "top_role": r.top_role,
                "changes_by_role": r.changes_by_role,
                "causes": counts_json(&r.causes),
                "last_causes": counts_json(&r.last_causes),
                "models": models,
                "escaped": r.escaped,
                "escaped_known": r.escaped_known,
            })
        })
        .collect()
}

/// Reads verdict JSONL text. Malformed lines are counted and skipped. `floor` is not used here, only by `Row::state`.
pub fn parse(input: &str) -> Verdicts {
    let mut items: BTreeMap<(String, u64), Item> = BTreeMap::new();
    let mut malformed = 0;
    let mut fixes_pr_bad = 0;
    let mut newest: Option<i64> = None;
    let mut causes: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut models: BTreeMap<String, BTreeMap<String, BTreeMap<String, usize>>> = BTreeMap::new();
    for line in input.lines().filter(|l| !l.trim().is_empty()) {
        let Some((repo, pr, time, roles, first_pass, cause, served, fixes)) = record(line) else {
            malformed += 1;
            continue;
        };
        newest = Some(newest.map_or(time, |n| n.max(time)));
        let has_changes = roles.values().any(|v| v == "CHANGES");
        if let Some(c) = &cause {
            *causes.entry(repo.clone()).or_default().entry(c.clone()).or_default() += 1;
        }
        for (role, model) in served.unwrap_or_default() {
            *models.entry(repo.clone()).or_default().entry(role).or_default().entry(model).or_default() += 1;
        }
        let item = items.entry((repo, pr)).or_insert(Item {
            time,
            has_verdict: false,
            first: true,
            changes: BTreeSet::new(),
            causes: Vec::new(),
            fixes: None,
        });
        let fixes = fixes.unwrap_or_else(|()| {
            fixes_pr_bad += 1;
            None
        });
        if let Some(f) = fixes {
            item.fixes = Some(item.fixes.unwrap_or(false) | f);
        }
        item.causes.extend(cause);
        item.time = item.time.max(time);
        match first_pass {
            // null: this record says the PR has no verdict. It adds no verdict and no pass or fail.
            FirstPass::Null => {}
            FirstPass::Value(pass) => {
                item.has_verdict = true;
                item.first &= pass;
            }
            FirstPass::Absent => {
                item.has_verdict |= roles.values().any(|v| v == "PASS" || v == "CHANGES");
                item.first &= !has_changes;
            }
        }
        for (role, verdict) in roles {
            if verdict == "CHANGES" {
                item.changes.insert(role);
            }
        }
    }
    // PRs with no verdict are counted apart. They are not in the denominator.
    let mut by_repo: BTreeMap<String, (usize, Vec<Entry>)> = BTreeMap::new();
    for ((repo, pr), item) in items {
        let entry = by_repo.entry(repo).or_default();
        if item.has_verdict {
            entry.1.push((item.time, pr, item.first, item.changes, item.causes, item.fixes));
        } else {
            entry.0 += 1;
        }
    }
    let rows = by_repo
        .into_iter()
        .map(|(repo, (no_verdict, mut list))| {
            list.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            let mut changes_by_role: BTreeMap<String, usize> = BTreeMap::new();
            for (_, _, _, changes, _, _) in &list {
                for role in changes {
                    *changes_by_role.entry(role.clone()).or_default() += 1;
                }
            }
            let mut top: Option<(&String, usize)> = None;
            for (role, n) in &changes_by_role {
                if top.is_none_or(|(_, best)| *n > best) {
                    top = Some((role, *n));
                }
            }
            let last: Vec<_> = list.iter().take(LAST_N).collect();
            let mut last_causes: BTreeMap<String, usize> = BTreeMap::new();
            for e in &last {
                for c in &e.4 {
                    *last_causes.entry(c.clone()).or_default() += 1;
                }
            }
            let row_causes = causes.remove(&repo).unwrap_or_default();
            let row_models = models.remove(&repo).unwrap_or_default();
            // Old PRs without the field count 0 once one PR in the window has it; none at all is unknown.
            let escaped_known = last.iter().filter(|e| e.5.is_some()).count();
            let escaped = (escaped_known > 0).then(|| last.iter().filter(|e| e.5 == Some(true)).count());
            Row {
                escaped,
                escaped_known,
                count: list.len(),
                passed: list.iter().filter(|x| x.2).count(),
                last_count: last.len(),
                last_passed: last.iter().filter(|x| x.2).count(),
                no_verdict,
                top_role: top.map(|(r, _)| r.clone()),
                changes_by_role,
                causes: row_causes,
                last_causes,
                models: row_models,
                repo,
            }
        })
        .collect();
    Verdicts { rows, malformed, newest, fixes_pr_bad }
}

/// Reads the verdict file. None when it is missing or unreadable: the caller then shows nothing new.
pub fn load(path: &std::path::Path) -> Option<Verdicts> {
    std::fs::read_to_string(path).ok().map(|body| parse(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn line(repo: &str, pr: u64, time: &str, roles: &str) -> String {
        format!(r#"{{"repo":"{repo}","pr":{pr},"head":"{SHA}","round":{{}},"roles":{roles},"time":"{time}"}}"#)
    }

    #[test]
    fn a_changes_record_then_a_pass_record_is_not_first_pass() {
        let text = [
            line("o/a", 1, "2026-12-01T00:00:00Z", r#"{"ui_ux":"PASS"}"#),
            line("o/a", 2, "2026-12-02T00:00:00Z", r#"{"ui_ux":"CHANGES","alignment":"CHANGES"}"#),
            line("o/a", 2, "2026-12-03T00:00:00Z", r#"{"ui_ux":"PASS","alignment":"PASS"}"#),
            line("o/b", 9, "2026-12-02T00:00:00Z", r#"{"security":"CHANGES"}"#),
        ]
        .join("\n");
        let v = parse(&text);
        assert_eq!(v.malformed, 0);
        let a = &v.rows[0];
        assert_eq!((a.repo.as_str(), a.count, a.passed), ("o/a", 2, 1));
        assert_eq!(a.top_role.as_deref(), Some("alignment"), "a tie goes to the first role name");
        assert_eq!(a.changes_by_role.get("ui_ux"), Some(&1));
        assert_eq!(a.changes_by_role.get("alignment"), Some(&1));
        let b = &v.rows[1];
        assert_eq!((b.passed, b.top_role.as_deref()), (0, Some("security")));
        assert_eq!(a.state(FLOOR), "red");
    }

    #[test]
    fn first_pass_field_wins_over_the_changes_rule() {
        let text = format!(
            "{}\n{}\n",
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z","first_pass":true}"#,
            line("o/a", 2, "2026-12-02T00:00:00Z", r#"{"ui_ux":"PASS"}"#),
        );
        let a = &parse(&text).rows[0];
        assert_eq!((a.count, a.passed), (2, 2), "a record that says first_pass true passes");
    }

    #[test]
    fn a_pr_with_no_pass_or_changes_is_not_in_the_denominator() {
        let text = [
            line("o/a", 1, "2026-12-01T00:00:00Z", r#"{"ui_ux":"PASS"}"#),
            line("o/a", 2, "2026-12-02T00:00:00Z", r#"{"ui_ux":"missing"}"#),
        ]
        .join("\n");
        let a = &parse(&text).rows[0];
        assert_eq!((a.count, a.passed, a.no_verdict), (1, 1, 1));
    }

    #[test]
    fn a_repo_with_only_no_verdict_prs_is_no_data() {
        let text = line("o/a", 2, "2026-12-02T00:00:00Z", r#"{"ui_ux":"missing"}"#);
        let a = &parse(&text).rows[0];
        assert_eq!((a.count, a.no_verdict), (0, 1));
        assert_eq!(a.state(FLOOR), "no data");
    }

    #[test]
    fn a_null_first_pass_record_is_no_verdict_and_bool_wins() {
        let null = format!(
            r#"{{"repo":"o/a","pr":1,"head":"{SHA}","round":{{}},"roles":{{"ui_ux":"PASS"}},"time":"2026-12-01T00:00:00Z","first_pass":null}}"#
        );
        let bool_false = format!(
            r#"{{"repo":"o/a","pr":2,"head":"{SHA}","round":{{}},"roles":{{"ui_ux":"PASS"}},"time":"2026-12-02T00:00:00Z","first_pass":false}}"#
        );
        let a = &parse(&format!("{null}\n{bool_false}")).rows[0];
        assert_eq!((a.count, a.passed, a.no_verdict), (1, 0, 1));
    }

    #[test]
    fn malformed_and_bad_roles_are_skipped_and_counted() {
        let text = format!(
            "{}\nnot json\n{}\n",
            line("o/a", 1, "2026-12-01T00:00:00Z", r#"{"ui_ux":"PASS"}"#),
            line("o/a", 3, "2026-12-01T00:00:00Z", r#"{"ui_ux":"MAYBE"}"#),
        );
        let v = parse(&text);
        assert_eq!(v.malformed, 2);
        assert_eq!(v.rows[0].count, 1);
    }

    #[test]
    fn only_the_newest_twenty_count_for_the_last_rate() {
        let mut lines = Vec::new();
        for pr in 1..=25u64 {
            // PRs 1..=5 fail (oldest), 6..=25 pass
            let roles = if pr <= 5 { r#"{"ui_ux":"CHANGES"}"# } else { r#"{"ui_ux":"PASS"}"# };
            let day = format!("2026-10-{:02}T00:00:00Z", pr);
            lines.push(line("o/a", pr, &day, roles));
        }
        let v = parse(&lines.join("\n"));
        let a = &v.rows[0];
        assert_eq!((a.count, a.passed, a.last_count, a.last_passed), (25, 20, 20, 20));
        assert_eq!(a.state(FLOOR), "amber", "no fixes_pr field: escaped unknown, so not green");
    }

    #[test]
    fn causes_count_per_record_and_old_records_are_unknown() {
        let text = [
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z","first_reject_cause":"ui","model_served":{"ui_ux":"opus"}}"#,
            r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"PASS"},"time":"2026-12-02T00:00:00Z","first_reject_cause":null,"model_served":{"ui_ux":null}}"#,
            &line("o/a", 2, "2026-12-03T00:00:00Z", r#"{"ui_ux":"CHANGES"}"#),
        ]
        .join("\n");
        let a = &parse(&text).rows[0];
        assert_eq!(a.causes.get("ui"), Some(&1));
        assert_eq!(a.causes.get("unknown"), Some(&1), "old record counts as unknown");
        assert_eq!(a.causes.len(), 2, "null is not counted");
        assert_eq!(a.last_causes, a.causes);
        assert_eq!(a.models.get("ui_ux").and_then(|m| m.get("opus")), Some(&1));
        assert_eq!(a.models.get("ui_ux").and_then(|m| m.get("null")), Some(&1));
        let json = rows_json(&parse(&text), FLOOR);
        assert_eq!(json[0]["causes"][1], json!({"value": null, "count": 1}), "old record is null in json");
    }

    #[test]
    fn a_bad_fixes_pr_keeps_the_record_and_is_counted() {
        let rec = |pr: u64, fixes: &str| {
            format!(
                r#"{{"repo":"o/a","pr":{pr},"head":"{SHA}","round":{{}},"roles":{{"ui_ux":"PASS"}},"time":"2026-12-0{pr}T00:00:00Z","fixes_pr":{fixes}}}"#
            )
        };
        let text = [rec(1, "null"), rec(2, "1"), rec(3, r#""other/repo#9""#), rec(4, "null")].join("\n");
        let v = parse(&text);
        assert_eq!((v.rows[0].count, v.malformed, v.fixes_pr_bad), (4, 0, 1));
        assert_eq!(v.rows[0].escaped, Some(1));
    }

    #[test]
    fn escaped_counts_the_window_prs_with_the_field() {
        // Three older PRs have no field; two newer PRs have it (one names a fixed PR).
        let rec = |pr: u64, fixes: &str| {
            format!(
                r#"{{"repo":"o/a","pr":{pr},"head":"{SHA}","round":{{}},"roles":{{"ui_ux":"PASS"}},"time":"2026-12-0{pr}T00:00:00Z"{fixes}}}"#
            )
        };
        let text =
            [rec(1, ""), rec(2, ""), rec(3, ""), rec(4, r#","fixes_pr":1"#), rec(5, r#","fixes_pr":null"#)].join("\n");
        let a = &parse(&text).rows[0];
        assert_eq!(a.escaped_text(), "escaped 1 of 2");
        assert_eq!(rows_json(&parse(&text), FLOOR)[0]["escaped_known"], json!(2));
        // Only older PRs: no field in the window, so unknown.
        let old = [rec(1, ""), rec(2, "")].join("\n");
        assert_eq!(parse(&old).rows[0].escaped_text(), "escaped unknown");
    }

    #[test]
    fn free_text_cause_and_model_are_cleaned_at_read_time() {
        // A comment's `Cause:` or `Model:` value can hold an escape code and a newline. The cleaned value keeps no control character.
        let text = r#"{"repo":"o/a","pr":1,"head":"0123456789abcdef0123456789abcdef01234567","round":{},"roles":{"ui_ux":"CHANGES"},"time":"2026-12-01T00:00:00Z","first_reject_cause":"\u001b[31mui\nlong-tag-that-is-far-more-than-forty-characters-long","model_served":{"ui_ux":"\u001b[31mopus\n"}}"#;
        let a = &parse(text).rows[0];
        for key in a.causes.keys().chain(a.models.values().flat_map(|m| m.keys())) {
            assert!(key.chars().all(|c| !c.is_control()), "control character in {key:?}");
            assert!(key.chars().count() <= 40, "value over 40 characters: {key:?}");
        }
        assert!(a.causes.keys().any(|k| k.starts_with("[31mui") && k.chars().count() == 40), "{:?}", a.causes);
        assert_eq!(a.models.get("ui_ux").and_then(|m| m.get("[31mopus")), Some(&1));
    }
}
