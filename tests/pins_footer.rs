//! The footer after `p`: each press shows its own result, a bad pins file is never overwritten, and the warning
//! keeps its message at 80 columns. Demo board (invented data). Pins go to a temp folder.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn sessions_app(pins_file: PathBuf) -> App {
    let mut metrics = data::parse(include_str!("../demo/metrics.json")).expect("demo metrics");
    metrics.sessions =
        loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW);
    let mut app = App::new(metrics, PathBuf::from("demo.json"), "demo".to_string(), 0);
    app.page = Page::Sessions;
    app.pins_path = Some(pins_file);
    app
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-pins-footer-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn selected_id(app: &App) -> String {
    app.visible_sessions()[app.selected()].id.clone()
}

#[test]
fn pin_then_unpin_shows_each_result_in_the_footer() {
    let dir = scratch("pair");
    let mut app = sessions_app(dir.join("pins.toml"));
    let id = selected_id(&app);
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.status.as_deref(), Some(format!("pinned {id}").as_str()));
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.status.as_deref(), Some(format!("unpinned {id}").as_str()));
}

#[test]
fn a_save_error_then_a_good_save_shows_the_good_result() {
    let dir = scratch("error-then-good");
    // A parent that is a file: the save cannot create the folder, so it fails.
    let blocker = dir.join("not-a-folder");
    std::fs::write(&blocker, "x").expect("blocker");
    let mut app = sessions_app(blocker.join("pins.toml"));
    let id = selected_id(&app);
    press(&mut app, KeyCode::Char('p'));
    let err = app.status.clone().unwrap_or_default();
    assert!(err.starts_with("pins: cannot save"), "{err}");
    app.pins_path = Some(dir.join("pins.toml"));
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.status.as_deref(), Some(format!("unpinned {id}").as_str()), "old error stayed");
}

#[test]
fn an_unreadable_pins_file_is_not_overwritten_by_p() {
    let dir = scratch("unreadable");
    let file = dir.join("pins.toml");
    let bad = "pins = [ \"broken\"";
    std::fs::write(&file, bad).expect("write");
    let mut app = sessions_app(file.clone());
    app.pins_unreadable = true;
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.status.as_deref(), Some("pins file unreadable; fix or delete it"));
    assert_eq!(std::fs::read_to_string(&file).expect("read"), bad, "bad pins file was overwritten");
    assert!(app.pins.is_empty());
}

#[test]
fn the_warning_keeps_its_message_at_80_columns() {
    let dir = scratch("warning-80");
    let mut app = sessions_app(dir.join("pins.toml"));
    app.status = Some(format!("pins file unreadable; fix or delete it: {}", dir.join("pins.toml").display()));
    let mut term = Terminal::new(TestBackend::new(80, 24)).expect("terminal");
    term.draw(|f| ui::draw(f, &app, &Theme::new(false, false))).expect("draw");
    let buf = term.backend().buffer().clone();
    let foot: String = (0..80).map(|x| buf[(x, 23)].symbol().to_string()).collect();
    assert!(foot.contains("pins file unreadable; fix or delete it"), "message cut at 80 columns: {foot:?}");
}
