//! The actions log path: `LOOPVIEW_ACTIONS_LOG`, then `XDG_STATE_HOME`, then `~/.local/state`.
//! Each test sets the env vars itself, so the real log is never touched.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use loopview::actions;

const VARS: [&str; 3] = ["LOOPVIEW_ACTIONS_LOG", "XDG_STATE_HOME", "HOME"];
/// Env is process-wide: one lock keeps these tests from seeing each other's values.
static LOCK: Mutex<()> = Mutex::new(());

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-log-path").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `f` with exactly these vars set (others unset), then restores the old values.
fn with_env(set: &[(&str, &str)], f: impl FnOnce()) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let saved: Vec<_> = VARS.iter().map(|k| (*k, std::env::var_os(k))).collect();
    for k in VARS {
        std::env::remove_var(k);
    }
    for (k, v) in set {
        std::env::set_var(k, v);
    }
    f();
    for (k, v) in saved {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
}

#[test]
fn env_override_wins_over_xdg_and_home() {
    let dir = scratch("override");
    let custom = dir.join("custom.log");
    with_env(
        &[
            ("LOOPVIEW_ACTIONS_LOG", custom.to_str().unwrap()),
            ("XDG_STATE_HOME", dir.join("xdg").to_str().unwrap()),
            ("HOME", dir.join("home").to_str().unwrap()),
        ],
        || assert_eq!(actions::log_path(), custom),
    );
}

#[test]
fn absolute_xdg_state_home_sets_the_log_dir() {
    let dir = scratch("xdg");
    let xdg = dir.join("xdg");
    with_env(&[("XDG_STATE_HOME", xdg.to_str().unwrap()), ("HOME", dir.join("home").to_str().unwrap())], || {
        assert_eq!(actions::log_path(), xdg.join("loopview/actions.log"))
    });
}

#[test]
fn home_default_when_xdg_is_unset_or_relative() {
    let dir = scratch("home");
    let home = dir.join("home");
    let expect = home.join(".local/state/loopview/actions.log");
    with_env(&[("HOME", home.to_str().unwrap())], || assert_eq!(actions::log_path(), expect));
    with_env(&[("HOME", home.to_str().unwrap()), ("XDG_STATE_HOME", "relative/state")], || {
        assert_eq!(actions::log_path(), expect, "a relative XDG_STATE_HOME is ignored")
    });
}
