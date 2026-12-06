//! Footer hint for an unknown key: shows at 80x24 and 120x30, clears on the next key, and stays off for
//! modifiers, chords and an open help overlay. Invented fixtures only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NOW: i64 = 1_794_823_200;
const HINT: &str = "no action here";

fn app_on(page: Page) -> App {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.page = page;
    app
}

fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, modifiers));
}

/// The last terminal row, where the footer draws.
fn footer(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
    term.draw(|f| ui::draw(f, app, &Theme::new(false, false))).expect("draw");
    let buf = term.backend().buffer().clone();
    (0..w).map(|x| buf[(x, h - 1)].symbol().to_string()).collect::<String>().trim_end().to_string()
}

#[test]
fn unknown_key_hint_shows_in_footer_at_80x24() {
    for c in ['x', 'z', '/'] {
        let mut app = app_on(Page::Cards);
        press(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        let foot = footer(&app, 80, 24);
        assert!(foot.contains(&format!("{c}: {HINT}")), "{c}: hint missing at 80x24: {foot:?}");
        assert!(foot.contains("? keys") && foot.ends_with("q quit"), "core keys lost: {foot:?}");
        assert!(foot.chars().count() <= 80, "footer too wide: {foot:?}");
    }
}

#[test]
fn unknown_key_hint_shows_in_footer_at_120x30() {
    let mut app = app_on(Page::Flow);
    press(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    let foot = footer(&app, 120, 30);
    assert!(foot.contains(&format!("z: {HINT}; ? lists keys")), "hint missing at 120x30: {foot:?}");
    assert!(foot.ends_with("q quit"), "quit key lost: {foot:?}");
}

#[test]
fn known_key_shows_nothing() {
    let mut app = app_on(Page::Cards);
    assert!(!footer(&app, 80, 24).contains(HINT), "hint on a fresh app");
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(!footer(&app, 80, 24).contains(HINT), "known key j shows a hint");
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(footer(&app, 80, 24).contains(HINT), "x shows no hint");
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    assert!(!footer(&app, 80, 24).contains(HINT), "hint stays after the next key");
}

#[test]
fn modifiers_chords_and_help_overlay_show_nothing() {
    let mut app = app_on(Page::Cards);
    // A plain x shows the hint, so the checks below are not passing because nothing shows at all.
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(footer(&app, 80, 24).contains(HINT), "plain x shows no hint");
    press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert!(!footer(&app, 80, 24).contains(HINT), "Ctrl chord shows a hint");
    press(&mut app, KeyCode::Char('x'), KeyModifiers::ALT);
    assert!(!footer(&app, 80, 24).contains(HINT), "Alt chord shows a hint");

    press(&mut app, KeyCode::Char('?'), KeyModifiers::NONE);
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(!footer(&app, 80, 24).contains(HINT), "help overlay key shows a hint");
}
