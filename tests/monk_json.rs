//! `last_snapshot` end to end: a synthetic repo with a `refs/monk` snapshot, a synthetic Claude Code transcript whose
//! cwd is that repo, and the built binary. Session A has a snapshot and gets `last_snapshot`; session B has none and
//! gets no key. `--tier summary` never carries the field. The repo and transcripts live in the test's own folder.
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NO_ACTIONS_CONFIG: &str = "tests/fixtures/no_such_actions.toml";
const SESSION_A: &str = "aa000381-0000-4000-8000-000000000001";
const SESSION_B: &str = "bb000381-0000-4000-8000-000000000002";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A fresh folder for this test: `<target tmp>/monk-json-<name>`.
fn folder(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("monk-json-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("folder");
    d
}

/// A repo with one snapshot under `refs/monk/feat%2Fx/1` whose trailers name session A. It is dated 60 s before `now`.
fn repo_with_snapshot(root: &Path, now: i64) -> PathBuf {
    let repo = root.join("demo-api");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "."]);
    let date = format!("@{} +0000", now - 60);
    let msg = format!("snap\n\nMonk-Session: {SESSION_A}\nMonk-Event: pre-merge\n");
    let out = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit-tree",
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            "-m",
            &msg,
        ])
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("commit-tree runs");
    assert!(out.status.success(), "commit-tree: {}", String::from_utf8_lossy(&out.stderr));
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    git(&repo, &["update-ref", "refs/monk/feat%2Fx/1", &sha]);
    repo
}

/// A minimal Claude Code transcript for `id` in a folder under `<home>/.claude/projects`, with its cwd set to `cwd`.
fn transcript(home: &Path, id: &str, cwd: &Path, now: i64) {
    let dir = home.join(".claude/projects/-demo-api");
    std::fs::create_dir_all(&dir).unwrap();
    let ts = chrono_free_iso(now - 120);
    let line = format!(
        "{{\"type\":\"user\",\"sessionId\":\"{id}\",\"timestamp\":\"{ts}\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":\"hi\"}}}}\n",
        cwd.display()
    );
    std::fs::write(dir.join(format!("{id}.jsonl")), line).unwrap();
}

/// `YYYY-MM-DDTHH:MM:SSZ` for an epoch time (UTC), without a date crate.
fn chrono_free_iso(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // Civil date from day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

fn run(home: &Path, args: &[&str]) -> Value {
    let out = Command::new(BIN)
        .env("HOME", home)
        .env("LOOPVIEW_ACTIONS_CONFIG", NO_ACTIONS_CONFIG)
        .env("LOOPVIEW_ACTIONS_LOG", home.join("actions.log"))
        .env("TZ", "UTC")
        .args(args)
        .output()
        .expect("loopview runs");
    assert!(out.status.success(), "loopview {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("json output")
}

fn session<'a>(doc: &'a Value, id: &str) -> &'a Value {
    doc["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == id).expect("session in output")
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

#[test]
fn json_shows_last_snapshot_only_for_the_session_it_names() {
    let now = now();
    let root = folder("json");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, now);
    transcript(&home, SESSION_A, &repo, now);
    transcript(&home, SESSION_B, &repo, now);
    let doc = run(&home, &["--claude-code", "--json"]);

    let a = session(&doc, SESSION_A);
    let snap = &a["last_snapshot"];
    assert_eq!(snap["ref"], "refs/monk/feat%2Fx/1");
    assert_eq!(snap["branch"], "feat/x");
    assert_eq!(snap["event"], "pre-merge");
    let age = snap["age_secs"].as_i64().expect("age_secs is a number");
    assert!((50..=600).contains(&age), "age_secs {age} is not about 60 s");

    let b = session(&doc, SESSION_B);
    assert!(b.get("last_snapshot").is_none(), "session B must not get a snapshot key: {b}");
}

#[test]
fn summary_tier_never_carries_last_snapshot() {
    let now = now();
    let root = folder("summary");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, now);
    transcript(&home, SESSION_A, &repo, now);
    let doc = run(&home, &["--claude-code", "--json", "--tier", "summary"]);
    let a = session(&doc, SESSION_A);
    assert!(a.get("last_snapshot").is_none(), "summary row carries last_snapshot: {a}");
}
