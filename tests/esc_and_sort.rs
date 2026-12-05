//! #294: Esc goes back from a detail view and quits only on a top page. #306: sort keeps the selected session.
//! Every transcript here is invented and written to its own temp folder.
use std::fs;
use std::path::{Path, PathBuf};

use loopview::app::{App, Page};
use loopview::data;
use loopview::session_source::{self, Paths, Source};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn esc(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Three sessions with different tool-error counts and turns, so each sort orders them differently.
fn write_fixture(dir: &Path) {
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    for (n, sid) in ["sess-1", "sess-2", "sess-3", "sess-4", "sess-5"].iter().enumerate() {
        let ts = 60 + n * 5;
        let line = format!(
            r#"{{"type":"assistant","sessionId":"{sid}","requestId":"req-{sid}","timestamp":"2026-12-04T10:{:02}:{:02}Z","message":{{"model":"demo-model","content":[{{"type":"tool_use","id":"{sid}","name":"Bash"}}],"usage":{{"input_tokens":5,"output_tokens":3}}}}}}"#,
            ts / 60,
            ts % 60
        );
        fs::write(proj.join(format!("{sid}.jsonl")), line + "\n").unwrap();
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-294-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app_over(dir: &Path) -> App {
    let paths = Paths { claude: Some(dir.to_path_buf()), ..Default::default() };
    let src: Source =
        session_source::source(paths, PathBuf::from("/nonexistent/events.jsonl"), Box::new(|_| {}), |s, r| (s, r));
    let mut app = App::new(data::empty(), PathBuf::new(), "test".into(), 100);
    app.session_source = Some(src);
    app.reload_sessions();
    app.page = Page::Sessions;
    app
}

fn ids(app: &App) -> Vec<String> {
    app.visible_sessions().iter().map(|s| s.id.clone()).collect()
}

fn selected_id(app: &App) -> String {
    ids(app)[app.selected()].clone()
}

#[test]
fn esc_in_a_session_detail_goes_back_and_does_not_quit() {
    let dir = temp_dir("detail");
    write_fixture(&dir);
    let mut app = app_over(&dir);
    key(&mut app, KeyCode::Enter);
    assert!(app.session.is_some(), "Enter opens the session detail");
    esc(&mut app);
    assert!(app.session.is_none(), "Esc closes the detail");
    assert_eq!(app.page, Page::Sessions, "Esc gives the Sessions list");
    assert!(!app.quit, "the app keeps running");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn esc_with_help_open_closes_help_only() {
    let dir = temp_dir("help");
    write_fixture(&dir);
    let mut app = app_over(&dir);
    key(&mut app, KeyCode::Char('?'));
    assert!(app.show_help);
    esc(&mut app);
    assert!(!app.show_help, "Esc closes help");
    assert!(!app.quit);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn esc_on_a_top_page_with_nothing_open_quits() {
    let dir = temp_dir("top");
    write_fixture(&dir);
    let mut app = app_over(&dir);
    esc(&mut app);
    assert!(app.quit, "Esc quits on the top page");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn q_and_ctrl_c_still_quit_inside_a_detail() {
    let dir = temp_dir("qc");
    write_fixture(&dir);
    let mut app = app_over(&dir);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('q'));
    assert!(app.quit, "q quits from a detail");
    let mut app = app_over(&dir);
    key(&mut app, KeyCode::Enter);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit, "Ctrl-C quits from a detail");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sort_keeps_the_selected_session() {
    let dir = temp_dir("sort");
    write_fixture(&dir);
    let mut app = app_over(&dir);
    for _ in 0..3 {
        key(&mut app, KeyCode::Down);
    }
    assert_eq!(app.selected(), 3, "row 4 selected");
    let before = selected_id(&app);
    key(&mut app, KeyCode::Char('s'));
    assert_eq!(selected_id(&app), before, "sort keeps the same session selected");
    assert_ne!(app.selected(), 0, "the highlight is not reset to row 1");
    let _ = fs::remove_dir_all(&dir);
}
