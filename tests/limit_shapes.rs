//! Synthetic Codex usage-limit stop and Claude Code 429 records (key shapes from local transcripts, fake values).
//! Sources: Codex CLI 0.167.0 (cli_version), Claude Code 2.1.323 (version). Health and reason follow #225.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use loopview::{claude, codex, procs, watch};

/// The one session of a fixture dir, with health set as `loopview` sets it when the agent process is gone.
fn health_of(
    dir: &Path,
    codex_src: bool,
    now_after: i64,
) -> (Option<&'static str>, Option<&'static str>, claude::Session) {
    let mut s = if codex_src { codex::read_dir(dir).sessions } else { claude::read_dir(dir).sessions };
    assert_eq!(s.len(), 1, "one session in {}", dir.display());
    let now = s[0].last_record.expect("a record time") + now_after;
    procs::set_health(&mut s, Some(&[]), &HashMap::new(), None, now);
    (s[0].health, s[0].limit_reason, s[0].clone())
}

/// A copy of a fixture dir with one more line appended to its transcript file: the same bytes plus the new line.
fn with_line(src: &str, line: &str, tag: &str) -> PathBuf {
    let dst = std::env::temp_dir().join(format!("lv-limit-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    copy(Path::new(src), &dst);
    let file = walk_first_jsonl(&dst);
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(line);
    text.push('\n');
    std::fs::write(&file, text).unwrap();
    dst
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            copy(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn walk_first_jsonl(dir: &Path) -> PathBuf {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            if let Some(f) = Some(walk_first_jsonl(&p)).filter(|f| f.exists()) {
                return f;
            }
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            return p;
        }
    }
    PathBuf::from("/nonexistent")
}

#[test]
fn claude_429_record_is_limit_stopped_rate_limit() {
    let (health, reason, _) = health_of(Path::new("tests/fixtures/limit_shapes/claude"), false, 60);
    assert_eq!((health, reason), (Some("limit_stopped"), Some("rate_limit")));
}

#[test]
fn codex_usage_limit_stop_is_limit_stopped_usage_limit() {
    let (health, reason, _) = health_of(Path::new("tests/fixtures/limit_shapes/codex"), true, 60);
    assert_eq!((health, reason), (Some("limit_stopped"), Some("usage_limit")));
}

#[test]
fn claude_later_user_turn_ends_the_limit_stop() {
    let line = r#"{"type":"user","sessionId":"c1aude429-0000-4000-8000-000000000001","timestamp":"2026-01-02T10:05:00.000Z","cwd":"/work/demo","uuid":"u_fake_1","message":{"role":"user","content":"fake"}}"#;
    let dir = with_line("tests/fixtures/limit_shapes/claude", line, "claude-user");
    let (health, reason, _) = health_of(&dir, false, 60);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((health, reason), (Some("gone"), None));
}

#[test]
fn codex_later_turn_ends_the_limit_stop() {
    let line = r#"{"timestamp":"2026-01-02T10:05:00.000Z","type":"turn_context","payload":{"turn_id":"t2","cwd":"/tmp/proj-limit","model":"model-x"}}"#;
    let dir = with_line("tests/fixtures/limit_shapes/codex", line, "codex-turn");
    let (health, reason, _) = health_of(&dir, true, 60);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((health, reason), (Some("gone"), None));
}

#[test]
fn limit_stop_does_not_count_as_a_request_or_turn() {
    let (_, _, s) = health_of(Path::new("tests/fixtures/limit_shapes/claude"), false, 60);
    assert_eq!((s.turns, s.requests.len()), (0, 0));
}

/// A session whose newest record is `t` and whose limit stop is at `t`: a Codex usage limit, or a Claude 429.
fn stop(source: claude::Source, reason: &'static str, t: i64) -> claude::Session {
    claude::Session {
        id: "s1".into(),
        source,
        last_record: Some(t),
        limit_stop: Some((t, reason)),
        ..Default::default()
    }
}

/// Codex rate limits: the primary window at `pct`, resetting at `resets`, observed at `time`.
fn codex_rates(pct: f64, resets: i64, time: i64) -> BTreeMap<String, loopview::ratelimit::RateLimits> {
    let v = serde_json::json!({"primary": {"used_percent": pct, "window_minutes": 300, "resets_at": resets}});
    BTreeMap::from([("codex".to_string(), loopview::ratelimit::from_payload(&v, time).unwrap())])
}

/// Health of one session with the Codex hold from `rates` at `now`, no agent process running.
fn health_held(
    s: claude::Session,
    rates: &BTreeMap<String, loopview::ratelimit::RateLimits>,
    now: i64,
) -> claude::Session {
    let mut v = vec![s];
    let hold = loopview::ratelimit::codex_hold(rates, now);
    procs::set_health(&mut v, Some(&[]), &HashMap::new(), hold, now);
    v.remove(0)
}

const NOW: i64 = 2_000_000;

#[test]
fn codex_usage_stop_3h_old_is_held_until_its_window_resets() {
    let rates = codex_rates(100.0, NOW + 3600, NOW - 60);
    let s = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW);
    assert_eq!((s.health, s.limit_reason), (Some("limit_stopped"), Some("usage_limit")));
    assert_eq!(s.limit_until, Some(NOW + 3600));
}

#[test]
fn codex_usage_stop_is_not_held_after_its_window_resets() {
    let rates = codex_rates(100.0, NOW + 3600, NOW - 60);
    let s = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW + 3600);
    assert_eq!((s.health, s.limit_until), (None, None));
}

#[test]
fn codex_usage_stop_with_a_stale_snapshot_is_still_held() {
    // Last snapshot 1 h old: stale, but used share cannot fall before the reset, so it still holds.
    let rates = codex_rates(100.0, NOW + 3600, NOW - 3600);
    let s = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW);
    assert_eq!((s.health, s.limit_until), (Some("limit_stopped"), Some(NOW + 3600)));
}

#[test]
fn codex_usage_stop_with_both_windows_full_is_held_until_the_later_reset() {
    let v = serde_json::json!({
        "primary": {"used_percent": 100.0, "window_minutes": 300, "resets_at": NOW + 3600},
        "secondary": {"used_percent": 100.0, "window_minutes": 10080, "resets_at": NOW + 86400}
    });
    let rates = BTreeMap::from([("codex".to_string(), loopview::ratelimit::from_payload(&v, NOW - 60).unwrap())]);
    let s = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW);
    assert_eq!((s.health, s.limit_until), (Some("limit_stopped"), Some(NOW + 86400)));
    // Past the first reset, the second window still holds it.
    let s = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW + 3600);
    assert_eq!((s.health, s.limit_until), (Some("limit_stopped"), Some(NOW + 86400)));
}

#[test]
fn claude_429_3h_old_is_not_held() {
    let rates = codex_rates(100.0, NOW + 3600, NOW - 60);
    let s = health_held(stop(claude::Source::Claude, "rate_limit", NOW - 3 * 3600), &rates, NOW);
    assert_eq!((s.health, s.limit_until), (None, None));
}

#[test]
fn limit_stopped_event_carries_resets_at() {
    let rates = codex_rates(100.0, NOW + 3600, NOW - 60);
    let held = health_held(stop(claude::Source::Codex, "usage_limit", NOW - 3 * 3600), &rates, NOW);
    let ev = watch::diff(&watch::State::new(), &watch::state(&[held]), NOW);
    assert_eq!(ev[0]["event"], "limit_stopped");
    assert_eq!(ev[0]["resets_at"], NOW + 3600);
    let plain = health_held(stop(claude::Source::Claude, "rate_limit", NOW - 60), &rates, NOW);
    let ev = watch::diff(&watch::State::new(), &watch::state(&[plain]), NOW);
    assert_eq!(ev[0]["resets_at"], serde_json::Value::Null);
}
