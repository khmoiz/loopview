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
