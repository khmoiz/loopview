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
    assert!(e.contains("python3 -m loop metrics"), "{e}");
}

#[test]
fn metrics_rank_worst_first_then_by_name() {
    let m = data::parse(GOOD).unwrap();
    let names: Vec<&str> = m.ranked_metrics().iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names[0], "done_without_ack");
    assert_eq!(names[1], "escalation_rate");
    assert_eq!(names.last().copied(), Some("unhooked_actions"));
}

#[test]
fn null_metric_value_is_unknown_state() {
    let m = data::parse(GOOD).unwrap();
    let schema = m
        .metrics
        .iter()
        .find(|x| x.name == "schema_fault_rate")
        .unwrap();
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
    assert_eq!(
        c.trail(),
        vec!["receipt", "verdict fail", "receipt", "verdict pass"]
    );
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
    assert_eq!(
        m.name("job-demo-001"),
        "Example Labs · ML Platform Engineer"
    );
    assert_eq!(m.name("job-demo-002"), "job-demo-002");
}
