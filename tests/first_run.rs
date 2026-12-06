//! A run with no flags and no metrics file names the next step. HOME and the working folder are temp folders.
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// A fresh temp folder, removed by the caller.
fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-first-run-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `loopview` with no flags in `cwd`, with HOME set to `home`. Returns (exit code, stderr).
fn run(cwd: &Path, home: &Path) -> (i32, String) {
    let out = Command::new(BIN).current_dir(cwd).env("HOME", home).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn no_data_names_demo_and_no_source_lines() {
    let home = temp("empty");
    let cwd = temp("empty-cwd");
    let (code, err) = run(&cwd, &home);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("try loopview --demo"), "{err}");
    assert!(!err.contains("found "), "{err}");
    assert!(!err.contains(home.to_str().unwrap()), "temp path in output: {err}");
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&cwd);
}

/// True when a word in `text` is a repo-relative `demo/` or `docs/` path (a URL is not one).
fn has_repo_path(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || "()<>\"'".contains(c))
        .any(|w| w.starts_with("demo/") || w.starts_with("docs/"))
}

#[test]
fn first_run_message_names_no_repo_path() {
    let home = temp("no-repo-path");
    let cwd = temp("no-repo-path-cwd");
    let (_, err) = run(&cwd, &home);
    assert!(!has_repo_path(&err), "repo-relative path in first-run output: {err}");
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&cwd);
}

#[test]
fn empty_hermes_folder_gives_no_hermes_line() {
    let home = temp("hermes-empty");
    let cwd = temp("hermes-empty-cwd");
    std::fs::create_dir_all(home.join(".hermes")).unwrap();
    let (code, err) = run(&cwd, &home);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("try loopview --demo"), "{err}");
    assert!(!err.contains("--hermes"), "{err}");
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&cwd);
}

#[test]
fn fake_codex_folder_names_codex() {
    let home = temp("codex");
    let cwd = temp("codex-cwd");
    std::fs::create_dir_all(home.join(".codex/sessions")).unwrap();
    let (code, err) = run(&cwd, &home);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("try loopview --demo"), "{err}");
    assert!(err.contains("found Codex data: try loopview --codex"), "{err}");
    assert!(!err.contains("--claude-code") && !err.contains("--hermes"), "{err}");
    assert!(!err.contains(home.to_str().unwrap()), "temp path in output: {err}");
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&cwd);
}
