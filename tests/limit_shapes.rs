//! Synthetic Codex usage-limit stop and Claude Code 429 records (key shapes from local transcripts, fake values).
//! Sources: Codex CLI 0.167.0 (cli_version), Claude Code 2.1.323 (version). Health and reason follow #225.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use loopview::{claude, codex, procs};

/// The one session of a fixture dir, with health set as `loopview` sets it when the agent process is gone.
fn health_of(
    dir: &Path,
    codex_src: bool,
    now_after: i64,
) -> (Option<&'static str>, Option<&'static str>, claude::Session) {
    let mut s = if codex_src { codex::read_dir(dir).sessions } else { claude::read_dir(dir).sessions };
    assert_eq!(s.len(), 1, "one session in {}", dir.display());
    let now = s[0].last_record.expect("a record time") + now_after;
    procs::set_health(&mut s, Some(&[]), &HashMap::new(), now);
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
