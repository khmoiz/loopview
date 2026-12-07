//! The binary: plain summary, exit codes, --help and --version. Invented fixtures only.
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// A path that never exists. The actions config env var points here, so tests never read the real `~/.config`.
const NO_ACTIONS_CONFIG: &str = "tests/fixtures/no_such_actions.toml";

/// The binary with the actions config pinned to a missing file: actions are off, as on a clean machine.
fn bin() -> Command {
    let mut cmd = Command::new(BIN);
    cmd.env("LOOPVIEW_ACTIONS_CONFIG", NO_ACTIONS_CONFIG);
    cmd.env("LOOPVIEW_ACTIONS_LOG", concat!(env!("CARGO_TARGET_TMPDIR"), "/cli-actions.log"));
    // No verdict file: the review gate's file in the real home must not change the golden output.
    cmd.env("FACTORY_VERDICTS", "tests/fixtures/no_such_verdicts.jsonl");
    cmd
}
const GOOD: &str = "tests/fixtures/metrics_good.json";
const FLOW: &str = "tests/fixtures/flow_fixture.json";

#[test]
fn plain_prints_the_overall_state_and_one_line_per_metric() {
    let out = bin().args(["--plain", "--file", GOOD]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("Overall health: red."), "{text}");
    for name in ["pass_at_1", "escalation_rate", "schema_fault_rate", "unhooked_actions", "done_without_ack"] {
        assert_eq!(text.lines().filter(|l| l.starts_with(name)).count(), 1, "{name}\n{text}");
    }
    assert!(!text.contains('\u{1b}'), "no escape codes in plain output");
}

#[test]
fn piped_stdout_is_plain_without_the_flag() {
    // Command::output() pipes stdout, so this is the non-terminal path.
    let out = bin().args(["--file", GOOD]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().starts_with("Overall health:"));
}

#[test]
fn help_lines_fit_130_columns() {
    // Longer lines wrap mid-word in a 130-column terminal (the --check help did).
    let out = bin().arg("--help").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    for line in text.lines() {
        assert!(line.chars().count() <= 130, "help line too wide: {line:?}");
    }
}

#[test]
fn filter_help_says_tui_only_because_plain_ignores_it() {
    // #304: --plain prints every session, so the help must not say --filter narrows the --plain rows.
    let out = bin().arg("--help").output().unwrap();
    let text: String = String::from_utf8(out.stdout).unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains("TUI only, not --plain"), "{text}");
}

#[test]
fn mcp_help_names_every_session_source_flag() {
    let out = bin().arg("--help").output().unwrap();
    // Clap wraps the help text; collapse the whitespace so the sentence reads whole.
    let text: String = String::from_utf8(out.stdout).unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    let at = text.find("Needs ").expect("--mcp help has a Needs sentence");
    let sentence = &text[at..text[at..].find('.').map_or(text.len(), |i| at + i)];
    for flag in ["--claude-code", "--codex", "--hermes", "--demo"] {
        assert!(sentence.contains(flag), "--mcp help lacks {flag}: {sentence}");
    }
}

#[test]
fn help_and_version_exit_zero() {
    let help = bin().arg("--help").output().unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8(help.stdout).unwrap().contains("--plain"));
    let ver = bin().arg("--version").output().unwrap();
    assert_eq!(ver.status.code(), Some(0));
    assert!(String::from_utf8(ver.stdout).unwrap().contains("loopview"));
}

#[test]
fn json_prints_one_object_whose_counts_equal_the_fixture_states() {
    let out = bin().args(["--json", "--file", GOOD, "--flow", FLOW]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    for key in ["board", "data_age_s", "counts", "lanes", "cards", "alarms"] {
        assert!(v.get(key).is_some(), "missing {key}");
    }
    for key in ["engine_errors", "refused_releases", "watch_alerts", "health"] {
        assert!(v["alarms"].get(key).is_some(), "missing alarms.{key}");
    }
    let fixture: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(FLOW).unwrap()).unwrap();
    let cards = fixture["cards"].as_array().unwrap();
    for state in ["run", "stuck", "on_you", "queued", "parked", "done"] {
        let want = cards.iter().filter(|c| c["state"] == state).count();
        assert_eq!(v["counts"][state], want, "counts.{state}");
    }
    assert_eq!(v["cards"].as_array().unwrap().len(), cards.len());
    assert_eq!(v["board"], "main");
}

#[test]
fn json_without_a_flow_file_exits_one_and_names_the_fix() {
    let out = bin().args(["--json", "--file", GOOD, "--flow", "tests/fixtures/none_flow.json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("--demo")
            && err.contains("https://github.com/khmoiz/loopview/blob/main/docs/schema/flow.schema.json"),
        "{err}"
    );
}

#[test]
fn missing_file_is_one_stderr_line_with_the_fix() {
    let out = bin().args(["--plain", "--file", "tests/fixtures/none.json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.contains("tests/fixtures/none.json")
            && err.contains("--demo")
            && err.contains("https://github.com/khmoiz/loopview/blob/main/docs/schema/metrics.schema.json"),
        "{err}"
    );
}

#[test]
fn board_label_defaults_to_main_not_the_read_only_history_name() {
    // The header draws only on a terminal, so check the parsed default shown by --help.
    let out = bin().arg("--help").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("[default: main]"), "{text}");
    assert!(!text.contains("jobhunter-loop"), "{text}");
}

#[test]
fn truncated_file_exits_one_and_names_the_path() {
    let out = bin().args(["--plain", "--file", "tests/fixtures/truncated_metrics.txt"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("truncated_metrics.txt") && err.contains("not a metrics file"), "{err}");
}

#[test]
fn demo_plain_exits_zero_and_prints_the_summary() {
    let out = bin().args(["--demo", "--plain"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("Overall health:"), "{text}");
    assert!(text.contains("Data age: 0 h"), "demo data must be fresh\n{text}");
    assert!(text.contains("Agent sessions: 10 (Claude Code 7, Codex 3)\n7f3a9c21-"), "{text}");
    assert!(text.contains("7f3a9c21 ") && text.contains(" gpt-5-codex "), "{text}");
    // --demo picks its own files, so a path flag next to it is an error, not silently ignored.
    let clash = bin().args(["--demo", "--file", "x.json"]).output().unwrap();
    assert_eq!(clash.status.code(), Some(2));
}

#[test]
fn queue_flag_reads_its_file_and_conflicts_with_demo() {
    let out = bin().args(["--plain", "--file", GOOD, "--queue", "tests/fixtures/queue_fixture.json"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Owner queue (waits on you): 1"), "{text}");
    let clash = bin().args(["--demo", "--queue", "x.json"]).output().unwrap();
    assert_eq!(clash.status.code(), Some(2));
}

#[test]
fn demo_deletes_its_temp_folder_at_exit() {
    // The child gets its own temp folder. Matching on its pid in the shared temp dir failed when a reused pid
    // matched a folder that an older run left behind.
    let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("demo-tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let child = bin()
        .args(["--demo", "--plain"])
        .envs([("TMPDIR", &tmp), ("TMP", &tmp), ("TEMP", &tmp)])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // wait_with_output returns at the child's exit: no sleep to tune.
    assert!(child.wait_with_output().unwrap().status.success());
    let left: Vec<_> = std::fs::read_dir(&tmp).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The `--demo --plain` output of the release build of `dev`, with the one clock line masked (`Data age`).
const DEMO_PLAIN_DEV: &str = include_str!("fixtures/demo_plain_dev.txt");

#[test]
fn demo_plain_output_equals_the_dev_golden_file() {
    // The golden file was saved from a release build of origin/dev. Any change to the default five-column output fails here.
    // TZ=UTC: the demo request times print in local time. The demo clock is pinned: it is the run's start otherwise.
    let out =
        bin().env("TZ", "UTC").env("LOOPVIEW_DEMO_NOW", "1764849570").args(["--demo", "--plain"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    // The zone word comes from `date +%Z`, which differs by OS (Git for Windows prints GMT for UTC). Mask it like Data age.
    let masked: Vec<String> = text
        .lines()
        .map(|l| {
            if l.starts_with("Data age: ") {
                "Data age: <masked>".to_string()
            } else if let Some(i) = l.find("times in ") {
                let rest = &l[i + "times in ".len()..];
                let end = rest.find(':').unwrap();
                format!("{}times in <zone>{}", &l[..i], &rest[end..])
            } else {
                l.to_string()
            }
        })
        .collect();
    assert_eq!(masked.join("\n"), DEMO_PLAIN_DEV.trim_end_matches('\n'));
}

#[test]
fn a_usage_error_prints_no_help_text_even_with_a_help_flag_after() {
    // clap decides: --help after -- is a positional, and --bogus is an unknown flag. Both exit 2 and print to stderr.
    for args in [&["--", "--help"][..], &["--bogus", "--help"][..]] {
        let out = bin().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn short_help_and_version_flags_combine() {
    let out = bin().arg("-hV").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().contains("Usage"));
}
