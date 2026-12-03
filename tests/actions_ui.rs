//! Actions on the Flow and Cards pages: keys, confirm overlay, last-run row, warning line.
//! Harmless commands only (true, false). Invented fixtures only; nothing here runs an agent CLI.
use std::path::{Path, PathBuf};

use loopview::actions::{self, Load};
use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NOW: i64 = 1_794_823_200;

/// Every action ships in this config. `retry` asks for the typed card code and runs only on stuck cards.
const CONFIG: &str = r#"
[actions.nudge]
command = ["true"]
cost = "new session, no tools, about 10k tokens"

[actions.nudge_full]
command = ["false"]
cost = "resume, full context, about 40k tokens"

[actions.retry]
command = ["true"]
confirm = "type the card code"
states = ["stuck"]
"#;

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn loaded(text: &str) -> Load {
    Load::Loaded(actions::parse(text).expect("config parses"))
}

/// A Flow app with the invented flow fixture, the given actions config and a log in a scratch folder.
fn flow_app(load: Load, log: &str) -> App {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.flow_path = PathBuf::from("tests/fixtures/flow_fixture.json");
    app.reload_flow();
    app.actions = load;
    app.actions_log = scratch("actions-ui").join(log);
    app
}

/// Moves the Flow selection onto the card with this code. Panics when the card is not on the board.
fn select_code(app: &mut App, code: &str) {
    for i in 0..40 {
        app.flow_sel = i;
        if app.selected_flow_card().is_some_and(|c| c.code == code) {
            return;
        }
    }
    panic!("card {code} not found in the flow order");
}

fn screen(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, &Theme::new(false, false))).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect()
}

#[test]
fn without_config_no_action_key_is_shown_or_run() {
    let mut app = flow_app(Load::Off, "none.log");
    let flow = screen(&app, 120, 30);
    assert!(!flow.contains(" n nudge"), "{flow}");
    assert!(!flow.contains("R retry"), "{flow}");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(key('R'));
    assert!(app.pending.is_none());
    assert!(app.runs.is_empty());
    app.handle_key(key('3'));
    assert!(!screen(&app, 120, 30).contains("n nudge"));
}

#[test]
fn configured_actions_show_their_keys_in_the_hints() {
    let app = flow_app(loaded(CONFIG), "hints.log");
    let flow = screen(&app, 120, 30);
    assert!(flow.contains("n nudge"), "{flow}");
    assert!(flow.contains("N nudge full"), "{flow}");
    assert!(flow.contains("R retry"), "{flow}");
}

#[test]
fn only_the_configured_keys_are_hinted() {
    let only_nudge = "[actions.nudge]\ncommand = [\"true\"]\n";
    let app = flow_app(loaded(only_nudge), "partial.log");
    let flow = screen(&app, 120, 30);
    assert!(flow.contains("n nudge"), "{flow}");
    assert!(!flow.contains("N nudge full"), "{flow}");
    assert!(!flow.contains("R retry"), "{flow}");
}

#[test]
fn n_opens_the_confirm_overlay_with_argv_and_cost() {
    let mut app = flow_app(loaded(CONFIG), "confirm.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    let pending = app.pending.as_ref().expect("confirm open");
    assert_eq!(pending.name, "nudge");
    let line = pending.confirm_line();
    assert!(line.contains("argv [\"true\""), "{line}");
    assert!(line.contains("new session, no tools"), "{line}");
    let text = screen(&app, 120, 30);
    assert!(text.contains("Confirm action"), "{text}");
    assert!(text.contains("Enter runs"), "{text}");
}

#[test]
fn any_key_other_than_enter_cancels_and_runs_nothing() {
    let mut app = flow_app(loaded(CONFIG), "cancel.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(key('x'));
    assert!(app.pending.is_none());
    assert!(app.runs.is_empty());
    assert!(!app.actions_log.exists(), "a cancelled run writes no log line");
}

#[test]
fn enter_runs_and_the_card_row_shows_the_exit_code() {
    let mut app = flow_app(loaded(CONFIG), "run.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    assert!(app.pending.is_none());
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("nudge exit 0"));
    assert!(screen(&app, 120, 30).contains("last action: nudge exit 0"));
    let log = std::fs::read_to_string(&app.actions_log).unwrap();
    assert!(log.contains("nudge"), "{log}");
    assert!(log.contains("exit 0"), "{log}");
}

#[test]
fn a_failing_command_shows_its_exit_code() {
    let mut app = flow_app(loaded(CONFIG), "fail.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('N'));
    app.handle_key(enter());
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("nudge_full exit 1"));
}

#[test]
fn a_card_outside_the_allowed_states_gets_no_run() {
    let mut app = flow_app(loaded(CONFIG), "state.log");
    select_code(&mut app, "P3-GATE");
    app.handle_key(key('n'));
    assert!(app.pending.is_none());
    assert!(app.status.as_deref().unwrap_or("").contains("not allowed"), "{:?}", app.status);
    assert!(app.runs.is_empty());
}

#[test]
fn typed_confirm_waits_for_the_card_code() {
    let mut app = flow_app(loaded(CONFIG), "typed.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('R'));
    app.handle_key(enter());
    assert!(app.pending.is_some(), "Enter before the code must not run");
    for c in "P2-RENDER".chars() {
        app.handle_key(key(c));
    }
    assert!(screen(&app, 120, 30).contains("typed: P2-RENDER"));
    app.handle_key(enter());
    assert!(app.pending.is_none());
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("retry exit 0"));
}

#[test]
fn reload_clears_the_last_run() {
    let mut app = flow_app(loaded(CONFIG), "reload.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    assert!(!app.runs.is_empty());
    app.handle_key(key('r'));
    assert!(app.runs.is_empty());
    assert!(!screen(&app, 120, 30).contains("last action"));
}

#[test]
fn cards_page_runs_on_a_card_only_when_flow_state_allows_it() {
    let mut app = flow_app(loaded(CONFIG), "cards.log");
    app.page = Page::Cards;
    app.handle_key(key('n'));
    // The good metrics fixture has cards that are not on the flow board, so they have no flow state.
    assert!(app.pending.is_none());
    assert!(app.status.is_some());
}

#[test]
fn invalid_config_shows_one_warning_line() {
    let app = flow_app(Load::Invalid("actions.toml: [actions.nudge] unknown key `x`".into()), "invalid.log");
    let text = screen(&app, 120, 30);
    assert!(text.contains("Actions off, actions.toml: [actions.nudge] unknown key"), "{text}");
    assert!(!text.contains("n nudge"));
}

#[test]
fn an_absent_config_shows_no_warning_line() {
    let app = flow_app(Load::Off, "absent.log");
    assert!(!screen(&app, 120, 30).contains("Actions off"));
}
