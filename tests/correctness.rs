//! Correctness regressions use synthetic data and isolated paths only.
use std::path::Path;
use std::time::{Duration, SystemTime};

use loopview::app::{App, Page, Target};
use loopview::{claude, data, ratelimit, theme::Theme, ui};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use serde_json::json;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn assert_reload_preserves_snapshots(manual: bool) {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("correctness-reload-{manual}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("metrics.json");
    std::fs::write(&path, r#"{"health":{"overall":"green"},"scope":"live"}"#).unwrap();
    let mut metrics = data::load(&path).unwrap();
    metrics.sessions = claude::demo_sessions(include_str!("../demo/sessions.json"), claude::DEMO_NOW);
    // Include values joined from hooks and statusline, as well as transcript requests.
    metrics.sessions[0].marks = vec![(100, "PreCompact".into())];
    metrics.sessions[0].context_pct = Some(42.0);
    metrics.sessions[0].context_time = Some(100);
    let payload = json!({
        "primary": {"used_percent": 30, "window_minutes": 300, "resets_at": 1000},
        "secondary": {"used_percent": 12, "window_minutes": 10080, "resets_at": 2000},
        "rate_limit_reached_type": "primary", "plan_type": "test"
    });
    for (source, time) in [("claude", 100), ("codex", 101)] {
        metrics.rate_limits.insert(source.into(), ratelimit::from_payload(&payload, time).unwrap());
    }
    let (sessions, rates) = (metrics.sessions.clone(), metrics.rate_limits.clone());
    let mut app = App::new(metrics, path.clone(), "test".into(), 100);
    app.flow_path = dir.join("flow.json");
    app.queue_path = dir.join("queue.json");
    app.log_path = dir.join("errors.log");
    std::fs::write(&path, r#"{"health":{"overall":"green"},"scope":"all"}"#).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(60))
        .unwrap();
    if manual {
        app.handle_key(key(KeyCode::Char('r')));
    } else {
        assert!(app.refresh_changed());
        assert!(!app.refresh_changed(), "the changed file is read once");
    }
    assert_eq!(app.metrics.scope.as_deref(), Some("all"));
    assert_eq!(app.metrics.sessions, sessions, "manual={manual}");
    assert_eq!(app.metrics.rate_limits, rates, "manual={manual}");
}

#[test]
fn manual_reload_preserves_session_and_rate_snapshots() {
    assert_reload_preserves_snapshots(true);
}

#[test]
fn timed_reload_preserves_session_and_rate_snapshots() {
    assert_reload_preserves_snapshots(false);
}

#[test]
fn fails_enter_opens_the_displayed_flagged_row() {
    let metrics = data::parse(
        &json!({"health": {"overall": "green"}, "cards": [
            {"card": "unflagged", "done": true, "acked": false},
            {"card": "explicit", "done": false, "acked": true, "done_without_ack": true},
            {"card": "false-flag", "done": true, "acked": false, "done_without_ack": false},
            {"card": "escalated", "escalations": 1}
        ]})
        .to_string(),
    )
    .unwrap();
    let mut app = App::new(metrics, Default::default(), "test".into(), 100);
    app.handle_key(key(KeyCode::Char('5')));
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|f| ui::draw(f, &app, &Theme::new(false, false))).unwrap();
    let text: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
    assert!(text.contains("explicit") && text.contains("escalated"), "{text}");
    assert!(!text.contains("unflagged") && !text.contains("false-flag"), "{text}");
    assert_eq!(app.selectable(), vec![Target::Card("explicit".into()), Target::Card("escalated".into())]);
    for id in ["explicit", "escalated"] {
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.page, Page::Cards);
        assert_eq!(app.visible_cards()[app.selected()].id, id);
        app.handle_key(key(KeyCode::Backspace));
        assert_eq!(app.page, Page::Failures);
        app.handle_key(key(KeyCode::Down));
    }
}
