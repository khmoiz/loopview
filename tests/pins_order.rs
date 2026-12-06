//! Pinned sessions sort first in the Sessions list, and the rest keep their order. Demo data only (invented).
use loopview::app::{App, Page};
use loopview::data;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn sessions_app() -> App {
    let mut metrics = data::parse(include_str!("../demo/metrics.json")).expect("demo metrics");
    metrics.sessions =
        loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW);
    let mut app = App::new(metrics, std::path::PathBuf::from("demo.json"), "demo".to_string(), 0);
    app.page = Page::Sessions;
    app
}

fn ids(app: &App) -> Vec<String> {
    app.visible_sessions().iter().map(|s| s.id.clone()).collect()
}

#[test]
fn pin_moves_the_selected_session_to_the_top_and_keeps_the_rest_in_order() {
    let mut app = sessions_app();
    let before = ids(&app);
    assert!(before.len() >= 3, "demo needs three sessions");
    let target = before[2].clone();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('p'));
    let after = ids(&app);
    assert_eq!(after[0], target, "pinned session is not first: {after:?}");
    let rest_before: Vec<&String> = before.iter().filter(|i| **i != target).collect();
    let rest_after: Vec<&String> = after.iter().skip(1).collect();
    assert_eq!(rest_after, rest_before, "unpinned order changed");
}

#[test]
fn second_p_unpins_and_restores_the_order() {
    let mut app = sessions_app();
    let before = ids(&app);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('p'));
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(ids(&app), before);
}

#[test]
fn p_outside_the_sessions_list_is_an_unknown_key() {
    let mut app = sessions_app();
    app.page = Page::Cards;
    let before = ids(&app);
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(ids(&app), before);
}
