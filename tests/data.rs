//! Parsing of the metrics file (read only). Invented fixtures only.
use std::path::Path;

use loopview::data::{self, parse_iso, CardState, State};

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NO_AREAS: &str = include_str!("fixtures/metrics_no_areas.json");
const TRUNCATED: &str = include_str!("fixtures/truncated_metrics.txt");

#[test]
fn good_file_parses_every_section() {
    let m = data::parse(GOOD).unwrap();
    assert_eq!(m.overall, State::Red);
    assert_eq!(m.metrics.len(), 5);
    assert_eq!(m.cards.len(), 4);
    assert_eq!(m.executors.len(), 2);
    assert_eq!(m.reviewers.len(), 1);
    assert!(m.area("fill").is_some());
    assert!(m.context.is_some());
    assert!(m.generated_epoch.is_some());
}

#[test]
fn missing_areas_section_is_absent_not_an_error() {
    let m = data::parse(NO_AREAS).unwrap();
    assert!(m.area("fill").is_none());
    assert_eq!(m.cards.len(), 1);
}

#[test]
fn truncated_json_is_one_clear_error() {
    let e = data::parse(TRUNCATED).unwrap_err();
    assert!(e.contains("not valid JSON"), "{e}");
    assert!(!e.contains('\n'));
}

#[test]
fn load_names_the_path_and_the_fix() {
    let e = data::load(Path::new("tests/fixtures/no_such_file.json")).unwrap_err();
    assert!(e.contains("no_such_file.json"), "{e}");
    assert!(
        e.contains("--demo")
            && e.contains("https://github.com/khmoiz/loopview/blob/main/docs/schema/metrics.schema.json"),
        "{e}"
    );
}

#[test]
fn metrics_rank_worst_first_then_by_name() {
    let m = data::parse(GOOD).unwrap();
    let names: Vec<&str> = m.ranked_metrics().iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names[0], "done_without_ack");
    assert_eq!(names[1], "pass_at_1");
    assert_eq!(names[2], "escalation_rate");
    assert_eq!(names.last().copied(), Some("unhooked_actions"));
}

#[test]
fn null_metric_value_is_unknown_state() {
    let m = data::parse(GOOD).unwrap();
    let schema = m.metrics.iter().find(|x| x.name == "schema_fault_rate").unwrap();
    assert_eq!(schema.value, None);
    assert_eq!(schema.state, State::Unknown);
    assert_eq!(State::Unknown.rank(), State::Amber.rank());
}

#[test]
fn card_state_and_final_action_follow_the_counts() {
    let m = data::parse(GOOD).unwrap();
    let by_id = |id: &str| m.cards.iter().find(|c| c.id == id).unwrap();
    assert_eq!(by_id("t_0a1b2c01").state(), CardState::Green);
    assert_eq!(by_id("t_0a1b2c02").state(), CardState::Amber);
    assert_eq!(by_id("t_0a1b2c02").final_action(), "done without ack");
    assert_eq!(by_id("t_0a1b2c03").state(), CardState::Red);
    assert_eq!(by_id("t_0a1b2c04").state(), CardState::Open);
}

#[test]
fn card_trail_is_rebuilt_in_order_from_counts() {
    let m = data::parse(GOOD).unwrap();
    let c = m.cards.iter().find(|c| c.id == "t_0a1b2c02").unwrap();
    assert_eq!(c.trail(), vec!["receipt", "verdict fail", "receipt", "verdict pass"]);
}

#[test]
fn unknown_tokens_and_cost_stay_none() {
    let m = data::parse(GOOD).unwrap();
    let c = m.cards.iter().find(|c| c.id == "t_0a1b2c03").unwrap();
    assert_eq!(c.tokens_in, None);
    assert_eq!(c.cost_usd, None);
    let ctx = m.context_groups("per_model");
    assert_eq!(ctx[0].cost_usd, None);
}

#[test]
fn iso_time_applies_the_offset() {
    let local = parse_iso("2026-11-15T10:00:00-05:00").unwrap();
    let utc = parse_iso("2026-11-15T10:00:00Z").unwrap();
    assert_eq!(local - utc, 5 * 3600);
    assert_eq!(parse_iso("not a time"), None);
}

#[test]
fn threshold_text_names_the_limit() {
    assert!(data::threshold("pass_at_1").contains("0.6"));
    assert!(data::threshold("closed_by_override").contains("permanent record"));
    assert!(!data::threshold("review_cards").is_empty());
    assert_eq!(data::threshold("unknown_metric"), "");
}

#[test]
fn cards_and_jobs_carry_names_and_an_unknown_job_keeps_its_id() {
    let m = data::parse(GOOD).unwrap();
    let c = m.cards.iter().find(|c| c.id == "t_0a1b2c01").unwrap();
    assert_eq!(c.code.as_deref(), Some("LOOP-41"));
    assert_eq!(c.title.as_deref(), Some("invented sample one"));
    assert_eq!(m.name("t_0a1b2c01"), "LOOP-41 invented sample one");
    assert_eq!(m.name("t_0a1b2c04"), "t_0a1b2c04");
    assert_eq!(m.name("job-demo-001"), "Example Labs · ML Platform Engineer");
    assert_eq!(m.name("job-demo-002"), "job-demo-002");
}

const FLOW: &str = include_str!("fixtures/flow_fixture.json");

#[test]
fn flow_file_parses_cards_side_boxes_and_groups() {
    let f = data::parse_flow(FLOW).unwrap();
    assert_eq!(f.board, "jobhunter");
    assert_eq!(f.cards.len(), 39);
    assert_eq!(f.held, 3, "totals.blocked_deps");
    assert_eq!(f.groups(), vec!["LOOP", "P2", "P3"]);
    assert_eq!(f.owner, vec!["t_v3b_06", "t_v3b_07", "t_v3b_08"]);
    assert_eq!(f.advisor, vec!["t_v3b_02"]);
    assert_eq!(f.engine.last_events.len(), 2);
    let worker = f.cards.iter().find(|c| c.card == "t_v3b_01").unwrap();
    assert_eq!(worker.stage, "worker");
    assert_eq!(worker.wire_stage, "worker");
    assert_eq!(worker.served_model.as_deref(), Some("claude-haiku-5-5"));
    assert_eq!(worker.minutes_in_stage, Some(70.0));
    let detour = f.cards.iter().find(|c| c.card == "t_v3b_02").unwrap();
    assert_eq!((detour.wire_stage.as_str(), detour.detour_from.as_deref()), ("advisor", Some("worker")));
    let owner = f.cards.iter().find(|c| c.card == "t_v3b_06").unwrap();
    assert_eq!(owner.served_model, None, "a null model stays unknown");
}

#[test]
fn flow_file_errors_name_the_problem_on_one_line() {
    let e = data::parse_flow("{ not json").unwrap_err();
    assert!(e.contains("not valid JSON") && !e.contains('\n'), "{e}");
    let e = data::parse_flow(r#"{"generated": "x", "cards": []}"#).unwrap_err();
    assert!(e.contains("board is missing"), "{e}");
    let e = data::load_flow(Path::new("tests/fixtures/no_flow.json")).unwrap_err();
    assert!(
        e.contains("no_flow.json")
            && e.contains("--demo")
            && e.contains("https://github.com/khmoiz/loopview/blob/main/docs/schema/flow.schema.json"),
        "{e}"
    );
}

#[test]
fn flow_file_is_per_board_and_the_board_name_is_checked() {
    assert_eq!(data::flow_file("jobhunter"), Path::new("runs/loop/flow/jobhunter.json"));
    assert!(data::valid_board("jobhunter-loop_2"));
    assert!(!data::valid_board("../etc"));
    assert!(!data::valid_board("a/b"));
    assert!(!data::valid_board(""));
}

#[test]
fn models_block_gives_one_row_per_served_model_with_its_flags() {
    let m = data::parse(GOOD).unwrap();
    assert_eq!(m.models.len(), 3);
    let fallback = m.models.iter().find(|r| r.name == "claude-sonnet-5-5").unwrap();
    assert_eq!(fallback.flags, vec!["fallback from claude-haiku-5-5"]);
    assert_eq!(fallback.tokens_in, None, "null tokens stay unknown");
    let fable = m.models.iter().find(|r| r.name == "fable-5-5").unwrap();
    assert_eq!(fable.runs, Some(1));
    assert!(fable.flags.is_empty());
}

#[test]
fn a_metrics_file_without_models_has_no_rows() {
    let m = data::parse(NO_AREAS).unwrap();
    assert!(m.models.is_empty());
}

const QUEUE_FIXTURE: &str = include_str!("fixtures/queue_fixture.json");

#[test]
fn queue_file_loads_and_its_groups_add_up() {
    let q = data::parse_queue(QUEUE_FIXTURE).unwrap();
    assert_eq!(q.cards.len(), 6);
    assert_eq!(q.roles.len(), 3);
    assert_eq!(q.tiers[0], ("base".to_string(), 4));
    let sum = q.in_group("owner") + q.in_group("running") + q.in_group("ready") + q.other();
    assert_eq!(sum, q.cards.len());
    assert_eq!(q.roles.iter().map(|r| r.1).sum::<u64>() as usize, q.in_group("ready"));
    assert_eq!(q.roles.iter().map(|r| r.3).sum::<u64>() as usize, q.in_group("running"));
}

#[test]
fn queue_file_with_only_a_board_still_loads() {
    let q = data::parse_queue("{\"board\": \"x\"}").unwrap();
    assert!(q.cards.is_empty() && q.roles.is_empty());
}

#[test]
fn missing_queue_file_says_so() {
    let e = data::load_queue(std::path::Path::new("tests/fixtures/no_such_queue.json")).unwrap_err();
    assert!(e.starts_with("queue data missing") && e.contains("no_such_queue.json"), "{e}");
}

fn one_card_flow(model: &str, pin: &str, default: &str, rework: bool) -> String {
    let opt = |v: &str| if v.is_empty() { "null".to_string() } else { format!("\"{v}\"") };
    let served = if model.is_empty() { "null".to_string() } else { format!("\"{model}\"") };
    format!(
        r#"{{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","cards":[{{"card":"t_m1","code":"P4-MODEL-CLEAR","group":"P4","state":"run","wire_stage":"worker","stage":"worker","status":"running","in_stage_minutes":4.0,"profile":"worker-haiku","served_model":{served},"model_source":"span","model_pin":{pin},"profile_default":{default},"rework":{rework}}}],"side":{{}}}}"#,
        pin = opt(pin),
        default = opt(default),
    )
}

fn label_of(json: &str) -> String {
    let f = data::parse_flow(json).unwrap();
    data::model_label(&f.cards[0])
}

#[test]
fn model_label_shows_base_for_the_profile_default_on_a_base_try() {
    assert_eq!(label_of(&one_card_flow("claude-haiku-5-5", "", "claude-haiku-5-5", false)), "haiku (base)");
}

#[test]
fn model_label_shows_rework_step_for_a_higher_step_on_rework() {
    assert_eq!(label_of(&one_card_flow("claude-sonnet-5-5", "", "claude-haiku-5-5", true)), "sonnet (rework step)");
}

#[test]
fn model_label_shows_pin_when_the_served_model_is_the_card_override() {
    assert_eq!(
        label_of(&one_card_flow("claude-sonnet-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", false)),
        "sonnet (pin)"
    );
}

#[test]
fn model_label_shows_fallback_when_served_differs_from_default_and_pin() {
    assert_eq!(label_of(&one_card_flow("claude-sonnet-5-5", "", "claude-haiku-5-5", false)), "sonnet (fallback)");
}

#[test]
fn model_label_says_not_recorded_when_no_run_holds_the_served_model() {
    assert_eq!(label_of(&one_card_flow("", "", "claude-haiku-5-5", false)), "? (not recorded)");
}
