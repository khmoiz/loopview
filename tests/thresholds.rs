//! Health thresholds from the optional `thresholds` section of metrics.json. Invented fixtures only.
use std::path::{Path, PathBuf};

use loopview::app::{App, Page};
use loopview::check::{self, Level, Paths};
use loopview::data::{self, State};
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NOW: i64 = 1_794_823_200;

/// The good metrics with one edit to the JSON.
fn with(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut v: serde_json::Value = serde_json::from_str(GOOD).unwrap();
    edit(&mut v);
    v.to_string()
}

fn metrics(text: &str) -> data::Metrics {
    data::parse(text).unwrap()
}

fn state_of(m: &data::Metrics, name: &str) -> State {
    m.metrics.iter().find(|x| x.name == name).unwrap().state
}

/// The Health page as a grid: one String per screen row, and the foreground colour of every cell.
fn health_grid(text: &str, w: u16, h: u16) -> (Vec<String>, Vec<Color>) {
    // The Health page reads the verdict file when it is not the demo: keep the real home's file out of these tests.
    std::env::set_var("FACTORY_VERDICTS", "tests/fixtures/no_such_verdicts.jsonl");
    let mut app = App::new(
        data::parse(text).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.page, Page::Health);
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, &app, &Theme::new(true, true))).unwrap();
    let buf = term.backend().buffer().clone();
    let rows = buf.content().chunks(w as usize).map(|r| r.iter().map(|c| c.symbol()).collect::<String>()).collect();
    (rows, buf.content().iter().map(|c| c.fg).collect())
}

fn row_of<'a>(rows: &'a [String], name: &str) -> (usize, &'a str) {
    let i =
        rows.iter().position(|r| r.contains(name)).unwrap_or_else(|| panic!("no row for {name}:\n{}", rows.join("\n")));
    (i, rows[i].as_str())
}

// ---- state and text, from the data layer ----

#[test]
fn no_thresholds_section_keeps_the_file_states_and_built_in_text() {
    let m = metrics(GOOD);
    assert_eq!(state_of(&m, "pass_at_1"), State::Red, "0.5 is under the built-in amber line 0.6");
    assert_eq!(m.threshold_text("pass_at_1"), "green 0.9 or more; amber 0.6 or more");
}

#[test]
fn built_in_pass_at_1_green_starts_at_the_owner_floor() {
    let below = metrics(&with(|v| v["health"]["metrics"]["pass_at_1"]["value"] = serde_json::json!(0.89)));
    let at = metrics(&with(|v| v["health"]["metrics"]["pass_at_1"]["value"] = serde_json::json!(0.9)));
    assert_eq!(state_of(&below, "pass_at_1"), State::Amber, "0.89 is under the 0.9 floor");
    assert_eq!(state_of(&at, "pass_at_1"), State::Green, "0.9 is at the floor");
}

#[test]
fn one_entry_changes_only_its_metric() {
    let m = metrics(&with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.4, "bad": 0.2, "higher_is_better": true}});
    }));
    assert_eq!(state_of(&m, "pass_at_1"), State::Green, "0.5 is at or past the new good 0.4");
    assert_eq!(state_of(&m, "escalation_rate"), State::Amber, "no entry: the file state stays");
    assert_eq!(state_of(&m, "unhooked_actions"), State::Green);
    assert_eq!(m.threshold_text("pass_at_1"), "green 0.4 or more; red 0.2 or less");
    assert_eq!(m.threshold_text("escalation_rate"), "green 0.1 or less; amber 0.25 or less");
}

#[test]
fn higher_is_better_false_reads_a_low_value_as_good() {
    // escalation_rate is 0.25 in the file (amber). With good 0.3 and bad 0.5, lower is better, so it is green.
    let m = metrics(&with(|v| {
        v["thresholds"] = serde_json::json!({"escalation_rate": {"good": 0.3, "bad": 0.5, "higher_is_better": false}});
    }));
    assert_eq!(state_of(&m, "escalation_rate"), State::Green);
    assert_eq!(m.threshold_text("escalation_rate"), "green 0.3 or less; red 0.5 or more");
    // Between the two limits is amber; past bad is red.
    let m = metrics(&with(|v| {
        v["health"]["metrics"]["escalation_rate"]["value"] = serde_json::json!(0.4);
        v["thresholds"] = serde_json::json!({"escalation_rate": {"good": 0.3, "bad": 0.5, "higher_is_better": false}});
    }));
    assert_eq!(state_of(&m, "escalation_rate"), State::Amber);
    let m = metrics(&with(|v| {
        v["health"]["metrics"]["escalation_rate"]["value"] = serde_json::json!(0.6);
        v["thresholds"] = serde_json::json!({"escalation_rate": {"good": 0.3, "bad": 0.5, "higher_is_better": false}});
    }));
    assert_eq!(state_of(&m, "escalation_rate"), State::Red);
}

#[test]
fn nan_or_string_limits_are_ignored_and_keep_the_file_states() {
    let m = metrics(&with(|v| {
        v["thresholds"] = serde_json::json!({
            "pass_at_1": {"good": "NaN", "bad": 0.2, "higher_is_better": true},
            "escalation_rate": {"good": 0.1, "bad": "high", "higher_is_better": false},
        });
    }));
    assert_eq!(state_of(&m, "pass_at_1"), State::Red);
    assert_eq!(state_of(&m, "escalation_rate"), State::Amber);
    assert_eq!(m.threshold_text("pass_at_1"), "green 0.9 or more; amber 0.6 or more");
}

#[test]
fn good_equal_to_bad_is_ignored() {
    let m = metrics(&with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.5, "bad": 0.5, "higher_is_better": true}});
    }));
    assert_eq!(state_of(&m, "pass_at_1"), State::Red);
}

#[test]
fn a_value_missing_for_the_metric_keeps_its_file_state() {
    let m = metrics(&with(|v| {
        v["thresholds"] =
            serde_json::json!({"schema_fault_rate": {"good": 0.5, "bad": 0.1, "higher_is_better": false}});
    }));
    assert_eq!(state_of(&m, "schema_fault_rate"), State::Unknown);
}

// ---- --check ----

fn shape_findings(text: &str, name: &str) -> Vec<check::Finding> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("metrics.json");
    std::fs::write(&file, text).unwrap();
    let paths = Paths::resolve(Some(file), Some(dir.join("flow.json")), Some(dir.join("queue.json")), "jobhunter");
    check::check(&paths, NOW).into_iter().filter(|f| f.check == "threshold-shape").collect()
}

#[test]
fn check_warns_on_non_number_limits_good_equal_bad_and_unknown_metric() {
    let text = with(|v| {
        v["thresholds"] = serde_json::json!({
            "pass_at_1": {"good": "NaN", "bad": 0.2, "higher_is_better": true},
            "escalation_rate": {"good": 0.1, "bad": 0.1, "higher_is_better": false},
            "no_such_metric": {"good": 1, "bad": 2, "higher_is_better": true},
        });
    });
    let found = shape_findings(&text, "thresholds_shape_warn");
    let has = |at: &str, msg: &str| found.iter().any(|f| f.at == at && f.msg.contains(msg) && f.level == Level::Warn);
    assert!(
        has("pass_at_1", "good is not a number"),
        "{:?}",
        found.iter().map(|f| (&f.at, &f.msg)).collect::<Vec<_>>()
    );
    assert!(
        has("escalation_rate", "good equals bad"),
        "{:?}",
        found.iter().map(|f| (&f.at, &f.msg)).collect::<Vec<_>>()
    );
    assert!(
        has("no_such_metric", "no metric of this name"),
        "{:?}",
        found.iter().map(|f| (&f.at, &f.msg)).collect::<Vec<_>>()
    );
}

#[test]
fn check_is_quiet_for_a_good_entry() {
    let text = with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.9, "bad": 0.5, "higher_is_better": true}});
    });
    assert!(shape_findings(&text, "thresholds_shape_quiet").is_empty());
}

// ---- rendering, 80x24 and 130x40 ----

#[test]
fn health_at_80x24_shows_the_custom_threshold_text_and_state() {
    let text = with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.4, "bad": 0.2, "higher_is_better": true}});
    });
    let (rows, _) = health_grid(&text, 80, 24);
    let (_, row) = row_of(&rows, "pass_at_1");
    assert!(row.contains("green 0.4 or more"), "{row}");
    assert!(row.trim_end().ends_with("green"), "State column should read green: {row}");
}

#[test]
fn health_at_130x40_colours_the_bar_by_the_custom_state() {
    let text = with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.4, "bad": 0.2, "higher_is_better": true}});
    });
    let (rows, fgs) = health_grid(&text, 130, 40);
    let (i, row) = row_of(&rows, "pass_at_1");
    assert!(row.contains("green 0.4 or more"), "{row}");
    let w = 130usize;
    let cells = &fgs[i * w..(i + 1) * w];
    // One screen cell per char here: the box and block glyphs are all one column wide.
    let chars: Vec<char> = row.chars().collect();
    let bar: Vec<Color> = chars.iter().zip(cells).filter(|(c, _)| "▏▎▍▌▋▊▉█".contains(**c)).map(|(_, f)| *f).collect();
    let word = row[..row.rfind("green").unwrap()].chars().count();
    assert!(!bar.is_empty(), "no bar in: {row}");
    assert!(bar.iter().all(|c| *c == cells[word]), "bar colour differs from the green state colour: {row}");
    assert_eq!(cells[word], Theme::new(true, true).state(State::Green).fg.unwrap_or(Color::Reset));
}

#[test]
fn health_at_80x24_without_thresholds_keeps_the_built_in_text() {
    let (rows, _) = health_grid(GOOD, 80, 24);
    let (_, row) = row_of(&rows, "pass_at_1");
    assert!(row.contains("green 0.9 or more"), "{row}");
}

#[test]
fn health_at_130x40_without_thresholds_keeps_the_built_in_text() {
    let (rows, _) = health_grid(GOOD, 130, 40);
    let (_, row) = row_of(&rows, "pass_at_1");
    assert!(row.contains("green 0.9 or more"), "{row}");
}

#[test]
fn a_bad_entry_does_not_change_the_health_grid() {
    let bad = with(|v| {
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": "NaN", "bad": 0.2, "higher_is_better": true}});
    });
    assert_eq!(health_grid(&bad, 130, 40).0, health_grid(GOOD, 130, 40).0);
    assert_eq!(health_grid(&bad, 80, 24).0, health_grid(GOOD, 80, 24).0);
}

// ---- one limit per metric: the bar tick, its label and the pass@1 trend colour ----

/// The colour of the newest (rightmost) bar of the panel whose title row holds `title`: its state colour.
fn first_bar_colour(rows: &[String], colors: &[Color], w: usize, title: &str) -> Color {
    let y = rows.iter().position(|r| r.contains(title)).unwrap_or_else(|| panic!("no {title}:\n{}", rows.join("\n")));
    // The panel is the left 44 columns. Its lowest bar row holds the newest bar as its rightmost full block.
    let axis = rows.iter().position(|r| r.contains("oldest -> now")).expect("no axis row");
    let (by, bx) = (y + 1..axis)
        .rev()
        .find_map(|yy| {
            let cells: Vec<char> = rows[yy].chars().take(44).collect();
            cells.iter().rposition(|c| *c == '█').map(|x| (yy, x))
        })
        .unwrap_or_else(|| panic!("no bar under {title}"));
    colors[by * w + bx]
}

#[test]
fn a_custom_pass_at_1_good_moves_the_tick_the_label_and_the_trend_colour() {
    // Twenty cards alternating first_pass yes and no: the latest pass@1 is 0.5.
    let cards = data::parse(GOOD).unwrap().cards;
    let (yes, no) = (cards[0].id.clone(), cards[1].id.clone());
    let ids: Vec<String> = (0..20).map(|i| if i % 2 == 0 { yes.clone() } else { no.clone() }).collect();
    let window = |v: &mut serde_json::Value| v["system"]["window"]["cards"]["ids"] = serde_json::json!(ids.clone());
    let (base, base_colors) = health_grid(&with(window), 130, 40);
    // Custom good 0.4 for pass@1: the same value turns from red (built-in 0.9 floor, amber 0.6) to green.
    let text = with(|v| {
        window(v);
        v["thresholds"] = serde_json::json!({"pass_at_1": {"good": 0.4, "bad": 0.2, "higher_is_better": true}});
    });
    let (rows, colors) = health_grid(&text, 130, 40);
    assert!(base.iter().any(|r| r.contains("╌ limit 0.9")), "{}", base.join("\n"));
    assert!(rows.iter().any(|r| r.contains("╌ limit 0.4")), "{}", rows.join("\n"));
    assert!(!rows.iter().any(|r| r.contains("╌ limit 0.9")), "{}", rows.join("\n"));
    let ticks = |rs: &[String]| -> Vec<(usize, usize)> {
        rs.iter()
            .enumerate()
            .flat_map(|(y, r)| r.chars().enumerate().filter(|(_, c)| *c == '┃').map(move |(x, _)| (y, x)))
            .collect()
    };
    assert_ne!(ticks(&base), ticks(&rows), "the tick did not move:\n{}", rows.join("\n"));
    let w = 130;
    assert_eq!(
        first_bar_colour(&base, &base_colors, w, "pass@1 by card"),
        Theme::new(true, true).state(State::Red).fg.unwrap()
    );
    assert_eq!(
        first_bar_colour(&rows, &colors, w, "pass@1 by card"),
        Theme::new(true, true).state(State::Green).fg.unwrap()
    );
}

// ---- every threshold-shape message says how to fix it ----

#[test]
fn every_threshold_shape_message_ends_with_a_fix_clause() {
    let text = with(|v| {
        v["thresholds"] = serde_json::json!({
            "pass_at_1": {"bad": 0.2, "higher_is_better": true},
            "escalation_rate": {"good": "x", "bad": 0.2, "higher_is_better": false},
            "schema_fault_rate": 5,
            "no_such_metric": {"good": 1, "bad": 2, "higher_is_better": true},
            "review_cards": {"good": 0.5, "bad": 0.5, "higher_is_better": "yes"},
        });
    });
    let found = shape_findings(&text, "thresholds_shape_fix");
    assert!(found.len() >= 6, "{:?}", found.iter().map(|f| &f.msg).collect::<Vec<_>>());
    for f in &found {
        assert!(f.msg.contains(". Fix: "), "no Fix clause: {}", f.msg);
    }
    let not_object = shape_findings(&with(|v| v["thresholds"] = serde_json::json!(5)), "thresholds_shape_fix_obj");
    assert!(
        not_object.iter().all(|f| f.msg.contains(". Fix: ")),
        "{:?}",
        not_object.iter().map(|f| &f.msg).collect::<Vec<_>>()
    );
    assert_eq!(not_object.len(), 1);
}
