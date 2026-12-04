//! Optional `peak_prompt_tokens` (cards[]) and `context_window` (models.<model>): parse, fill math, --check warning.
use std::path::Path;

use loopview::check::{self, Level, Paths};
use loopview::data;

/// A metrics file with two cards on model-a (through worker's profile) and the given model and card fields.
fn doc(card_fields: [&str; 2], model_fields: &str) -> String {
    format!(
        r#"{{"generated":"2026-12-01T18:30:00Z","health":{{"overall":"green","metrics":{{}}}},
"profiles":{{"worker":{{"seen":"model-a"}}}},
"cards":[{{"card":"c1","code":"C-1","done":true,"executor":"worker",{}}},
{{"card":"c2","code":"C-2","done":true,"executor":"worker",{}}}],
"models":{{"model-a":{{"runs":2{}}}}}}}"#,
        card_fields[0], card_fields[1], model_fields
    )
}

fn close(a: Option<f64>, want: f64) -> bool {
    a.is_some_and(|x| (x - want).abs() < 1e-9)
}

#[test]
fn file_without_the_fields_parses_and_has_no_fill() {
    let m = data::parse(&doc(["\"total_tokens\":5", "\"total_tokens\":6"], "")).unwrap();
    assert!(m.cards.iter().all(|c| c.peak_prompt_tokens.is_none()));
    assert_eq!(m.models[0].context_window, None);
    assert_eq!(m.model_fill("model-a"), None);
    assert!(m.top_fill(5).is_empty());
}

#[test]
fn fill_is_the_largest_peak_over_the_window() {
    let m = data::parse(&doc(
        ["\"peak_prompt_tokens\":150000", "\"peak_prompt_tokens\":180000"],
        ",\"context_window\":200000",
    ))
    .unwrap();
    assert_eq!(m.model_peak("model-a"), Some(180_000));
    assert!(close(m.model_fill("model-a"), 0.9));
}

#[test]
fn fill_over_one_is_kept_as_is() {
    let m = data::parse(&doc(["\"peak_prompt_tokens\":130000", "\"total_tokens\":6"], ",\"context_window\":100000"))
        .unwrap();
    assert!(close(m.model_fill("model-a"), 1.3));
    assert!(close(Some(m.top_fill(1)[0].3), 1.3));
}

#[test]
fn missing_or_zero_window_gives_no_fill() {
    let peaks = ["\"peak_prompt_tokens\":150000", "\"peak_prompt_tokens\":180000"];
    for model_fields in ["", ",\"context_window\":0"] {
        let m = data::parse(&doc(peaks, model_fields)).unwrap();
        assert_eq!(m.model_peak("model-a"), Some(180_000), "peak still read");
        assert_eq!(m.model_fill("model-a"), None, "no window, no guessed fill: {model_fields}");
        assert!(m.top_fill(5).is_empty());
    }
}

#[test]
fn top_fill_sorts_highest_first_and_names_the_card() {
    let m = data::parse(&doc(
        ["\"peak_prompt_tokens\":50000", "\"peak_prompt_tokens\":150000"],
        ",\"context_window\":200000",
    ))
    .unwrap();
    let top = m.top_fill(5);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].0, "C-2");
    assert_eq!(top[0].1, "model-a");
    assert_eq!(top[0].2, 150_000);
    assert!(close(Some(top[1].3), 0.25));
}

fn metrics_findings(json: &str, name: &str) -> Vec<check::Finding> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("metrics.json");
    std::fs::write(&file, json).unwrap();
    let paths = Paths { metrics: file, flow: dir.join("none-flow.json"), queue: dir.join("none-queue.json") };
    check::check(&paths, 1_796_000_000)
}

#[test]
fn check_warns_when_a_peak_is_above_its_window() {
    let over = doc(["\"peak_prompt_tokens\":150000", "\"peak_prompt_tokens\":210000"], ",\"context_window\":200000");
    let found: Vec<_> = metrics_findings(&over, "ctx_over").into_iter().filter(|f| f.check == "context-fill").collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].level, Level::Warn);
    assert_eq!(found[0].at, "C-2");
    assert!(found[0].msg.contains("210000") && found[0].msg.contains("200000"), "{}", found[0].msg);
}

#[test]
fn check_is_quiet_at_or_below_the_window_and_without_fields() {
    let fits = doc(["\"peak_prompt_tokens\":200000", "\"peak_prompt_tokens\":10"], ",\"context_window\":200000");
    assert!(metrics_findings(&fits, "ctx_fits").iter().all(|f| f.check != "context-fill"));
    let bare = doc(["\"total_tokens\":1", "\"total_tokens\":2"], "");
    assert!(metrics_findings(&bare, "ctx_bare").iter().all(|f| f.check != "context-fill"));
}

#[test]
fn check_names_the_first_fill_field_of_the_wrong_type() {
    let bad_card = doc(["\"peak_prompt_tokens\":-5", "\"peak_prompt_tokens\":1.5"], ",\"context_window\":200000");
    let found: Vec<_> =
        metrics_findings(&bad_card, "fill_bad_card").into_iter().filter(|f| f.check == "fill-field").collect();
    assert_eq!(found.len(), 1, "one warning for the field kind: {found:?}");
    assert_eq!(found[0].level, Level::Warn);
    assert_eq!(found[0].at, "C-1");
    assert!(found[0].msg.contains("peak_prompt_tokens"), "{}", found[0].msg);

    let bad_model = doc(["\"peak_prompt_tokens\":10", "\"peak_prompt_tokens\":20"], ",\"context_window\":\"200000\"");
    let found: Vec<_> =
        metrics_findings(&bad_model, "fill_bad_model").into_iter().filter(|f| f.check == "fill-field").collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].at, "model-a");
    assert!(found[0].msg.contains("context_window"), "{}", found[0].msg);
}

#[test]
fn check_is_quiet_for_null_and_whole_fill_fields() {
    let ok = doc(["\"peak_prompt_tokens\":null", "\"peak_prompt_tokens\":20"], ",\"context_window\":200000");
    assert!(metrics_findings(&ok, "fill_ok").iter().all(|f| f.check != "fill-field"));
}
