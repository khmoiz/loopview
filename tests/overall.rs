//! Overall health is the worst of the file's `health.overall` and every metric state. Invented fixtures only.
use loopview::data::{self, State};

const GOOD: &str = include_str!("fixtures/metrics_good.json");

fn parse_with_overall(overall: &str, metric_state: &str, thresholds: &str) -> data::Metrics {
    let text = format!(
        r#"{{"generated": "2020-01-01T00:00:00Z", "health": {{"overall": "{overall}", "metrics": {{"escalation_rate": {{"value": 0.2, "state": "{metric_state}"}}}}}}, "thresholds": {thresholds}, "cards": []}}"#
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
    let red = parse_with_overall(
        "green",
        "green",
        r#"{"escalation_rate": {"good": 0.9, "bad": 0.5, "higher_is_better": true}}"#,
    );
    assert_eq!(red.overall, State::Red);
    let green = parse_with_overall(
        "green",
        "green",
        r#"{"escalation_rate": {"good": 0.1, "bad": 0.05, "higher_is_better": true}}"#,
    );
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
    assert_eq!(data::worst_health(Some(&file), &m), ("red".to_string(), "escalation rate 0.2".to_string()));
    let red_file = ("red".to_string(), "flow cause".to_string());
    assert_eq!(data::worst_health(Some(&red_file), &m), ("red".to_string(), "flow cause".to_string()));
}

/// A scratch folder for these CLI tests. It is under cargo's test temp dir, never in the repo.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn bad_overall_word_with_a_red_metric_is_reported_by_check() {
    // The merged overall is red here, so only the raw file value can show the bad word "purple".
    let dir = scratch("overall_bad_word");
    let metrics = dir.join("metrics.json");
    let text = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "purple", "metrics": {"escalation_rate": {"value": 0.2, "state": "red"}}}, "thresholds": {}, "cards": []}"#;
    std::fs::write(&metrics, text).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--check", "--file"])
        .arg(&metrics)
        .args([
            "--flow",
            "tests/fixtures/check_planted/flow.json",
            "--queue",
            "tests/fixtures/check_planted/queue.json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.lines().any(|l| l.starts_with("warn ") && l.contains("(overall-state):")),
        "no overall-state warning in:\n{stdout}"
    );
}

#[test]
fn unknown_overall_word_with_all_green_metrics_is_green_and_checked() {
    let m = parse_with_overall("purple", "green", "{}");
    assert_eq!(m.overall, State::Green);
    let file = ("purple".to_string(), String::new());
    assert_eq!(data::worst_health(Some(&file), &m).0, "green");
    let dir = scratch("overall_unknown_green");
    let metrics = dir.join("metrics.json");
    let text = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "purple", "metrics": {"escalation_rate": {"value": 0.2, "state": "green"}}}, "thresholds": {}, "cards": []}"#;
    std::fs::write(&metrics, text).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--check", "--file"])
        .arg(&metrics)
        .args([
            "--flow",
            "tests/fixtures/check_planted/flow.json",
            "--queue",
            "tests/fixtures/check_planted/queue.json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.lines().any(|l| l.starts_with("warn ") && l.contains("(overall-state):")),
        "no overall-state warning in:\n{stdout}"
    );
}

#[test]
fn json_health_is_red_when_the_flow_file_has_no_health_and_a_metric_is_red() {
    let dir = scratch("json_no_health");
    let mut flow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("tests/fixtures/flow_fixture.json").unwrap()).unwrap();
    flow["side"].as_object_mut().unwrap().remove("health");
    let flow_path = dir.join("flow.json");
    std::fs::write(&flow_path, flow.to_string()).unwrap();
    let metrics = dir.join("metrics.json");
    let text = r#"{"generated": "2020-01-01T00:00:00Z", "health": {"overall": "green", "metrics": {"escalation_rate": {"value": 0.2, "state": "red"}}}, "thresholds": {}, "cards": []}"#;
    std::fs::write(&metrics, text).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_loopview"))
        .args(["--json", "--file"])
        .arg(&metrics)
        .arg("--flow")
        .arg(&flow_path)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["alarms"]["health"]["colour"], "red");
}
