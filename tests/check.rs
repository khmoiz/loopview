//! `loopview --check`: one test per check on the planted fixture, plus the demo, exit codes and file shape.
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");
const PLANTED: &str = "tests/fixtures/check_planted";

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(BIN).arg("--check").args(args).output().unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

fn planted() -> (Option<i32>, String) {
    run(&[
        "--file",
        &format!("{PLANTED}/metrics.json"),
        "--flow",
        &format!("{PLANTED}/flow.json"),
        "--queue",
        &format!("{PLANTED}/queue.json"),
    ])
}

/// True when one finding line has this level and this check name.
fn finding(out: &str, level: &str, check: &str) -> bool {
    out.lines().any(|l| l.starts_with(&format!("{level} ")) && l.contains(&format!("({check}):")))
}

/// A scratch folder for one test. It is under cargo's test temp dir, never in the repo.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

macro_rules! planted_check {
    ($name:ident, $level:literal, $check:literal) => {
        #[test]
        fn $name() {
            let (code, out) = planted();
            assert_eq!(code, Some(1), "{out}");
            assert!(finding(&out, $level, $check), "no {} ({}) finding in:\n{out}", $level, $check);
        }
    };
}

planted_check!(generated_future_is_an_error, "error", "generated-future");
planted_check!(overall_state_is_a_warning, "warn", "overall-state");
planted_check!(card_codes_unique_is_an_error, "error", "card-codes-unique");
planted_check!(total_tokens_is_an_error, "error", "total-tokens");
planted_check!(model_tokens_is_an_error, "error", "model-tokens");
planted_check!(cache_hit_is_a_warning, "warn", "cache-hit");
planted_check!(system_cards_is_an_error, "error", "system-cards");
planted_check!(system_done_is_an_error, "error", "system-done");
planted_check!(done_without_ack_is_an_error, "error", "done-without-ack");
planted_check!(role_cost_is_an_error, "error", "role-cost");
planted_check!(stage_known_is_an_error, "error", "stage-known");
planted_check!(state_known_is_a_warning, "warn", "state-known");
planted_check!(parent_exists_is_an_error, "error", "parent-exists");
planted_check!(blocked_deps_is_an_error, "error", "blocked-deps");
planted_check!(owner_box_is_an_error, "error", "owner-box");
planted_check!(advisor_box_is_an_error, "error", "advisor-box");
planted_check!(queue_depth_is_an_error, "error", "queue-depth");
planted_check!(queue_running_is_an_error, "error", "queue-running");
planted_check!(queue_role_known_is_a_warning, "warn", "queue-role-known");
planted_check!(card_identity_is_an_error, "error", "card-identity");

#[test]
fn card_ids_unique_is_an_error_in_flow_and_queue() {
    let (_, out) = planted();
    assert!(finding(&out, "error", "card-ids-unique") && out.contains("flow t_a4"), "{out}");
    assert!(out.contains("queue t_a2 (card-ids-unique)"), "{out}");
}

#[test]
fn the_planted_fixture_names_every_planted_mistake_and_counts_them() {
    let (code, out) = planted();
    assert_eq!(code, Some(1));
    assert!(out.lines().last().unwrap().starts_with("errors: 20, warnings: 4"), "{out}");
}

#[test]
fn demo_check_exits_zero_with_no_findings() {
    let out = Command::new(BIN).args(["--demo", "--check"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(text, "errors: 0, warnings: 0\n");
}

#[test]
fn a_missing_metrics_file_is_an_error() {
    let (code, out) = run(&[
        "--file",
        "tests/fixtures/none.json",
        "--flow",
        "tests/fixtures/none_flow.json",
        "--queue",
        "tests/fixtures/none_q.json",
    ]);
    assert_eq!(code, Some(1), "{out}");
    assert!(finding(&out, "error", "file-missing"), "{out}");
    assert!(finding(&out, "warn", "file-missing"), "a missing flow or queue file is a warning:\n{out}");
    assert!(out.contains("Fix: copy the shape of demo/metrics.json"), "{out}");
}

#[test]
fn missing_flow_and_queue_files_are_warnings_only() {
    let dir = scratch("missing_flow_queue");
    let metrics = dir.join("metrics.json");
    std::fs::write(
        &metrics,
        r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "green", "metrics": {}}, "cards": []}"#,
    )
    .unwrap();
    let (code, out) = run(&[
        "--file",
        metrics.to_str().unwrap(),
        "--flow",
        dir.join("no_flow.json").to_str().unwrap(),
        "--queue",
        dir.join("no_queue.json").to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(out.lines().filter(|l| l.starts_with("warn ")).count(), 2, "{out}");
    assert!(out.ends_with("errors: 0, warnings: 2\n"), "{out}");
}

#[test]
fn a_missing_section_is_an_error() {
    let dir = scratch("sections");
    let metrics = dir.join("metrics.json");
    std::fs::write(&metrics, r#"{"generated": "2020-01-01T00:00:00Z", "cards": []}"#).unwrap();
    let (code, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(finding(&out, "error", "sections") && out.contains("health"), "{out}");
}

#[test]
fn invalid_json_is_a_json_shape_error() {
    let dir = scratch("json_shape");
    let metrics = dir.join("metrics.json");
    std::fs::write(&metrics, r#"{"generated": "2020-01-01T00:00:00Z", "health": "#).unwrap();
    let (code, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(finding(&out, "error", "json-shape"), "{out}");
}

#[test]
fn a_generated_time_that_is_missing_or_not_iso_is_an_error() {
    let dir = scratch("generated");
    let health = r#""health": {"overall": "green", "metrics": {}}, "cards": []"#;
    for body in [format!("{{{health}}}"), format!(r#"{{"generated": "yesterday", {health}}}"#)] {
        let metrics = dir.join("metrics.json");
        std::fs::write(&metrics, body).unwrap();
        let (code, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
        assert_eq!(code, Some(1), "{out}");
        assert!(finding(&out, "error", "generated"), "{out}");
    }
}

#[test]
fn check_writes_nothing_and_leaves_the_fixture_as_it_was() {
    let files = ["metrics.json", "flow.json", "queue.json"];
    let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(format!("{PLANTED}/{f}")).unwrap()).collect();
    let (_, _) = planted();
    let after: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(format!("{PLANTED}/{f}")).unwrap()).collect();
    assert_eq!(before, after);
    let entries = std::fs::read_dir(PLANTED).unwrap().count();
    assert_eq!(entries, files.len(), "check must not create files next to the fixture");
}

#[test]
fn a_card_with_no_stage_is_not_a_stage_error() {
    let dir = scratch("no_stage");
    let flow = dir.join("flow.json");
    let body = r#"{"board": "main", "generated": "2020-01-01T00:00:00Z", "group_names": {"API": "api"}, "groups": {"API": {}}, "totals": {"blocked_deps": 0}, "side": {"owner": {"cards": []}, "advisor": {"cards": []}}, "cards": [{"card": "t_1", "code": "API-1", "group": "API", "title": "[dev] one", "state": "queued", "status": "ready", "parents": []}]}"#;
    std::fs::write(&flow, body).unwrap();
    let (_, out) = run(&["--file", "none", "--flow", flow.to_str().unwrap(), "--queue", "none"]);
    assert!(!out.contains("(stage-known)"), "{out}");
}

#[test]
fn control_characters_in_a_finding_are_printed_as_escapes() {
    let dir = scratch("escape");
    let metrics = dir.join("metrics.json");
    let body = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "green", "metrics": {}}, "cards": [{"card": "t_c1", "code": "API-\u001b]0;PWNED\u0007\u001b[31m", "total_tokens": 5, "tokens_in": 1, "tokens_out": 1}]}"#;
    std::fs::write(&metrics, body).unwrap();
    let (code, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(finding(&out, "error", "total-tokens"), "{out}");
    assert!(out.chars().all(|c| !c.is_control() || c == '\n'), "raw control character in:\n{out:?}");
    assert!(out.contains("API-\\u{1b}]0;PWNED\\u{7}\\u{1b}[31m"), "{out}");
}

#[test]
fn a_token_sum_that_overflows_is_an_error_not_a_crash() {
    let dir = scratch("overflow");
    let metrics = dir.join("metrics.json");
    let body = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "green", "metrics": {}}, "cards": [{"card": "t_c1", "code": "API-1", "total_tokens": 0, "tokens_in": 18446744073709551615, "tokens_out": 1}], "models": {"m-1": {"tokens_in": 18446744073709551615, "fresh_in": 18446744073709551615, "cache_write": 1, "cache_read": 0}}}"#;
    std::fs::write(&metrics, body).unwrap();
    let (code, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("(total-tokens): tokens_in 18446744073709551615 + tokens_out 1 overflow"), "{out}");
    assert!(finding(&out, "error", "model-tokens"), "{out}");
}

#[test]
fn one_card_is_written_as_1_card() {
    let dir = scratch("plural");
    let metrics = dir.join("metrics.json");
    let body = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "green", "metrics": {}}, "system": {"cards": 2}, "cards": [{"card": "t_c1", "code": "API-1"}]}"#;
    std::fs::write(&metrics, body).unwrap();
    let (_, out) = run(&["--file", metrics.to_str().unwrap(), "--flow", "none", "--queue", "none"]);
    assert!(out.contains("the file lists 1 card"), "{out}");
    assert!(!out.contains("1 cards"), "{out}");
}
