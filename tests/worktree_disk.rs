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
        assert_eq!(v["skipped"], 4, "{v}");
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
        assert!(text.contains("Skipped: 4"), "{text}");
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
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("loopview: not a git repo"));
}
