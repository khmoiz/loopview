//! The binary: plain summary, exit codes, --help and --version. Invented fixtures only.
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const GOOD: &str = "tests/fixtures/metrics_good.json";

#[test]
fn plain_prints_the_overall_state_and_one_line_per_metric() {
    let out = Command::new(BIN)
        .args(["--plain", "--file", GOOD])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("Overall health: red."), "{text}");
    for name in [
        "pass_at_1",
        "escalation_rate",
        "schema_fault_rate",
        "unhooked_actions",
        "done_without_ack",
    ] {
        assert_eq!(
            text.lines().filter(|l| l.starts_with(name)).count(),
            1,
            "{name}\n{text}"
        );
    }
    assert!(!text.contains('\u{1b}'), "no escape codes in plain output");
}

#[test]
fn piped_stdout_is_plain_without_the_flag() {
    // Command::output() pipes stdout, so this is the non-terminal path.
    let out = Command::new(BIN).args(["--file", GOOD]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .starts_with("Overall health:"));
}

#[test]
fn help_and_version_exit_zero() {
    let help = Command::new(BIN).arg("--help").output().unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8(help.stdout).unwrap().contains("--plain"));
    let ver = Command::new(BIN).arg("--version").output().unwrap();
    assert_eq!(ver.status.code(), Some(0));
    assert!(String::from_utf8(ver.stdout).unwrap().contains("loopview"));
}

#[test]
fn missing_file_is_one_stderr_line_with_the_fix() {
    let out = Command::new(BIN)
        .args(["--plain", "--file", "tests/fixtures/none.json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.contains("tests/fixtures/none.json") && err.contains("python3 -m loop metrics"),
        "{err}"
    );
}

#[test]
fn board_label_defaults_to_jobhunter_not_the_read_only_history_name() {
    // The header draws only on a terminal, so check the parsed default shown by --help.
    let out = Command::new(BIN).arg("--help").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("[default: jobhunter]"), "{text}");
    assert!(!text.contains("jobhunter-loop"), "{text}");
}

#[test]
fn truncated_file_exits_one_and_names_the_path() {
    let out = Command::new(BIN)
        .args(["--plain", "--file", "tests/fixtures/truncated_metrics.txt"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("truncated_metrics.txt") && err.contains("not a metrics file"),
        "{err}"
    );
}
