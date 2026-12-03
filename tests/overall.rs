//! Overall health is the worst of the file's `health.overall` and every metric state. Invented fixtures only.
use loopview::data::{self, State};

const GOOD: &str = include_str!("fixtures/metrics_good.json");

fn parse_with_overall(overall: &str, metric_state: &str, thresholds: &str) -> data::Metrics {
    let text = format!(
        r#"{{"generated": "2020-01-01T00:00:00Z", "health": {{"overall": "{overall}", "metrics": {{"pass_at_1": {{"value": 0.2, "state": "{metric_state}"}}}}}}, "thresholds": {thresholds}, "cards": []}}"#
    );
    data::parse(&text).unwrap()
}

#[test]
fn file_green_with_one_red_metric_is_red() {
    let m = parse_with_overall("green", "red", "{}");
    assert_eq!(m.metrics[0].state, State::Red);
    assert_eq!(m.overall, State::Red);
}

#[test]
fn file_red_with_all_green_metrics_is_red() {
    let m = parse_with_overall("red", "green", "{}");
    assert_eq!(m.overall, State::Red);
}

#[test]
fn file_green_with_an_amber_metric_is_amber() {
    let m = parse_with_overall("green", "amber", "{}");
    assert_eq!(m.overall, State::Amber);
}

#[test]
fn a_threshold_that_turns_a_metric_red_turns_overall_red() {
    // With a looser limit the value 0.2 is red; with a stricter one it is green. Overall follows the metric.
    let red =
        parse_with_overall("green", "green", r#"{"pass_at_1": {"good": 0.9, "bad": 0.5, "higher_is_better": true}}"#);
    assert_eq!(red.overall, State::Red);
    let green =
        parse_with_overall("green", "green", r#"{"pass_at_1": {"good": 0.1, "bad": 0.05, "higher_is_better": true}}"#);
    assert_eq!(green.metrics[0].state, State::Green);
    assert_eq!(green.overall, State::Green);
}

#[test]
fn no_thresholds_keeps_the_file_overall_when_no_metric_is_worse() {
    let m = data::parse(GOOD).unwrap();
    assert_eq!(m.overall, State::Red);
    let green = parse_with_overall("green", "green", "{}");
    assert_eq!(green.overall, State::Green);
}

#[test]
fn worst_health_takes_the_flow_file_when_it_is_at_least_as_bad() {
    let m = parse_with_overall("green", "red", "{}");
    let file = ("amber".to_string(), "flow cause".to_string());
    assert_eq!(data::worst_health(Some(&file), &m), ("red".to_string(), "pass at 1 0.2".to_string()));
    let red_file = ("red".to_string(), "flow cause".to_string());
    assert_eq!(data::worst_health(Some(&red_file), &m), ("red".to_string(), "flow cause".to_string()));
}
