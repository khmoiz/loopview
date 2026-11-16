//! Terminal rendering through ratatui's TestBackend and key handling. Invented fixtures only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NO_AREAS: &str = include_str!("fixtures/metrics_no_areas.json");
const NOW: i64 = 1_794_823_200; // fixed clock for age checks

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn app_from(text: &str) -> App {
    App::new(
        data::parse(text).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter-loop".into(),
        NOW,
    )
}

fn screen(app: &App, theme: &Theme, w: u16, h: u16) -> (String, Vec<Color>) {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, theme)).unwrap();
    let buf = term.backend().buffer().clone();
    let text = buf.content().iter().map(|c| c.symbol()).collect::<String>();
    let fgs = buf.content().iter().map(|c| c.fg).collect();
    (text, fgs)
}

#[test]
fn health_page_shows_the_overall_state() {
    let app = app_from(GOOD);
    let (text, _) = screen(&app, &Theme::new(true, true), 100, 30);
    assert!(text.contains("Overall"), "{text}");
    assert!(text.contains("✕ red"), "{text}");
    assert!(text.contains("done_without_ack"));
}

#[test]
fn no_color_keeps_symbols_and_words_and_drops_colour() {
    let app = app_from(GOOD);
    let (text, fgs) = screen(&app, &Theme::new(false, false), 100, 30);
    assert!(text.contains("✕ red") && text.contains("● green"), "{text}");
    assert!(fgs.iter().all(|c| *c == Color::Reset));
}

#[test]
fn colour_is_applied_to_the_state_word_in_truecolor() {
    let app = app_from(GOOD);
    let (_, fgs) = screen(&app, &Theme::new(true, true), 100, 30);
    assert!(fgs.contains(&Color::Rgb(0xE0, 0x70, 0x70)));
}

#[test]
fn cards_sort_and_filter_keys_change_the_list() {
    let mut app = app_from(GOOD);
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.page, Page::Cards);
    let worst_first: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(worst_first[0], "t_0a1b2c03");
    app.handle_key(key('s'));
    let by_id: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(by_id[0], "t_0a1b2c01");
    app.handle_key(key('f'));
    let red: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(red, vec!["t_0a1b2c03".to_string()]);
}

#[test]
fn missing_areas_show_the_fix_line() {
    let mut app = app_from(NO_AREAS);
    app.handle_key(key('7'));
    let (text, _) = screen(&app, &Theme::new(true, false), 100, 30);
    assert!(
        text.contains("No data. Run python3 -m loop import."),
        "{text}"
    );
}

#[test]
fn every_page_renders_at_80_columns() {
    let mut app = app_from(GOOD);
    for p in Page::ALL {
        app.page = p;
        let (text, _) = screen(&app, &Theme::new(true, false), 80, 24);
        assert!(text.contains(p.title()), "{p:?}: {text}");
    }
}

fn with(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut v: serde_json::Value = serde_json::from_str(GOOD).unwrap();
    edit(&mut v);
    v.to_string()
}

#[test]
fn failures_page_shows_schema_faults_as_invalid_of_entries_with_rate() {
    let text = with(|v| {
        v["system"]["schema_faults"] = serde_json::json!({"entries": 10, "invalid": 3, "rate": 0.3})
    });
    let mut app = app_from(&text);
    app.handle_key(key('4'));
    let (screen_text, _) = screen(&app, &Theme::new(false, false), 120, 40);
    assert!(screen_text.contains("3 of 10 (0.3)"), "{screen_text}");
}

#[test]
fn header_shows_the_scope_live_or_all_time() {
    let live = app_from(&with(|v| v["scope"] = serde_json::json!("live")));
    let (text, _) = screen(&live, &Theme::new(false, false), 120, 10);
    assert!(text.contains("jobhunter-loop · live · metrics"), "{text}");
    let all = app_from(&with(|v| v["scope"] = serde_json::json!("all")));
    let (text, _) = screen(&all, &Theme::new(false, false), 120, 10);
    assert!(text.contains("jobhunter-loop · all time · metrics"), "{text}");
}

#[test]
fn enter_on_a_card_row_opens_cards_and_back_returns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('4')); // Failures lists the escalated card first
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.page, Page::Cards);
    app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(app.page, Page::Failures);
}

#[test]
fn q_and_esc_quit_and_question_mark_shows_keys() {
    let mut app = app_from(GOOD);
    app.handle_key(key('?'));
    assert!(app.show_help);
    app.handle_key(key('?'));
    assert!(!app.show_help);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.quit);
}

fn rows(app: &App, theme: &Theme, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, theme)).unwrap();
    let buf = term.backend().buffer().clone();
    buf.content()
        .chunks(w as usize)
        .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn card_detail_wraps_its_long_lines_at_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let text = rows(&app, &Theme::new(true, false), 80, 24);
    assert!(text.contains("dated."), "{text}");
}

#[test]
fn no_span_usage_is_named_on_tokens_and_absent_from_roles() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5'));
    let tokens = rows(&app, &Theme::new(true, false), 120, 40);
    assert!(tokens.contains("other (no span)"), "{tokens}");
    assert!(!tokens.contains("not_in_span"), "{tokens}");
    assert!(tokens.contains("Mean tokens in per try"), "{tokens}");
    app.handle_key(key('3'));
    let roles = rows(&app, &Theme::new(true, false), 120, 40);
    assert!(!roles.contains("not_in_span"), "{roles}");
}

fn screen_text(app: &App, w: u16, h: u16) -> String {
    screen(app, &Theme::new(true, false), w, h).0
}

#[test]
fn cards_show_code_and_title_and_the_detail_pane_shows_all_three() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    for (w, h) in [(130, 40), (80, 24)] {
        let text = screen_text(&app, w, h);
        assert!(
            text.contains("LOOP-41") && text.contains("LOOP-43"),
            "{w}: {text}"
        );
    }
    let wide = screen_text(&app, 130, 40);
    assert!(wide.contains("invented sample three"), "{wide}");
    assert!(wide.contains("t_0a1b2c03"), "{wide}");
}

#[test]
fn tokens_show_card_codes_and_company_names_at_130_and_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5'));
    for (w, h) in [(130, 40), (80, 24)] {
        let text = screen_text(&app, w, h);
        assert!(text.contains("LOOP-42"), "{w}: {text}");
        assert!(text.contains("Example Labs"), "{w}: {text}");
    }
}

#[test]
fn selected_job_shows_its_id_in_the_detail_line() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5'));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)); // past the two cards, onto the first job
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("Job job-demo-001"), "{text}");
}

#[test]
fn per_try_chart_fills_more_than_half_the_width() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5'));
    let text = rows(&app, &Theme::new(true, false), 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains("Mean tokens in per try"))
        .expect("chart title");
    let cols: Vec<usize> = lines[start + 1..]
        .iter()
        .flat_map(|l| {
            l.chars()
                .enumerate()
                .filter(|(_, c)| "▁▂▃▄▅▆▇█".contains(*c))
                .map(|(x, _)| x)
        })
        .collect();
    let (lo, hi) = (cols.iter().min(), cols.iter().max());
    let span = match (lo, hi) {
        (Some(lo), Some(hi)) => hi - lo + 1,
        _ => 0,
    };
    assert!(span > 60, "chart spans {span} of 120 columns\n{text}");
}

#[test]
fn roles_page_names_the_orchestrator_with_role_and_model_at_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    let text = screen_text(&app, 80, 30);
    assert!(text.contains("default · orchestrator · claude-opus-5-5"), "{text}");
    assert!(text.contains("worker-beta · worker · claude-haiku-5-5"), "{text}");
}

#[test]
fn seen_model_that_differs_from_the_config_shows_both_and_auto_is_explained() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    let text = screen_text(&app, 120, 30);
    assert!(
        text.contains("worker-alpha · worker · claude-haiku-5-5 (cfg: auto (set per chat))"),
        "{text}"
    );
}

#[test]
fn cards_detail_names_the_worker_and_the_reviewers() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let text = screen_text(&app, 120, 40);
    assert!(text.contains("Worker  worker-beta · worker · claude-haiku-5-5"), "{text}");
    assert!(text.contains("Review  reviewer-one · reviewer · claude-sonnet-5-5"), "{text}");
}

#[test]
fn findings_name_the_worker_of_each_card() {
    let mut app = app_from(GOOD);
    app.handle_key(key('4'));
    let text = screen_text(&app, 120, 40);
    assert!(text.contains("escalated 1 time(s)"), "{text}");
    assert!(text.contains("worker-beta · worker · claude-haiku-5-5"), "{text}");
}

#[test]
fn a_long_model_is_cut_and_the_profile_name_is_kept() {
    let metrics = data::parse(GOOD).unwrap();
    assert_eq!(
        ui::profile_label(&metrics, "worker-alpha", 30),
        "worker-alpha · worker · claud…"
    );
}

#[test]
fn a_file_without_profiles_shows_no_data_not_a_crash() {
    let metrics = data::parse(&with(|v| {
        v.as_object_mut().unwrap().remove("profiles");
    }))
    .unwrap();
    assert_eq!(ui::profile_label(&metrics, "worker-alpha", 80), "worker-alpha · no data · no data");
}
