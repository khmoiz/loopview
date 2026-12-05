//! #295: the Sessions page reads its sources again on `r` and when a source changes, and keeps the selected session.
//! Every transcript here is invented and written to its own temp folder.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use loopview::app::{App, Page};
use loopview::data;
use loopview::session_source::{self, Paths, Source};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// One session `sid` with one tool call, its newest record at `ts` (seconds of 2026-12-04).
fn record(sid: &str, ts: u32, tid: &str) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{sid}","requestId":"req-{tid}","timestamp":"2026-12-04T10:{:02}:{:02}Z","message":{{"model":"demo-model","content":[{{"type":"tool_use","id":"{tid}","name":"Bash"}}],"usage":{{"input_tokens":5,"output_tokens":3}}}}}}"#,
        ts / 60,
        ts % 60
    )
}

fn write_session(dir: &Path, project: &str, sid: &str, lines: &[String]) -> PathBuf {
    let proj = dir.join(project);
    fs::create_dir_all(&proj).unwrap();
    let file = proj.join(format!("{sid}.jsonl"));
    fs::write(&file, lines.join("\n") + "\n").unwrap();
    file
}

fn append(path: &Path, line: &str) {
    OpenOptions::new().append(true).open(path).unwrap().write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loopview-295-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// An App whose only session source is the Claude Code folder `dir`, as main sets it up.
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

fn down(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
}

#[test]
fn reload_shows_a_transcript_written_after_start() {
    let dir = temp_dir("new");
    write_session(&dir, "proj", "sess-a", &[record("sess-a", 1, "a1")]);
    let mut app = app_over(&dir);
    assert_eq!(ids(&app), ["sess-a"], "start read");
    write_session(&dir, "proj", "sess-b", &[record("sess-b", 2, "b1")]);
    app.reload();
    assert!(ids(&app).contains(&"sess-b".to_string()), "a new transcript shows after r: {:?}", ids(&app));
    assert!(app.sessions_read.is_some(), "the read time is set");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_changed_transcript_shows_on_the_change_path_without_r() {
    let dir = temp_dir("changed");
    let file = write_session(&dir, "proj", "sess-a", &[record("sess-a", 1, "a1")]);
    let mut app = app_over(&dir);
    let before = app.visible_sessions()[0].tool_calls;
    assert!(!app.refresh_changed(), "nothing changed, nothing read");
    append(&file, &record("sess-a", 3, "a2"));
    assert!(app.refresh_changed(), "the change path reads the source");
    let after = app.visible_sessions()[0].tool_calls;
    assert_eq!(after, before + 1, "the appended tool call shows");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn selection_stays_on_the_same_session_across_a_reload() {
    let dir = temp_dir("sel");
    write_session(&dir, "proj", "sess-a", &[record("sess-a", 1, "a1")]);
    write_session(&dir, "proj", "sess-b", &[record("sess-b", 2, "b1")]);
    let mut app = app_over(&dir);
    // Newest first: sess-b, then sess-a. Select sess-a.
    assert_eq!(ids(&app), ["sess-b", "sess-a"]);
    down(&mut app);
    assert_eq!(app.visible_sessions()[app.selected()].id, "sess-a");
    // A newer session sorts to the top, so the old row moves down the list.
    write_session(&dir, "proj", "sess-c", &[record("sess-c", 9, "c1")]);
    app.reload();
    assert_eq!(ids(&app)[0], "sess-c");
    assert_eq!(app.visible_sessions()[app.selected()].id, "sess-a", "selection followed the id");
    let _ = fs::remove_dir_all(&dir);
}
