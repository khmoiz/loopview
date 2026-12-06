//! `--dry-clean`: a temp git repo with a merged, an unmerged, a dirty and a busy worktree. Synthetic files only.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![b'x'; bytes]).unwrap();
}

/// Builds the temp repo: main, plus four worktrees with a `target/` folder each.
fn fixture(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("wtdisk-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo.join("README.md"), 10);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    // Merged and clean: branch points at main, so it is an ancestor of main.
    git(&repo, &["worktree", "add", "-q", "-b", "feat/merged", root.join("wt-merged").to_str().unwrap()]);
    write(&root.join("wt-merged/target/debug/app.bin"), 2000);

    // Unmerged: one commit that main does not have.
    git(&repo, &["worktree", "add", "-q", "-b", "feat/open", root.join("wt-unmerged").to_str().unwrap()]);
    write(&root.join("wt-unmerged/feature.txt"), 5);
    git(&root.join("wt-unmerged"), &["add", "."]);
    git(&root.join("wt-unmerged"), &["commit", "-q", "-m", "open work"]);
    write(&root.join("wt-unmerged/target/debug/app.bin"), 1000);

    // Merged but dirty: an untracked file outside the build folder.
    git(&repo, &["worktree", "add", "-q", "-b", "feat/dirty", root.join("wt-dirty").to_str().unwrap()]);
    write(&root.join("wt-dirty/notes.txt"), 3);
    write(&root.join("wt-dirty/target/debug/app.bin"), 1000);

    // Merged, clean, but a live process has it as cwd.
    git(&repo, &["worktree", "add", "-q", "-b", "feat/busy", root.join("wt-busy").to_str().unwrap()]);
    write(&root.join("wt-busy/target/debug/app.bin"), 1000);
    root
}

fn run_json(repo: &Path) -> serde_json::Value {
    let out = Command::new(BIN).args(["--dry-clean"]).arg(repo).arg("--json").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn only_the_merged_clean_idle_worktree_is_listed_and_nothing_is_deleted() {
    let root = fixture("basic");
    let repo = root.join("repo");
    // A busy cwd: a sleep process started inside wt-busy (killed at the end).
    let mut busy =
        Command::new("sleep").arg("60").current_dir(root.join("wt-busy")).stdout(Stdio::null()).spawn().unwrap();
    let v = run_json(&repo);
    let _ = busy.kill();
    let _ = busy.wait();
    // Windows has no process check, so it lists nothing and skips all four.
    if cfg!(windows) {
        assert_eq!(v["safe"].as_array().unwrap().len(), 0, "{v}");
        assert_eq!(v["no_data"].as_array().unwrap().len(), 4, "{v}");
        assert_eq!(v["no_data"][0]["reason"], "process check not available on Windows", "{v}");
        return;
    }
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["default_branch"], "main");
    let safe = v["safe"].as_array().unwrap();
    assert_eq!(safe.len(), 1, "{v}");
    assert!(safe[0]["path"].as_str().unwrap().ends_with("wt-merged"), "{v}");
    assert_eq!(safe[0]["branch"], "feat/merged");
    assert_eq!(safe[0]["bytes"], 2000);
    assert_eq!(v["bytes_total"], 2000);
    assert_eq!(v["skipped"], 3, "unmerged, dirty and busy are skipped: {v}");
    // Dry run: every build folder is still there.
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
    assert!(root.join("wt-unmerged/target/debug/app.bin").exists());
    assert!(root.join("wt-dirty/target/debug/app.bin").exists());
}

#[test]
fn plain_output_names_the_safe_folder_and_the_count() {
    let root = fixture("plain");
    let out = Command::new(BIN).args(["--dry-clean"]).arg(root.join("repo")).arg("--plain").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    if cfg!(windows) {
        assert!(text.starts_with("Dry clean: 0 safe build folder(s), 0 B"), "{text}");
        assert!(text.contains("No data: 4."), "{text}");
        assert!(text.contains("process check not available on Windows"), "{text}");
        return;
    }
    assert!(text.starts_with("Dry clean: 2 safe build folder(s), 2.9 KB"), "{text}");
    assert!(text.contains("feat/merged  2.0 KB"), "{text}");
    assert!(!text.contains("feat/open") && !text.contains("feat/dirty"), "{text}");
    assert!(!text.contains('\u{1b}'), "no escape codes");
}

#[test]
fn a_folder_that_is_not_a_repo_exits_1_with_one_line() {
    // Outside the worktree: a folder under target/ would sit inside this repo and count as one.
    let dir = std::env::temp_dir().join(format!("loopview-wtdisk-not-a-repo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = Command::new(BIN).args(["--dry-clean"]).arg(&dir).arg("--json").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("loopview: not a git repo"), "{err}");
    assert!(err.contains("pass a repo, not a folder of worktrees: loopview --dry-clean <repo>"), "{err}");
}

/// A repo on `main` with x=0, z=0, and one worktree for `branch` (no target folder yet). Returns (root, repo).
#[cfg(not(windows))]
fn merge_repo(name: &str, branch: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("wtdisk-merge-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(repo.join("x.txt"), "0\n").unwrap();
    std::fs::write(repo.join("z.txt"), "0\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    let wt = root.join("wt");
    git(&repo, &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()]);
    write(&wt.join("target/debug/app.bin"), 500);
    (root, repo, wt)
}

/// Paths and `merged_by` of the safe entries in a `--dry-clean --json` result.
#[cfg(not(windows))]
fn safe_list(v: &serde_json::Value) -> Vec<(String, String)> {
    v["safe"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap().to_string(), e["merged_by"].as_str().unwrap().to_string()))
        .collect()
}

#[cfg(not(windows))]
#[test]
fn a_squash_merged_worktree_is_listed_as_squash() {
    let (_root, repo, wt) = merge_repo("squash", "feat/squash");
    std::fs::write(wt.join("sq.txt"), "one\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "feature"]);
    // The squash merge: the same change as one new commit on main.
    std::fs::write(repo.join("sq.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "squash feature"]);

    let v = run_json(&repo);
    let safe = safe_list(&v);
    assert_eq!(safe.len(), 1, "{v}");
    assert!(safe[0].0.ends_with("wt"), "{v}");
    assert_eq!(safe[0].1, "squash", "{v}");
}

#[cfg(not(windows))]
#[test]
fn a_branch_with_one_commit_after_the_squash_is_not_listed() {
    let (_root, repo, wt) = merge_repo("extra", "feat/extra");
    std::fs::write(wt.join("sq.txt"), "one\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "feature"]);
    std::fs::write(repo.join("sq.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "squash feature"]);
    // One more commit on the branch after the squash: its change is not on main.
    std::fs::write(wt.join("extra.txt"), "more\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "more work"]);

    let v = run_json(&repo);
    assert_eq!(safe_list(&v).len(), 0, "{v}");
    assert_eq!(v["skipped"], 1, "{v}");
}

#[cfg(not(windows))]
#[test]
fn a_rebase_merged_worktree_with_gone_upstream_is_listed_as_same_tree() {
    let (_root, repo, wt) = merge_repo("rebase", "feat/rebase");
    // Branch: x 0 -> a. Main reaches the same tree (x a, z 0) through two commits, so no patch id matches.
    std::fs::write(wt.join("x.txt"), "a\n").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "feature"]);
    std::fs::write(repo.join("x.txt"), "a\n").unwrap();
    std::fs::write(repo.join("z.txt"), "1\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "rebased part one"]);
    std::fs::write(repo.join("z.txt"), "0\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "rebased part two"]);
    // Upstream gone: the branch tracked origin/feat/rebase, and that remote ref was then deleted.
    git(&repo, &["remote", "add", "origin", repo.to_str().unwrap()]);
    git(&repo, &["update-ref", "refs/remotes/origin/feat/rebase", "feat/rebase"]);
    git(&repo, &["branch", "-q", "--set-upstream-to=origin/feat/rebase", "feat/rebase"]);
    git(&repo, &["update-ref", "-d", "refs/remotes/origin/feat/rebase"]);

    let v = run_json(&repo);
    let safe = safe_list(&v);
    assert_eq!(safe.len(), 1, "{v}");
    assert_eq!(safe[0].1, "same_tree", "{v}");
}

/// A fake `lsof` that exits 2, first on PATH. The process check cannot run, so nothing may be listed.
#[cfg(not(windows))]
#[test]
fn a_failing_process_check_lists_nothing_and_says_why() {
    let root = fixture("pcheck");
    let fake = root.join("fakebin");
    std::fs::create_dir_all(&fake).unwrap();
    let lsof = fake.join("lsof");
    std::fs::write(&lsof, "#!/bin/sh\nexit 2\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&lsof, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap_or_default());
    let out = Command::new(BIN)
        .args(["--dry-clean"])
        .arg(root.join("repo"))
        .arg("--json")
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["safe"].as_array().unwrap().len(), 0, "{v}");
    let no_data = v["no_data"].as_array().unwrap();
    // Every worktree with a build folder: merged, busy and unmerged alike.
    assert_eq!(no_data.len(), 4, "{v}");
    for n in no_data {
        assert_eq!(n["reason"], "process check failed", "{v}");
    }
}

/// A worktree folder name with ESC and a newline: --plain escapes both, --json keeps the path as it is.
#[cfg(not(windows))]
#[test]
fn plain_output_escapes_control_characters_in_paths() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wtdisk-esc");
    let _ = std::fs::remove_dir_all(&root);
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    let wt = root.join("wt\u{1b}[31mred\nname");
    git(&repo, &["worktree", "add", "-q", "-b", "feat/esc", wt.to_str().unwrap()]);
    write(&wt.join("target/debug/app.bin"), 300);

    let plain = Command::new(BIN).args(["--dry-clean"]).arg(&repo).arg("--plain").output().unwrap();
    assert_eq!(plain.status.code(), Some(0));
    let text = String::from_utf8(plain.stdout).unwrap();
    assert!(!text.contains('\u{1b}'), "raw ESC in plain output: {text:?}");
    assert!(text.contains("wt\\u{1b}[31mred\\u{a}name"), "path not escaped: {text:?}");
    // Header, one folder line, the skipped line and the confirm line: a raw newline in the path would add one.
    assert_eq!(text.lines().count(), 4, "{text:?}");

    let json = run_json(&repo);
    assert_eq!(json["safe"][0]["path"], wt.display().to_string().as_str());
}

/// Runs `--dry-clean --json` and returns the confirm code.
#[cfg(unix)]
fn dry_code(repo: &Path) -> String {
    run_json(repo)["confirm"].as_str().unwrap().to_string()
}

/// Runs `--clean <repo> --confirm <code> --json` with the actions log at `log`. Returns (exit code, JSON).
#[cfg(unix)]
fn clean_json(repo: &Path, code: &str, log: &Path) -> (Option<i32>, serde_json::Value) {
    let out = Command::new(BIN)
        .arg("--clean")
        .arg(repo)
        .args(["--confirm", code, "--json"])
        .env("LOOPVIEW_ACTIONS_LOG", log)
        .output()
        .unwrap();
    (out.status.code(), serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null))
}

#[cfg(unix)]
#[test]
fn clean_with_the_code_frees_only_the_merged_clean_idle_folder() {
    let root = fixture("clean-happy");
    let repo = root.join("repo");
    let log = root.join("actions.log");
    let mut busy =
        Command::new("sleep").arg("60").current_dir(root.join("wt-busy")).stdout(Stdio::null()).spawn().unwrap();
    let code = dry_code(&repo);
    let (exit, v) = clean_json(&repo, &code, &log);
    let _ = busy.kill();
    let _ = busy.wait();
    assert_eq!(exit, Some(0), "{v}");
    assert_eq!(v["bytes_freed_total"], 2000, "{v}");
    assert_eq!(v["freed"][0]["bytes_freed"], 2000, "{v}");
    assert_eq!(v["freed"][0]["merged_by"], "ancestor", "{v}");
    assert!(!root.join("wt-merged/target").exists());
    // The worktree itself and its .git stay.
    assert!(root.join("wt-merged/README.md").exists() && root.join("wt-merged/.git").exists());
    // Unmerged, dirty and busy worktrees keep their build folders.
    assert!(root.join("wt-unmerged/target/debug/app.bin").exists());
    assert!(root.join("wt-dirty/target/debug/app.bin").exists());
    assert!(root.join("wt-busy/target/debug/app.bin").exists());
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("\tclean\twt-merged\t2000 bytes\tancestor"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_wrong_code_refuses_with_exit_4_and_deletes_nothing() {
    let root = fixture("clean-wrong");
    let repo = root.join("repo");
    let (exit, v) = clean_json(&repo, "00000000", &root.join("actions.log"));
    assert_eq!(exit, Some(4), "{v}");
    assert_eq!(v["confirm"], dry_code(&repo), "the refusal prints the new list and code: {v}");
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
    assert!(!root.join("actions.log").exists());
}

#[cfg(unix)]
#[test]
fn a_list_change_after_the_dry_run_refuses() {
    let root = fixture("clean-changed");
    let repo = root.join("repo");
    let code = dry_code(&repo);
    // The size changes: the list (and the code) changes.
    write(&root.join("wt-merged/target/debug/more.bin"), 5000);
    let (exit, _) = clean_json(&repo, &code, &root.join("actions.log"));
    assert_eq!(exit, Some(4));
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
    // A worktree that turns busy after the dry run leaves the list: refused, it stays.
    let code = dry_code(&repo);
    let mut busy =
        Command::new("sleep").arg("60").current_dir(root.join("wt-merged")).stdout(Stdio::null()).spawn().unwrap();
    let (exit, _) = clean_json(&repo, &code, &root.join("actions.log"));
    let _ = busy.kill();
    let _ = busy.wait();
    assert_eq!(exit, Some(4));
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
    // A worktree that turns dirty after the dry run: refused, it stays.
    let code = dry_code(&repo);
    write(&root.join("wt-merged/new.txt"), 1);
    let (exit, _) = clean_json(&repo, &code, &root.join("actions.log"));
    assert_eq!(exit, Some(4));
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_target_is_refused_and_a_symlink_inside_target_is_not_followed() {
    use loopview::worktree_disk::remove_build_dir;
    let root = fixture("clean-symlink");
    let outside = root.join("outside");
    write(&outside.join("keep.txt"), 7);
    let roots = vec![root.join("wt-merged"), root.join("wt-unmerged")];
    // A symlink inside target, to a folder outside: the link goes, the outside file stays.
    std::os::unix::fs::symlink(&outside, root.join("wt-merged/target/link")).unwrap();
    assert!(remove_build_dir(&root.join("wt-merged"), &roots).is_ok());
    assert!(!root.join("wt-merged/target").exists());
    assert!(outside.join("keep.txt").exists());
    // target itself is a symlink: refused, nothing behind it is touched.
    std::os::unix::fs::symlink(&outside, root.join("wt-merged/target")).unwrap();
    assert_eq!(remove_build_dir(&root.join("wt-merged"), &roots), Err("build folder is a symlink".into()));
    assert!(outside.join("keep.txt").exists());
    // A folder that is not a listed worktree: refused.
    assert_eq!(remove_build_dir(&root.join("wt-dirty"), &roots), Err("not a listed worktree".into()));
    assert!(root.join("wt-dirty/target/debug/app.bin").exists());
}

#[test]
fn clean_needs_a_confirm_code() {
    let out = Command::new(BIN).args(["--clean", "."]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[cfg(unix)]
#[test]
fn an_unwritable_log_skips_the_delete() {
    use std::os::unix::fs::PermissionsExt;
    let root = fixture("clean-nolog");
    let repo = root.join("repo");
    // The folder stays writable (the lock lives there). Only the log file is read-only.
    let locked = root.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    let log = locked.join("actions.log");
    std::fs::write(&log, "").unwrap();
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o444)).unwrap();
    let code = dry_code(&repo);
    let (exit, v) = clean_json(&repo, &code, &log);
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(exit, Some(0), "{v}");
    assert_eq!(v["freed"].as_array().unwrap().len(), 0, "{v}");
    assert_eq!(v["skipped"][0]["reason"], "cannot write the actions log", "{v}");
    // The log takes no line for the folder: the removing line failed.
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "");
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
}

/// Starts `--clean` with the confirm code and the test pause. Output is piped.
#[cfg(unix)]
fn spawn_clean(repo: &Path, code: &str, log: &Path, pause_ms: &str) -> std::process::Child {
    Command::new(BIN)
        .arg("--clean")
        .arg(repo)
        .args(["--confirm", code, "--json"])
        .env("LOOPVIEW_ACTIONS_LOG", log)
        .env("LOOPVIEW_CLEAN_TEST_PAUSE_MS", pause_ms)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Polls `check` for up to 10 s. True when it turned true.
#[cfg(unix)]
fn wait_until(check: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if check() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

#[cfg(unix)]
#[test]
fn two_cleans_at_once_one_frees_and_the_other_exits_4_with_no_delete_and_no_log_line() {
    let root = fixture("clean-lock");
    let repo = root.join("repo");
    let log = root.join("actions.log");
    let lock = root.join("clean.lock");
    let code = dry_code(&repo);
    // A holds the lock for 2 s (test pause), so B starts while A is running.
    let a = spawn_clean(&repo, &code, &log, "2000");
    assert!(wait_until(|| lock.exists()), "A never took the lock");
    let b = Command::new(BIN)
        .arg("--clean")
        .arg(&repo)
        .args(["--confirm", &code, "--json"])
        .env("LOOPVIEW_ACTIONS_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(b.status.code(), Some(4), "{}", String::from_utf8_lossy(&b.stderr));
    assert!(
        String::from_utf8_lossy(&b.stderr).contains("another clean is running"),
        "{}",
        String::from_utf8_lossy(&b.stderr)
    );
    assert!(b.stdout.is_empty());
    let a = a.wait_with_output().unwrap();
    assert_eq!(a.status.code(), Some(0), "{}", String::from_utf8_lossy(&a.stderr));
    let v: serde_json::Value = serde_json::from_slice(&a.stdout).unwrap();
    // wt-merged (2000) and wt-busy (1000, idle here: no live cwd) are both merged and clean.
    assert_eq!(v["bytes_freed_total"], 3000, "{v}");
    assert!(!root.join("wt-merged/target").exists());
    // Only A wrote: one `removing` line and one result line.
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("\tclean\twt-merged\t").count(), 2, "{text}");
    assert!(!text.contains("another clean"), "{text}");
    // The lock file stays in place after the run.
    assert!(lock.exists());
}

/// Child side of `a_lock_held_by_an_exited_process_does_not_block`. Runs only when the env var is set:
/// takes the OS lock, then returns, so the process exits while holding it.
#[cfg(unix)]
#[test]
fn lock_child_takes_the_lock_and_exits() {
    let Ok(path) = std::env::var("LOOPVIEW_TEST_LOCK_CHILD") else { return };
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path).unwrap();
    file.lock().unwrap();
}

#[cfg(unix)]
#[test]
fn a_lock_held_by_an_exited_process_does_not_block() {
    let root = fixture("clean-exited");
    let repo = root.join("repo");
    let log = root.join("actions.log");
    let lock = root.join("clean.lock");
    // A child process takes the lock and exits. The OS frees the lock at exit.
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["lock_child_takes_the_lock_and_exits", "--exact", "--nocapture"])
        .env("LOOPVIEW_TEST_LOCK_CHILD", &lock)
        .status()
        .unwrap();
    assert!(status.success());
    let code = dry_code(&repo);
    let (exit, v) = clean_json(&repo, &code, &log);
    assert_eq!(exit, Some(0), "{v}");
    assert_eq!(v["bytes_freed_total"], 3000, "{v}");
    assert!(!root.join("wt-merged/target").exists());
    // The lock file stays in place.
    assert!(lock.exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_at_the_lock_path_is_refused_and_its_target_is_not_touched() {
    let root = fixture("clean-symlock");
    let repo = root.join("repo");
    let log = root.join("actions.log");
    let target = root.join("elsewhere.txt");
    write(&target, 4);
    std::os::unix::fs::symlink(&target, root.join("clean.lock")).unwrap();
    let code = dry_code(&repo);
    let out = Command::new(BIN)
        .arg("--clean")
        .arg(&repo)
        .args(["--confirm", &code, "--json"])
        .env("LOOPVIEW_ACTIONS_LOG", &log)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4), "{}", String::from_utf8_lossy(&out.stderr));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("clean.lock is a symlink"), "{err}");
    assert!(err.contains("Delete it"), "{err}");
    assert!(out.stdout.is_empty());
    // Nothing is deleted, and the symlink target is not opened or changed.
    assert!(root.join("wt-merged/target/debug/app.bin").exists());
    assert_eq!(std::fs::read(&target).unwrap(), vec![b'x'; 4]);
    assert!(!log.exists());
}

#[cfg(unix)]
#[test]
fn a_result_line_lost_after_the_removing_line_warns_and_marks_the_json() {
    use std::os::unix::fs::PermissionsExt;
    let root = fixture("clean-lostlog");
    let repo = root.join("repo");
    let log = root.join("actions.log");
    let code = dry_code(&repo);
    let child = spawn_clean(&repo, &code, &log, "3000");
    // The `removing` line is in. Make the log read-only before the result line (test pause gives the time).
    assert!(wait_until(|| std::fs::read_to_string(&log).is_ok_and(|t| t.contains("\tremoving\t"))));
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o444)).unwrap();
    let out = child.wait_with_output().unwrap();
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let err = String::from_utf8_lossy(&out.stderr);
    // Which folder gets the read-only window depends on the order, so the test reads the name from the warning.
    let warn =
        err.lines().find(|l| l.starts_with("loopview: result not written for ")).unwrap_or_else(|| panic!("{err}"));
    let folder = warn.rsplit('/').next().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["log"], "result not written", "{v}");
    // The delete still ran: the `removing` line was written first.
    assert!(!root.join(folder).join("target").exists(), "{folder}");
}
