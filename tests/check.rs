//! `loopview --check`: one test per check on the planted fixture, plus the demo, exit codes and file shape.
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// A path that never exists. The actions config env var points here, so tests never read the real `~/.config`.
const NO_ACTIONS_CONFIG: &str = "tests/fixtures/no_such_actions.toml";

/// The binary with the actions config pinned to a missing file: actions are off, as on a clean machine.
fn bin() -> Command {
    let mut cmd = Command::new(BIN);
    cmd.env("LOOPVIEW_ACTIONS_CONFIG", NO_ACTIONS_CONFIG);
    cmd.env("LOOPVIEW_ACTIONS_LOG", concat!(env!("CARGO_TARGET_TMPDIR"), "/check-actions.log"));
    cmd
}
const PLANTED: &str = "tests/fixtures/check_planted";

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = bin().arg("--check").args(args).output().unwrap();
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
    let out = bin().args(["--demo", "--check"]).output().unwrap();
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
    assert!(
        out.contains(
            "Fix: copy the shape in https://github.com/khmoiz/loopview/blob/main/docs/schema/metrics.schema.json"
        ),
        "{out}"
    );
    assert!(!has_repo_path(&out), "repo-relative path in --check output:\n{out}");
}

/// True when a word in `text` is a repo-relative `demo/` or `docs/` path (a URL is not one).
fn has_repo_path(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || "()<>\"'".contains(c))
        .any(|w| w.starts_with("demo/") || w.starts_with("docs/"))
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

// ---- the stages and format rules, on the six-stage fixture with one edit each ----------------

const SIX: &str = "tests/fixtures/flow_six_stages.json";
const SIX_LIST: &str = "\"stages\": [\"queued\", \"plan\", \"build\", \"test\", \"review\", \"done\"]";

/// `--check` on the six-stage flow file after one edit, with no metrics or queue file.
fn six_edited(name: &str, edit: impl FnOnce(String) -> String) -> String {
    let body = std::fs::read_to_string(SIX).unwrap();
    let edited = edit(body.clone());
    assert_ne!(edited, body, "the edit changed nothing");
    let dir = scratch(name);
    let flow = dir.join("flow.json");
    std::fs::write(&flow, edited).unwrap();
    run(&["--file", "none", "--flow", flow.to_str().unwrap(), "--queue", "none"]).1
}

fn count(out: &str, check: &str) -> usize {
    out.lines().filter(|l| l.contains(&format!("({check}):"))).count()
}

#[test]
fn six_stages_fixture_has_no_stage_rule_findings() {
    let (_, out) = run(&["--file", "none", "--flow", SIX, "--queue", "none"]);
    for check in ["stages-shape", "stages-too-many", "stages-unique", "wire-known", "format-shape", "format-known"] {
        assert_eq!(count(&out, check), 0, "{out}");
    }
}

#[test]
fn wire_known_warns_once_for_a_wire_stage_the_list_does_not_name() {
    let out = six_edited("wire_known", |b| b.replace("\"wire_stage\": \"test\"", "\"wire_stage\": \"deploy\""));
    assert_eq!(count(&out, "wire-known"), 1, "{out}");
    assert!(finding(&out, "warn", "wire-known"), "{out}");
    assert_eq!(count(&out, "stage-known"), 0, "stage \"test\" is in the list: {out}");
}

#[test]
fn wire_known_does_not_warn_for_an_advisor_wire_stage_the_list_does_not_name() {
    let out =
        six_edited("wire_known_advisor", |b| b.replace("\"wire_stage\": \"test\"", "\"wire_stage\": \"advisor\""));
    assert_eq!(count(&out, "wire-known"), 0, "advisor is a side box, not a column: {out}");
}

#[test]
fn wire_known_exempts_done_and_queued_cards() {
    let out = six_edited("wire_known_exempt", |b| {
        b.replace("\"wire_stage\": \"done\"", "\"wire_stage\": \"nowhere\"")
            .replace("\"wire_stage\": \"queued\"", "\"wire_stage\": \"nowhere\"")
    });
    assert_eq!(count(&out, "wire-known"), 0, "done and queued cards go to their own columns: {out}");
}

#[test]
fn wire_known_matches_worker_exactly_with_no_alias() {
    let out = six_edited("wire_known_worker", |b| {
        b.replace(SIX_LIST, "\"stages\": [\"queued\", \"plan\", \"worker\", \"test\", \"review\", \"done\"]").replace(
            "\"wire_stage\": \"build\", \"stage\": \"build\"",
            "\"wire_stage\": \"worker\", \"stage\": \"worker\"",
        )
    });
    assert_eq!(count(&out, "wire-known"), 0, "worker is named in the list: {out}");
    assert_eq!(count(&out, "stage-known"), 0, "{out}");
    let out = six_edited("wire_known_no_alias", |b| {
        b.replace(SIX_LIST, "\"stages\": [\"queued\", \"plan\", \"executor\", \"test\", \"review\", \"done\"]")
            .replace("\"wire_stage\": \"build\"", "\"wire_stage\": \"worker\"")
    });
    assert_eq!(count(&out, "wire-known"), 1, "worker must not match executor: {out}");
}

#[test]
fn stages_unique_warns_once_and_names_the_repeated_stage() {
    let out = six_edited("stages_unique", |b| b.replace("\"plan\", \"build\"", "\"plan\", \"build\", \"build\""));
    assert_eq!(count(&out, "stages-unique"), 1, "{out}");
    assert!(finding(&out, "warn", "stages-unique"), "{out}");
    assert!(out.contains("\"build\" appears more than once"), "{out}");
}

#[test]
fn stages_shape_warns_when_stages_is_not_a_list() {
    let out =
        six_edited("stages_not_list", |b| b.replace(SIX_LIST, "\"stages\": \"queued,plan,build,test,review,done\""));
    assert!(finding(&out, "warn", "stages-shape"), "{out}");
}

#[test]
fn stages_shape_warns_for_a_non_string_entry() {
    let out = six_edited("stages_entry", |b| b.replace("\"plan\", \"build\"", "\"plan\", 5, \"build\""));
    assert_eq!(count(&out, "stages-shape"), 1, "{out}");
    assert!(finding(&out, "warn", "stages-shape"), "{out}");
}

#[test]
fn stages_shape_warns_for_an_empty_or_control_only_name() {
    let out =
        six_edited("stages_empty", |b| b.replace("\"plan\", \"build\"", "\"plan\", \"\", \"\\u0007\", \"build\""));
    assert_eq!(count(&out, "stages-shape"), 1, "{out}");
    assert!(!out.contains('\u{7}'), "a control character reached the output: {out}");
}

#[test]
fn stages_too_many_is_a_warning_and_the_output_stays_small() {
    let names: Vec<String> = (0..20_000).map(|i| format!("s{i}")).collect();
    let list = serde_json::to_string(&names).unwrap();
    let start = std::time::Instant::now();
    let out = six_edited("stages_too_many", |b| b.replace(SIX_LIST, &format!("\"stages\": {list}")));
    assert!(start.elapsed().as_secs() < 1, "too slow");
    assert!(finding(&out, "warn", "stages-too-many"), "{out}");
    assert_eq!(count(&out, "stages-too-many"), 1, "{out}");
    assert!(out.len() < 2_000, "the output grew with the stage list ({} bytes)", out.len());
}

#[test]
fn long_stage_name_is_cut_to_60_characters() {
    let long = "x".repeat(100);
    let out =
        six_edited("stages_long", |b| b.replace("\"plan\", \"build\"", &format!("\"plan\", \"{long}\", \"{long}\"")));
    assert!(out.contains(&format!("{}…", "x".repeat(59))), "{out}");
    assert!(!out.contains(&"x".repeat(60)), "{out}");
}

#[test]
fn format_shape_warns_when_format_is_not_a_positive_integer() {
    let out = six_edited("format_shape", |b| b.replace("\"format\": 2", "\"format\": \"3\""));
    assert_eq!(count(&out, "format-shape"), 1, "{out}");
    assert!(finding(&out, "warn", "format-shape"), "{out}");
    assert_eq!(count(&out, "format-known"), 0, "a string format is not a newer format: {out}");
}

#[test]
fn format_known_warns_once_for_a_format_above_2() {
    let out = six_edited("format_known", |b| b.replace("\"format\": 2", "\"format\": 3"));
    assert_eq!(count(&out, "format-known"), 1, "{out}");
    assert!(finding(&out, "warn", "format-known"), "{out}");
}

#[test]
fn stage_known_errors_for_a_card_stage_the_file_does_not_name_and_skips_the_list() {
    let out = six_edited("stage_known", |b| b.replace("\"stage\": \"build\"", "\"stage\": \"nope\""));
    assert!(finding(&out, "error", "stage-known"), "{out}");
    assert!(out.contains("is not in stages"), "{out}");
    assert!(!out.contains("queued, plan"), "the stage list must not be printed in a finding:\n{out}");
    assert_eq!(count(&out, "stage-known"), 1, "{out}");
}

#[test]
fn stage_known_says_past_the_first_16_for_a_card_on_the_17th_stage() {
    // Seventeen names; the card sits on the seventeenth, which the viewer does not read.
    let names: Vec<String> = (0..17).map(|i| format!("\"s{i}\"")).collect();
    let list = format!("\"stages\": [{}]", names.join(", "));
    let out = six_edited("stage_past_16", |b| {
        b.replace(SIX_LIST, &list).replace("\"stage\": \"test\"", "\"stage\": \"s16\"")
    });
    let line = out.lines().find(|l| l.contains("ALPHA-4") && l.contains("(stage-known):")).unwrap_or_default();
    assert!(line.contains("stage \"s16\" is past the first 16 stages, which the viewer does not read"), "{out}");
    assert!(!line.contains("is not in stages"), "{out}");
}

#[test]
fn check_with_missing_actions_config_equals_clean_home_with_no_env_override() {
    // Clean HOME, no env var: the default path is missing, so actions are off. Same output as an env var that points at a missing file.
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("check_clean_home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let clean = Command::new(BIN)
        .arg("--check")
        .arg("--demo")
        .env("HOME", &home)
        .env_remove("LOOPVIEW_ACTIONS_CONFIG")
        .output()
        .unwrap();
    let pinned = bin().arg("--check").arg("--demo").output().unwrap();
    assert_eq!(clean.status.code(), pinned.status.code());
    let (clean_out, pinned_out) = (String::from_utf8(clean.stdout).unwrap(), String::from_utf8(pinned.stdout).unwrap());
    assert_eq!(clean_out, pinned_out);
    assert!(!pinned_out.contains("(actions)"), "no actions finding");
}

#[test]
fn check_names_the_schema_once_for_a_file_with_findings() {
    let (_, out) = planted();
    assert!(out.lines().any(|l| l.starts_with("error metrics ")), "{out}");
    assert_eq!(
        out.matches("schema for metrics: https://github.com/khmoiz/loopview/blob/main/docs/schema/metrics.schema.json")
            .count(),
        1,
        "{out}"
    );
    assert!(!has_repo_path(&out), "repo-relative path in --check output:\n{out}");
}
