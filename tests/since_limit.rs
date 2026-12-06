//! `--since` and `--limit` on `--json` and `--plain`, run on the invented `--demo` sessions with a pinned clock.
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
/// The demo clock. `DEMO_NOW` in src/claude.rs reads this instant.
const NOW: i64 = 1_764_849_570;

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).env("LOOPVIEW_DEMO_NOW", NOW.to_string()).output().expect("run loopview")
}

fn json(args: &[&str]) -> Value {
    let out = run(args);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("stdout is one JSON object")
}

/// Epoch seconds of a `YYYY-MM-DDTHH:MM:SSZ` string (the JSON form of `last_record`). None when absent.
fn epoch(text: Option<&str>) -> i64 {
    let Some(t) = text else { return i64::MIN };
    let n = |a: usize, b: usize| t[a..b].parse::<i64>().unwrap();
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    // days from civil (Howard Hinnant), proleptic Gregorian
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19)
}

/// `(id, last_record epoch)` of each session, in output order. A session with no activity sorts as i64::MIN.
fn rows(doc: &Value) -> Vec<(String, i64)> {
    doc["sessions"]
        .as_array()
        .expect("sessions array")
        .iter()
        .map(|s| (s["id"].as_str().unwrap().to_string(), epoch(s["last_record"].as_str())))
        .collect()
}

#[test]
fn since_keeps_only_sessions_active_in_the_window() {
    let all = rows(&json(&["--json", "--demo"]));
    let cutoff = NOW - 3600;
    let want: Vec<String> = all.iter().filter(|(_, t)| *t >= cutoff).map(|(id, _)| id.clone()).collect();
    let doc = json(&["--json", "--demo", "--since", "1h"]);
    let got: Vec<String> = rows(&doc).into_iter().map(|(id, _)| id).collect();
    assert_eq!(got, want, "--since 1h keeps the sessions with activity in the last hour");
    assert!(
        !want.is_empty() && want.len() < all.len(),
        "fixture must split the sessions, got {} of {}",
        want.len(),
        all.len()
    );
    assert_eq!(doc["truncated"].as_u64(), Some((all.len() - want.len()) as u64));
}

#[test]
fn limit_keeps_the_newest_n_newest_first() {
    let mut all = rows(&json(&["--json", "--demo"]));
    all.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    let doc = json(&["--json", "--demo", "--limit", "2"]);
    let got = rows(&doc);
    assert_eq!(got, all[..2].to_vec(), "--limit 2 keeps the two newest, newest first");
    assert_eq!(doc["truncated"].as_u64(), Some((all.len() - 2) as u64));
}

#[test]
fn truncated_is_absent_when_nothing_is_left_out() {
    let all = rows(&json(&["--json", "--demo"]));
    let doc = json(&["--json", "--demo", "--limit", "1000"]);
    assert_eq!(rows(&doc).len(), all.len());
    assert!(doc.get("truncated").is_none(), "no truncated key when the filter removes nothing");
}

#[test]
fn since_and_limit_combine() {
    let all = rows(&json(&["--json", "--demo"]));
    let cutoff = NOW - 86_400;
    let mut want: Vec<(String, i64)> = all.iter().filter(|(_, t)| *t >= cutoff).cloned().collect();
    want.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    want.truncate(1);
    let doc = json(&["--json", "--demo", "--since", "1d", "--limit", "1"]);
    assert_eq!(rows(&doc), want);
    assert_eq!(doc["truncated"].as_u64(), Some((all.len() - 1) as u64));
}

#[test]
fn plain_output_honours_limit() {
    let full = run(&["--plain", "--demo"]);
    let some = run(&["--plain", "--demo", "--limit", "1"]);
    assert_eq!(some.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&some.stdout).len() < String::from_utf8_lossy(&full.stdout).len(),
        "--plain --limit 1 prints fewer bytes than the full plain output"
    );
}

#[test]
fn bad_since_exits_2_with_an_example() {
    for bad in ["", "m", "5x", "1.5h", "-1h", "99999999999999999999d"] {
        let out = run(&["--json", "--demo", "--since", bad]);
        assert_eq!(out.status.code(), Some(2), "--since {bad:?} exits 2");
        assert!(String::from_utf8_lossy(&out.stderr).contains("for example"), "--since {bad:?} shows an example");
    }
}

#[test]
fn bad_limit_exits_2_with_an_example() {
    for bad in ["", "0", "-1", "abc", "1.5"] {
        let out = run(&["--json", "--demo", "--limit", bad]);
        assert_eq!(out.status.code(), Some(2), "--limit {bad:?} exits 2");
        assert!(String::from_utf8_lossy(&out.stderr).contains("for example"), "--limit {bad:?} shows an example");
    }
}

#[test]
fn bad_since_zero_exits_2_with_an_example() {
    for zero in ["0s", "0m", "0h", "0d", "00m"] {
        let out = run(&["--json", "--demo", "--since", zero]);
        assert_eq!(out.status.code(), Some(2), "--since {zero} exits 2");
        assert!(String::from_utf8_lossy(&out.stderr).contains("for example"), "--since {zero} shows an example");
    }
}

#[test]
fn session_lookup_ignores_since_and_limit() {
    // 3b5f82e6 is the oldest demo session: --limit 1 and --since 1s would both drop it.
    let id = "3b5f82e6";
    for flag in [["--limit", "1"], ["--since", "1s"]] {
        let plain_bare = run(&["--plain", "--demo", "--session", id]);
        let plain_flag = run(&["--plain", "--demo", "--session", id, flag[0], flag[1]]);
        assert_eq!(plain_flag.status.code(), Some(0), "--plain --session {id} {flag:?} finds the session");
        assert_eq!(plain_flag.stdout, plain_bare.stdout, "--plain --session {id} {flag:?} prints what it prints alone");

        let doc = json(&["--json", "--demo", "--session", id, flag[0], flag[1]]);
        let ids: Vec<String> = rows(&doc).into_iter().map(|(i, _)| i).collect();
        assert!(ids.iter().any(|i| i.starts_with(id)), "--json --session {id} {flag:?} keeps the session, got {ids:?}");
        assert!(doc.get("truncated").is_none(), "--session sets no truncated count");
    }
}

#[test]
fn since_units_s_m_h_d_all_parse() {
    for ok in ["30s", "5m", "2h", "1d"] {
        let out = run(&["--json", "--demo", "--since", ok]);
        assert_eq!(out.status.code(), Some(0), "--since {ok} is valid");
    }
}
