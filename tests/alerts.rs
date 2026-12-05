//! `[alerts]` in the actions config: parsing, the alert runner, and `--watch` end to end with a stub command.
//! Stubs and kill tests use `sh` and `sleep`, so they run on Unix only. Parsing tests run everywhere.
use std::path::{Path, PathBuf};

use loopview::actions::{self, Alerts};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("alerts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn alerts_table_parses_to_argv_per_event() {
    let c = actions::parse("[alerts]\nusage_threshold = ['notify', '--channel', 'ops']\n").unwrap();
    assert_eq!(c.alerts["usage_threshold"], ["notify", "--channel", "ops"]);
    assert!(c.actions.is_empty());
}

#[test]
fn unknown_event_name_is_refused_in_one_line() {
    let err = actions::parse("[alerts]\nno_such_event = ['x']\n").unwrap_err();
    assert_eq!(err, "actions.toml: [alerts] unknown event name `no_such_event`");
    assert!(!err.contains('\n'));
}

#[test]
fn placeholders_in_alert_argv_are_refused() {
    for argv in ["['x', '{card}']", "['x', '{code}']", "['x', '{event}']", "['x', 'a}b']"] {
        let err = actions::parse(&format!("[alerts]\nlimit_stopped = {argv}\n")).unwrap_err();
        assert!(err.contains("placeholder"), "{argv}: {err}");
    }
}

#[test]
fn empty_or_non_string_alert_argv_is_refused() {
    assert!(actions::parse("[alerts]\nlooping = []\n").unwrap_err().contains("is empty"));
    assert!(actions::parse("[alerts]\nlooping = ['']\n").unwrap_err().contains("is empty"));
    assert!(actions::parse("[alerts]\nlooping = [1]\n").unwrap_err().contains("strings only"));
}

#[test]
fn no_alerts_table_means_no_alert_commands() {
    let dir = scratch("none");
    assert_eq!(actions::alerts_from(&dir.join("missing.toml")), Alerts::default());
    let path = dir.join("actions.toml");
    std::fs::write(&path, "[actions.nudge]\ncommand = ['echo', 'x']\n").unwrap();
    assert!(actions::alerts_from(&path).commands.is_empty());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use loopview::actions::Outcome;
    use serde_json::Value;

    const BIN: &str = env!("CARGO_BIN_EXE_loopview");

    /// The stub: `sh -c 'cat > "$0"' OUT` writes its stdin to OUT. Argv only, no placeholder.
    fn stub(out: &Path) -> Vec<String> {
        vec!["sh".into(), "-c".into(), "cat > \"$0\"".into(), out.display().to_string()]
    }

    #[test]
    fn stub_gets_the_exact_event_line_on_stdin() {
        let dir = scratch("stdin");
        let (out, log) = (dir.join("got.txt"), dir.join("alerts.log"));
        let line = "{\"event\":\"usage_threshold\",\"percent\":85.0}";
        let outcome =
            actions::run_alert_with("usage_threshold", &stub(&out), line, &log, 1_700_000_000, Duration::from_secs(10));
        assert_eq!(outcome, Outcome::Exited(Some(0)));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("{line}\n"));
        let logged = std::fs::read_to_string(&log).unwrap();
        assert_eq!(logged.lines().count(), 1, "one log line per run: {logged}");
        let fields: Vec<&str> = logged.trim_end().split('\t').collect();
        assert_eq!(fields.len(), 5, "{logged}");
        assert_eq!((fields[1], fields[2], fields[3]), ("alert", "usage_threshold", "exit 0"));
        assert!(fields[4].ends_with(" ms"), "{logged}");
        assert!(!logged.contains("percent"), "no output text in the log: {logged}");
    }

    #[test]
    fn command_past_timeout_is_killed_and_logged() {
        let dir = scratch("kill");
        let log = dir.join("alerts.log");
        let argv = vec!["sleep".to_string(), "10".to_string()];
        let start = Instant::now();
        let outcome = actions::run_alert_with("looping", &argv, "{}", &log, 1_700_000_000, Duration::from_secs(1));
        assert_eq!(outcome, Outcome::Killed);
        assert!(start.elapsed() < Duration::from_secs(5), "watch was blocked past the timeout");
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(logged.contains("\talert\tlooping\ttimeout, killed\t"), "{logged}");
    }

    /// Starts `--watch --json --claude-code DIR` with the given actions config. Lines come on a channel.
    fn start(dir: &Path, config: &Path, log: &Path) -> (Child, mpsc::Receiver<String>) {
        let mut child = Command::new(BIN)
            .args(["--watch", "--json", "--claude-code"])
            .arg(dir)
            .env(actions::ENV_CONFIG, config)
            .env(actions::ENV_LOG, log)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        std::thread::sleep(Duration::from_millis(1000));
        (child, rx)
    }

    fn transcript_dir(name: &str) -> PathBuf {
        let d = scratch(name);
        std::fs::create_dir_all(d.join("proj")).unwrap();
        d
    }

    /// A transcript with an old record time, so health stays null and the only event is `session_started`.
    fn add_session(d: &Path, id: &str) {
        let line = format!(
            "{{\"type\":\"assistant\",\"sessionId\":\"{id}\",\"timestamp\":\"2020-01-01T00:00:00Z\",\"cwd\":\"/work/demo\",\"requestId\":\"r1\",\"uuid\":\"u1\",\"message\":{{\"id\":\"m1\",\"model\":\"model-a\",\"content\":[],\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}}}\n"
        );
        std::fs::write(d.join("proj").join(format!("{id}.jsonl")), line).unwrap();
    }

    fn wait_for_file(path: &Path) -> Option<String> {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Ok(text) = std::fs::read_to_string(path) {
                if text.ends_with('\n') {
                    return Some(text);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn watch_runs_the_stub_for_a_mapped_event_with_the_exact_line() {
        let dir = transcript_dir("watch-stub");
        let (out, log) = (dir.join("stdin.txt"), dir.join("alerts.log"));
        let config = dir.join("actions.toml");
        let argv: Vec<String> = stub(&out);
        let quoted: Vec<String> = argv.iter().map(|a| format!("'{a}'")).collect();
        std::fs::write(&config, format!("[alerts]\nsession_started = [{}]\n", quoted.join(", "))).unwrap();
        let (mut child, rx) = start(&dir, &config, &log);
        add_session(&dir, "s1");
        let event = rx.recv_timeout(Duration::from_secs(10)).expect("event line");
        let stdin_text = wait_for_file(&out);
        // The log line comes after the stub exits, so wait for it before the watch is killed.
        let logged = wait_for_file(&log);
        child.kill().unwrap();
        let _ = child.wait();
        assert_eq!(stdin_text.as_deref(), Some(format!("{event}\n").as_str()));
        let v: Value = serde_json::from_str(&event).unwrap();
        assert_eq!((&v["event"], &v["session"]), (&Value::from("session_started"), &Value::from("s1")));
        let logged = logged.expect("one log line after the run");
        assert!(logged.contains("\talert\tsession_started\texit 0\t"), "{logged}");
    }

    #[test]
    fn no_alerts_table_runs_nothing_for_an_event() {
        let dir = transcript_dir("watch-off");
        let (out, log) = (dir.join("stdin.txt"), dir.join("alerts.log"));
        let config = dir.join("actions.toml");
        // An actions table with a command, but no [alerts]: the watch must not run it.
        std::fs::write(
            &config,
            format!("[actions.nudge]\ncommand = [\"sh\", \"-c\", \"cat > '{}'\"]\n", out.display()),
        )
        .unwrap();
        let (mut child, rx) = start(&dir, &config, &log);
        add_session(&dir, "s1");
        let _event = rx.recv_timeout(Duration::from_secs(10)).expect("event line");
        std::thread::sleep(Duration::from_millis(1500));
        child.kill().unwrap();
        let _ = child.wait();
        assert!(!out.exists(), "no [alerts] table, yet a command ran");
        assert!(!std::fs::read_to_string(&log).unwrap_or_default().contains("alert"));
    }

    #[test]
    fn stub_that_never_reads_stdin_is_killed_at_the_timeout() {
        let dir = scratch("nostdin");
        let log = dir.join("alerts.log");
        // A line far larger than the pipe buffer, and a child that never reads it.
        let line = "x".repeat(1 << 20);
        let argv = vec!["sleep".to_string(), "10".to_string()];
        let start = Instant::now();
        let outcome = actions::run_alert_with("looping", &argv, &line, &log, 1_700_000_000, Duration::from_secs(1));
        assert_eq!(outcome, Outcome::Killed);
        assert!(start.elapsed() < Duration::from_secs(5), "the stdin write blocked past the timeout");
    }

    #[test]
    fn three_slow_alerts_in_one_read_share_the_budget_and_skip_the_rest() {
        let dir = scratch("budget");
        let log = dir.join("alerts.log");
        let slow = vec!["sleep".to_string(), "5".to_string()];
        let runs = [
            ("session_started", slow.as_slice(), "{}"),
            ("looping", slow.as_slice(), "{}"),
            ("limit_stopped", slow.as_slice(), "{}"),
        ];
        let start = Instant::now();
        actions::run_alerts(&runs, &log, 1_700_000_000, Duration::from_secs(1));
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(3), "budget of 1 s took {elapsed:?}");
        let logged = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines.len(), 3, "one log line per alert: {logged}");
        assert!(lines[0].contains("\talert\tsession_started\ttimeout, killed\t"), "{logged}");
        assert!(lines[1].contains("\talert\tlooping\tskipped\t0 ms"), "{logged}");
        assert!(lines[2].contains("\talert\tlimit_stopped\tskipped\t0 ms"), "{logged}");
    }
}
