//! `--monk <REPO>` and `[monk] repos`: a session whose cwd is not a repo gets `last_snapshot` from a named repo that
//! holds a snapshot with its session id. A named path that is not a repo gives one stderr line and no failure.
//! Synthetic repos, transcripts and config live in the test's own folder.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NO_ACTIONS_CONFIG: &str = "tests/fixtures/no_such_actions.toml";
const SESSION_A: &str = "aa000384-0000-4000-8000-000000000001";
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn git(dir: &Path, args: &[&str]) -> String {
    let out =
        Command::new("git").args(["-c", "core.longpaths=true", "-C"]).arg(dir).args(args).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A fresh folder for this test, in the system temp dir. Not under the target dir: that is inside this repo, and a
/// plain folder there would read as a repo.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("loopview-monk-repos-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("folder");
    d
}

/// A commit at `t` with the trailers for `session`. No ref is set.
fn commit_at(repo: &Path, session: &str, event: &str, t: i64) -> String {
    let msg = format!("snap\n\nMonk-Session: {session}\nMonk-Event: {event}\n");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit-tree", EMPTY_TREE, "-m", &msg])
        .env("GIT_AUTHOR_DATE", format!("@{t} +0000"))
        .env("GIT_COMMITTER_DATE", format!("@{t} +0000"))
        .output()
        .expect("commit-tree runs");
    assert!(out.status.success(), "commit-tree: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repo whose `refs/monk/feat%2Fx/1` is a snapshot for SESSION_A, 60 s before `now`.
fn repo_with_snapshot(root: &Path, name: &str, now: i64) -> PathBuf {
    let repo = root.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "."]);
    let sha = commit_at(&repo, SESSION_A, "pre-merge", now - 60);
    git(&repo, &["update-ref", "refs/monk/feat%2Fx/1", &sha]);
    repo
}

/// A plain folder (not a repo) under `root`. Created inside the test folder, which is not in any repo.
fn plain_folder(root: &Path, name: &str) -> PathBuf {
    let d = root.join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A minimal Claude Code transcript for `id` whose cwd is `cwd`.
fn transcript(home: &Path, id: &str, cwd: &Path, now: i64) {
    let dir = home.join(".claude/projects/-demo");
    std::fs::create_dir_all(&dir).unwrap();
    let ts = iso(now - 120);
    let line = format!(
        "{}\n",
        serde_json::json!({
            "type": "user", "sessionId": id, "timestamp": ts, "cwd": cwd.display().to_string(),
            "message": {"role": "user", "content": "hi"}
        })
    );
    std::fs::write(dir.join(format!("{id}.jsonl")), line).unwrap();
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC) for an epoch time, without a date crate.
fn iso(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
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

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Runs the binary with `HOME` and an optional actions config. Returns the whole output.
fn run_raw(home: &Path, config: &str, args: &[&str]) -> Output {
    Command::new(BIN)
        .env("HOME", home)
        .env("LOOPVIEW_ACTIONS_CONFIG", config)
        .env("LOOPVIEW_ACTIONS_LOG", home.join("actions.log"))
        .env("TZ", "UTC")
        .args(args)
        .output()
        .expect("loopview runs")
}

fn json_ok(out: &Output) -> Value {
    assert!(out.status.success(), "loopview failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("json output")
}

fn snapshot_of(doc: &Value, id: &str) -> Value {
    let s = doc["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == id).expect("session");
    s["last_snapshot"].clone()
}

#[test]
fn monk_flag_finds_a_snapshot_for_a_session_outside_the_repo() {
    let now = now();
    let root = folder("flag");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let out = run_raw(&home, NO_ACTIONS_CONFIG, &["--claude-code", "--json", "--monk", repo.to_str().unwrap()]);
    let doc = json_ok(&out);
    let snap = snapshot_of(&doc, SESSION_A);
    assert_eq!(snap["ref"], "refs/monk/feat%2Fx/1", "no snapshot found: {doc}");
    assert_eq!(snap["event"], "pre-merge");
}

#[test]
fn without_monk_the_same_session_has_no_snapshot() {
    let now = now();
    let root = folder("without");
    let home = root.join("home");
    let _repo = repo_with_snapshot(&root, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let doc = json_ok(&run_raw(&home, NO_ACTIONS_CONFIG, &["--claude-code", "--json"]));
    assert!(snapshot_of(&doc, SESSION_A).is_null());
}

#[test]
fn config_repos_are_read_with_tilde_expansion() {
    let now = now();
    let root = folder("config");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let _repo = repo_with_snapshot(&home, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let config = root.join("actions.toml");
    std::fs::write(&config, "[monk]\nrepos = [\"~/monk-repo\"]\n").unwrap();
    let out = run_raw(&home, config.to_str().unwrap(), &["--claude-code", "--json"]);
    let doc = json_ok(&out);
    assert_eq!(snapshot_of(&doc, SESSION_A)["ref"], "refs/monk/feat%2Fx/1", "config repo not read: {doc}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.trim().is_empty(), "config with [monk] printed: {err}");
}

#[test]
fn a_path_that_is_not_a_repo_gives_one_warning_line_and_no_failure() {
    let now = now();
    let root = folder("notrepo");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    let not_repo = plain_folder(&root, "not-a-repo");
    transcript(&home, SESSION_A, &cwd, now);
    let out = run_raw(
        &home,
        NO_ACTIONS_CONFIG,
        &["--claude-code", "--json", "--monk", not_repo.to_str().unwrap(), "--monk", repo.to_str().unwrap()],
    );
    let doc = json_ok(&out);
    assert_eq!(snapshot_of(&doc, SESSION_A)["ref"], "refs/monk/feat%2Fx/1");
    let err = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = err.lines().filter(|l| l.contains("not-a-repo")).collect();
    assert_eq!(lines.len(), 1, "want one warning line, got: {err}");
    assert!(lines[0].starts_with("loopview:"), "{}", lines[0]);
}

#[test]
fn worktrees_of_one_repo_are_read_once() {
    let now = now();
    let root = folder("worktree");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "base"]);
    let wt = root.join("monk-wt");
    git(&repo, &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let out = run_raw(
        &home,
        NO_ACTIONS_CONFIG,
        &["--claude-code", "--json", "--monk", repo.to_str().unwrap(), "--monk", wt.to_str().unwrap()],
    );
    let doc = json_ok(&out);
    assert_eq!(snapshot_of(&doc, SESSION_A)["ref"], "refs/monk/feat%2Fx/1");
    assert!(String::from_utf8_lossy(&out.stderr).trim().is_empty(), "worktree printed: {:?}", out.stderr);
}

/// One `--mcp` run: each request line goes in on stdin. Returns the JSON-RPC replies, one per stdout line.
fn mcp(home: &Path, args: &[&str], lines: &[Value]) -> Vec<Value> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(BIN)
        .env("HOME", home)
        .env("LOOPVIEW_ACTIONS_CONFIG", NO_ACTIONS_CONFIG)
        .env("TZ", "UTC")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("loopview runs");
    {
        let mut stdin = child.stdin.take().unwrap();
        for line in lines {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "mcp failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).expect("json line")).collect()
}

/// The JSON body of the tools/call reply with `id`.
fn tool_body(replies: &[Value], id: u64) -> Value {
    let r = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no reply {id}: {replies:?}"));
    assert_eq!(r["result"]["isError"], false, "{r}");
    serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn mcp_call(id: u64, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

#[test]
fn mcp_detail_rows_carry_last_snapshot_from_a_monk_repo() {
    let now = now();
    let root = folder("mcp");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let lines = [mcp_call(1, "list_sessions", json!({})), mcp_call(2, "get_session", json!({"id": SESSION_A}))];
    let replies = mcp(&home, &["--mcp", "--claude-code", "--monk", repo.to_str().unwrap()], &lines);

    let listed = tool_body(&replies, 1);
    let row = listed["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == SESSION_A).expect("row");
    assert_eq!(row["last_snapshot"]["ref"], "refs/monk/feat%2Fx/1", "list_sessions: {row}");

    let got = tool_body(&replies, 2);
    let s = got["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == SESSION_A).expect("session");
    assert_eq!(s["last_snapshot"]["event"], "pre-merge", "get_session: {s}");
}

#[test]
fn mcp_summary_tier_has_no_last_snapshot() {
    let now = now();
    let root = folder("mcp-summary");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let lines = [mcp_call(1, "list_sessions", json!({}))];
    let replies =
        mcp(&home, &["--mcp", "--claude-code", "--tier", "summary", "--monk", repo.to_str().unwrap()], &lines);
    let listed = tool_body(&replies, 1);
    let row = listed["sessions"].as_array().expect("sessions").iter().find(|s| s["id"] == SESSION_A).expect("row");
    assert!(row.get("last_snapshot").is_none(), "summary row carries last_snapshot: {row}");
}

/// A hostile name: a newline, ESC and BEL, a fake second line, and a bidi override (U+202E).
#[cfg(unix)]
const HOSTILE: &str = "x\n\x1b[31mFAKE: line\x07\u{202e}evil";

/// Every stderr line must be one line with no control byte and no bidi override.
#[cfg(unix)]
fn assert_one_clean_line(err: &str) {
    let lines: Vec<&str> = err.lines().collect();
    assert_eq!(lines.len(), 1, "want one stderr line, got: {err:?}");
    assert!(lines[0].contains("is not a git repo"), "{err:?}");
    assert!(!lines[0].chars().any(|c| c.is_control() || c == '\u{202e}'), "control byte or bidi in: {err:?}");
    assert!(!err.contains("FAKE: line\n"), "fake line reached stderr: {err:?}");
}

#[cfg(unix)]
#[test]
fn hostile_monk_flag_path_gives_one_clean_warning_line() {
    let root = folder("hostile-flag");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let bad = root.join(HOSTILE);
    std::fs::create_dir_all(&bad).unwrap();
    let out = run_raw(&home, NO_ACTIONS_CONFIG, &["--claude-code", "--json", "--monk", bad.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_one_clean_line(&String::from_utf8_lossy(&out.stderr));
}

#[cfg(unix)]
#[test]
fn hostile_config_repo_gives_one_clean_warning_line() {
    let root = folder("hostile-config");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let bad = root.join(HOSTILE);
    std::fs::create_dir_all(&bad).unwrap();
    let escaped = bad
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\x1b', "\\u001b")
        .replace('\x07', "\\u0007")
        .replace('\u{202e}', "\\u202e");
    let config = root.join("actions.toml");
    std::fs::write(&config, format!("[monk]\nrepos = [\"{escaped}\"]\n")).unwrap();
    let out = run_raw(&home, config.to_str().unwrap(), &["--claude-code", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_one_clean_line(&String::from_utf8_lossy(&out.stderr));
}

#[test]
fn snapshot_dated_in_the_future_is_skipped() {
    let now = now();
    let root = folder("future");
    let home = root.join("home");
    let repo = repo_with_snapshot(&root, "monk-repo", now);
    // A forged snapshot for the same session, dated far in the future. It must not win.
    let sha = commit_at(&repo, SESSION_A, "forged", now + 999_999);
    git(&repo, &["update-ref", "refs/monk/feat%2Fy/1", &sha]);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let doc =
        json_ok(&run_raw(&home, NO_ACTIONS_CONFIG, &["--claude-code", "--json", "--monk", repo.to_str().unwrap()]));
    let snap = snapshot_of(&doc, SESSION_A);
    assert_eq!(snap["ref"], "refs/monk/feat%2Fx/1", "a future snapshot won: {snap}");
    assert_eq!(snap["event"], "pre-merge");
    assert!((50..=600).contains(&snap["age_secs"].as_i64().unwrap_or(-1)), "age is not about 60 s: {snap}");
}

#[test]
fn ref_name_is_cleaned_like_the_branch() {
    let now = now();
    let root = folder("refclean");
    let home = root.join("home");
    let repo = root.join("monk-repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "."]);
    let sha = commit_at(&repo, SESSION_A, "pre-merge", now - 60);
    git(&repo, &["update-ref", "refs/monk/feat\u{202e}x/1", &sha]);
    let cwd = plain_folder(&root, "session-cwd");
    transcript(&home, SESSION_A, &cwd, now);
    let doc =
        json_ok(&run_raw(&home, NO_ACTIONS_CONFIG, &["--claude-code", "--json", "--monk", repo.to_str().unwrap()]));
    let snap = snapshot_of(&doc, SESSION_A);
    let r = snap["ref"].as_str().expect("ref");
    assert!(r.starts_with("refs/monk/"), "{r:?}");
    assert!(!r.contains('\u{202e}'), "raw bidi override in ref: {r:?}");
}
