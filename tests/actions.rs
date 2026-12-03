//! Actions core: config parsing, placeholder checks, runner, timeout, confirm and log. Harmless commands only.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use loopview::actions::{self, Action, Decision, Key, Load, Outcome, Pending};

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const NOW: i64 = 1_700_000_000;

/// A scratch folder for one test, under cargo's test temp dir.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn parsed(text: &str) -> actions::Config {
    actions::parse(text).unwrap_or_else(|e| panic!("should parse: {e}"))
}

fn action(text: &str, name: &str) -> Action {
    parsed(text).actions.remove(name).expect("action present")
}

fn vals<'a>(card: &'a str, code: &'a str, board: &'a str) -> [(&'a str, &'a str); 3] {
    [("card", card), ("code", code), ("board", board)]
}

fn read_log(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn missing_file_means_off() {
    assert_eq!(actions::load(&scratch("off").join("nope.toml")), Load::Off);
}

#[test]
fn valid_config_parses_with_defaults() {
    let c = parsed(
        r#"
[actions.nudge]
command = ["claude", "-p", "--no-tools", "Card {code} is stuck."]
cost = "new session, no tools, about 10k tokens"
[actions.stop]
command = ["python3", "-m", "loop", "dispatch", "stop", "{card}"]
confirm = "type the card code"
timeout_s = 5
"#,
    );
    let nudge = &c.actions["nudge"];
    assert!(!nudge.typed);
    assert_eq!(nudge.timeout, Duration::from_secs(30));
    assert_eq!(nudge.cost, "new session, no tools, about 10k tokens");
    let stop = &c.actions["stop"];
    assert!(stop.typed);
    assert_eq!(stop.timeout, Duration::from_secs(5));
}

#[test]
fn invalid_configs_are_refused_with_a_reason() {
    let bad = [
        ("[other]\nx = 1\n", "unknown key `other`"),
        ("[actions.a]\ncommand = []\n", "empty"),
        ("[actions.a]\ncommand = \"echo\"\n", "needs `command` as a list"),
        ("[actions.a]\ncommand = [\"true\"]\ntypo = 1\n", "unknown key `typo`"),
        ("[actions.a]\ncommand = [\"echo\", \"{user}\"]\n", "unknown placeholder {user}"),
        ("[actions.a]\ncommand = [\"echo\", \"{card\"]\n", "unclosed"),
        ("[actions.a]\ncommand = [\"echo\", \"x}\"]\n", "stray"),
        ("[actions.a]\ncommand = [\"true\"]\nconfirm = \"yes\"\n", "`confirm` must be"),
        ("[actions.a]\ncommand = [\"true\"]\ntimeout_s = 0\n", "timeout_s"),
        ("[actions.\"a b\"]\ncommand = [\"true\"]\n", "action name"),
        ("not toml [[[", "actions.toml:"),
    ];
    for (text, want) in bad {
        let err = actions::parse(text).expect_err(text);
        assert!(err.contains(want), "{text:?} -> {err}");
    }
}

#[test]
fn load_reports_invalid_file_and_keeps_actions_off() {
    let dir = scratch("invalid_load");
    let path = dir.join("actions.toml");
    std::fs::write(&path, "[actions.a]\ncommand = []\n").unwrap();
    assert!(matches!(actions::load(&path), Load::Invalid(_)));
}

#[test]
fn shell_text_in_a_title_never_reaches_argv() {
    // A card title is not a placeholder: only the id values are substituted.
    let a = action("[actions.nudge]\ncommand = [\"echo\", \"{code}\"]\n", "nudge");
    let title = "x; rm -rf ~ $(touch /tmp/pwned) `id`";
    let argv = actions::fill(&a.argv, &vals("c1", "ABC-1", "main")).unwrap();
    assert_eq!(argv, vec!["echo".to_string(), "ABC-1".to_string()]);
    assert!(argv.iter().all(|s| !s.contains(title)));
}

#[test]
fn placeholder_values_with_shell_or_traversal_are_refused() {
    for bad in ["a;b", "a b", "../x", "a/b", "", "a..b/"] {
        let r = actions::fill(&["echo".into(), "{card}".into()], &vals(bad, "ABC", "main"));
        assert!(r.is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn refused_run_is_logged_and_nothing_runs() {
    let dir = scratch("refused");
    let log = dir.join("actions.log");
    let a = action("[actions.retry]\ncommand = [\"touch\", \"{card}\"]\n", "retry");
    let out = actions::execute("retry", &a, &vals("../evil", "C", "main"), &log, NOW);
    assert!(matches!(out, Outcome::Refused(_)));
    let text = read_log(&log);
    assert!(text.contains("refused"), "{text}");
    assert!(!dir.join("evil").exists());
}

#[test]
fn timeout_kills_and_logs() {
    let dir = scratch("timeout");
    let log = dir.join("actions.log");
    let a = action("[actions.slow]\ncommand = [\"sleep\", \"5\"]\ntimeout_s = 1\n", "slow");
    let start = Instant::now();
    let out = actions::execute("slow", &a, &vals("c1", "C1", "main"), &log, NOW);
    assert_eq!(out, Outcome::Killed);
    assert!(start.elapsed() < Duration::from_secs(4), "killed early, not after sleep");
    assert!(read_log(&log).contains("timeout, killed"));
}

#[test]
fn exit_code_is_logged_and_output_is_not() {
    let dir = scratch("output");
    let log = dir.join("actions.log");
    // `date` prints a line that is not in argv, so the log must not contain it.
    let ok = action("[actions.say]\ncommand = [\"date\"]\n", "say");
    assert_eq!(actions::execute("say", &ok, &vals("c1", "C1", "main"), &log, NOW), Outcome::Exited(Some(0)));
    let bad = action("[actions.no]\ncommand = [\"false\"]\n", "no");
    assert_eq!(actions::execute("no", &bad, &vals("c2", "C2", "main"), &log, NOW), Outcome::Exited(Some(1)));
    let text = read_log(&log);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.lines().all(|l| l.split('\t').count() == 5), "five fields, no output: {text}");
    assert!(text.contains("exit 0") && text.contains("exit 1"), "{text}");
    assert!(text.lines().next().unwrap().contains("[\"date\"]"), "argv is logged: {text}");
}

#[test]
fn missing_program_is_logged_as_failed_to_start() {
    let dir = scratch("missing_bin");
    let log = dir.join("actions.log");
    let a = action("[actions.x]\ncommand = [\"loopview-no-such-binary-xyz\"]\n", "x");
    let out = actions::execute("x", &a, &vals("c1", "C1", "main"), &log, NOW);
    assert!(matches!(out, Outcome::Failed(_)));
    assert!(read_log(&log).contains("failed to start"));
}

#[test]
fn control_characters_cannot_break_the_log_line() {
    let line = actions::log_line(NOW, "c\n1", "nu\tdge", &["true".into()], &Outcome::Exited(Some(0)));
    assert_eq!(line.matches('\n').count(), 1, "one line only: {line:?}");
    assert_eq!(line.matches('\t').count(), 4, "{line:?}");
}

#[test]
fn enter_runs_and_any_other_key_cancels() {
    let a = action("[actions.nudge]\ncommand = [\"true\"]\n", "nudge");
    let mut p = Pending::new("nudge", &a, "c1", "C1", "main");
    assert!(p.confirm_line().contains("argv [\"true\"]"));
    assert!(p.confirm_line().contains("Cost: not given."), "{}", p.confirm_line());
    assert_eq!(p.press(Key::Char('x')), Decision::Cancel);
    let mut p = Pending::new("nudge", &a, "c1", "C1", "main");
    assert_eq!(p.press(Key::Enter), Decision::Run);
}

#[test]
fn cancel_runs_nothing() {
    let dir = scratch("cancel");
    let log = dir.join("actions.log");
    let a = action("[actions.touch]\ncommand = [\"touch\", \"{card}\"]\n", "touch");
    let mut p = Pending::new("touch", &a, "marker", "C1", "main");
    assert_eq!(p.press(Key::Other), Decision::Cancel);
    // Cancel means the runner is never called: no file, no log line.
    assert!(!dir.join("marker").exists());
    assert!(!log.exists());
}

#[test]
fn typed_confirm_needs_the_card_code() {
    let a = action("[actions.stop]\ncommand = [\"true\"]\nconfirm = \"type the card code\"\n", "stop");
    let mut p = Pending::new("stop", &a, "c1", "ABC-7", "main");
    assert!(p.confirm_line().contains("Type ABC-7"));
    for c in "ABC-8".chars() {
        p.press(Key::Char(c));
    }
    assert_eq!(p.press(Key::Enter), Decision::Wait, "wrong code does not run");
    p.press(Key::Backspace);
    p.press(Key::Char('7'));
    assert_eq!(p.press(Key::Enter), Decision::Run);
}

#[test]
fn run_through_pending_logs_once() {
    let dir = scratch("pending_run");
    let log = dir.join("actions.log");
    let a = action("[actions.nudge]\ncommand = [\"true\"]\n", "nudge");
    let mut p = Pending::new("nudge", &a, "c1", "C1", "main");
    assert_eq!(p.press(Key::Enter), Decision::Run);
    assert_eq!(p.run(&log, NOW), Outcome::Exited(Some(0)));
    assert_eq!(read_log(&log).lines().count(), 1);
}

#[test]
fn check_flags_a_broken_config_and_passes_a_good_one() {
    let dir = scratch("check_cfg");
    let path = dir.join("actions.toml");
    let fixture = [
        "--file",
        "tests/fixtures/check_planted/metrics.json",
        "--flow",
        "tests/fixtures/check_planted/flow.json",
        "--queue",
        "tests/fixtures/check_planted/queue.json",
    ];
    std::fs::write(&path, "[actions.a]\ncommand = [\"true\", \"{nope}\"]\n").unwrap();
    let out = Command::new(BIN).arg("--check").args(fixture).env(actions::ENV_CONFIG, &path).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("error ") && text.contains("(actions)"), "{text}");
    assert!(text.contains("unknown placeholder {nope}"), "{text}");

    std::fs::write(&path, "[actions.a]\ncommand = [\"true\"]\n").unwrap();
    let out = Command::new(BIN).arg("--check").args(fixture).env(actions::ENV_CONFIG, &path).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("(actions)"), "{text}");
}

/// Turns the `# BLOCK <name>` ... `# END <name>` blocks named in `on` into live TOML.
/// Every other line stays as it is.
fn uncomment_blocks(text: &str, on: &[&str]) -> String {
    let mut out = String::new();
    let mut active = false;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("# BLOCK ") {
            active = on.contains(&name);
        } else if line == "# END" || line.starts_with("# END ") {
            active = false;
        } else if active {
            out.push_str(line.strip_prefix("# ").unwrap_or(line.trim_start_matches('#')));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[test]
fn example_config_parses_for_every_cli() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/actions.example.toml")).unwrap();
    // One action name can appear once per file, so each CLI block is checked
    // on its own, with the loop block that holds retry and stop.
    let want = [("claude", "claude"), ("codex", "codex"), ("gemini", "gemini"), ("hermes", "hermes")];
    for (block, program) in want {
        let dir = scratch(&format!("example_{block}"));
        let path = dir.join("actions.toml");
        std::fs::write(&path, uncomment_blocks(&text, &[block, "loop"])).unwrap();
        let config = match actions::load(&path) {
            Load::Loaded(config) => config,
            other => panic!("{block} block: {other:?}"),
        };
        for name in ["nudge", "nudge_full", "retry", "stop"] {
            assert!(config.actions.contains_key(name), "{block} block lacks {name}");
        }
        assert_eq!(config.actions["nudge"].argv[0], program, "{block}");
        assert_eq!(config.actions["nudge_full"].argv[0], program, "{block}");
        assert!(config.actions["stop"].typed, "stop must need the card code typed");
    }
}
