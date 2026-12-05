//! Enter on a Fails row opens that card on Cards, also when a text filter hides it. Invented fixtures only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NOW: i64 = 1_794_823_200; // fixed clock for age checks
const HIDDEN: &str = "t_0a1b2c03"; // escalated, on the Fails page, hidden by the text filter below

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn app() -> App {
    App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter-loop".into(),
        NOW,
    )
}

#[test]
fn enter_on_a_fails_row_selects_that_card_when_the_text_filter_hides_it() {
    let mut app = app();
    app.handle_key(key('5')); // Fails
    app.text = "LOOP-41".into(); // matches the other card only, so HIDDEN is not on Cards
    assert!(!app.visible_cards().iter().any(|c| c.id == HIDDEN));

    // Move the Fails selection to HIDDEN's row.
    let row = app
        .selectable()
        .iter()
        .position(|t| matches!(t, loopview::app::Target::Card(id) if id == HIDDEN))
        .expect("HIDDEN is on the Fails page");
    for _ in 0..row {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(app.page, Page::Cards);
    assert!(app.text.is_empty(), "the text filter was cleared to show the card");
    let shown = app.visible_cards();
    assert_eq!(shown[app.selected()].id, HIDDEN);
}
