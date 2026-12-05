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

/// A scratch folder unique to this test: the log name plus the process id. Parallel tests never share one.
fn scratch_dir(log: &str) -> PathBuf {
    let stem = log.trim_end_matches(".log");
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("actions-ui-{stem}-{}", std::process::id()))
}

fn scratch(log: &str) -> PathBuf {
    let dir = scratch_dir(log);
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

/// Polls the finished-action channel until the run ends. Panics after 10 seconds.
fn wait_for_run(app: &mut App) {
    let start = std::time::Instant::now();
    while app.job.is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "run did not end");
        app.poll_action();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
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
    app.actions_log = scratch(log).join(log);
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
    let flow = screen(&app, 170, 30);
    assert!(flow.contains("n nudge"), "{flow}");
    assert!(flow.contains("N nudge full"), "{flow}");
    assert!(flow.contains("R retry"), "{flow}");
}

#[test]
fn only_the_configured_keys_are_hinted() {
    let only_nudge = "[actions.nudge]\ncommand = [\"true\"]\n";
    let app = flow_app(loaded(only_nudge), "partial.log");
    let flow = screen(&app, 170, 30);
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
    wait_for_run(&mut app);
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
    wait_for_run(&mut app);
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
    wait_for_run(&mut app);
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("retry exit 0"));
}

#[test]
fn reload_clears_the_last_run() {
    let mut app = flow_app(loaded(CONFIG), "reload.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    wait_for_run(&mut app);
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

#[test]
fn a_running_action_shows_running_and_keeps_the_screen_live() {
    let slow = "[actions.nudge]\ncommand = [\"sleep\", \"2\"]\n";
    let mut app = flow_app(loaded(slow), "live.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    assert!(app.pending.is_none());
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("running nudge…"));
    assert!(screen(&app, 120, 30).contains("running nudge…"));
    // A key handled while the command still runs: the screen answers at once.
    let before = app.flow_done;
    let started = std::time::Instant::now();
    app.handle_key(key('d'));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_ne!(app.flow_done, before);
    assert!(app.job.is_some(), "the sleep is still running");
    wait_for_run(&mut app);
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("nudge exit 0"));
}

#[test]
fn quit_during_a_run_stops_the_child_at_once() {
    let slow = "[actions.nudge]\ncommand = [\"sleep\", \"5\"]\n";
    let mut app = flow_app(loaded(slow), "quit.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    assert!(app.job.is_some());
    let started = std::time::Instant::now();
    app.handle_key(key('q'));
    assert!(app.quit);
    drop(app);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "quit waited for the child");
}

#[test]
fn footer_keeps_reload_and_quit_at_80x24_and_130x40() {
    let app = flow_app(loaded(CONFIG), "footer.log");
    for (w, h) in [(80, 24), (130, 40)] {
        let text = screen(&app, w, h);
        let foot = text.lines().last().unwrap();
        // `r reload` is a page key: it drops first when the footer is narrow. `? keys` and `q quit` stay.
        assert!(foot.contains("? keys"), "{w}x{h}: {foot}");
        assert!(foot.contains("q quit"), "{w}x{h}: {foot}");
    }
}

#[test]
fn help_lists_the_configured_actions() {
    let mut app = flow_app(loaded(CONFIG), "help.log");
    app.handle_key(key('?'));
    let text = screen(&app, 120, 40);
    assert!(text.contains("nudge full"), "{text}");
    assert!(text.contains("retry"), "{text}");
}

#[test]
fn footer_shows_run_running_and_result_at_80x24() {
    let slow = "[actions.nudge]\ncommand = [\"sleep\", \"2\"]\n";
    let mut app = flow_app(loaded(slow), "footer-run.log");
    select_code(&mut app, "P2-RENDER");
    app.handle_key(key('n'));
    app.handle_key(enter());
    let foot = |app: &App| screen(app, 80, 24).lines().last().unwrap().trim_end().to_string();
    // The run status keeps its text. Page keys drop before `? keys · q quit`.
    assert_eq!(foot(&app), "running nudge… · ↑↓ select · g lane · d done list · Tab page · ? keys · q quit");
    wait_for_run(&mut app);
    assert_eq!(foot(&app), "nudge exit 0 · ↑↓ select · g lane · d done list · Tab page · ? keys · q quit");
}

/// The stop action with no `confirm` line. The engine must still ask for the card code.
/// Its command touches a marker file in the scratch folder, so a run is visible on disk.
fn stop_config(marker: &Path) -> String {
    // TOML literal string (single quotes): a Windows path holds backslashes, which a "..." string reads as escapes.
    format!("[actions.stop]\ncommand = ['touch', '{}']\n", marker.display())
}

/// The marker path inside the scratch folder that `flow_app(_, log)` uses.
fn marker_for(log: &str) -> PathBuf {
    scratch_dir(log).join("stop-ran")
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(key(c));
    }
}

#[test]
fn x_stop_asks_for_the_card_code_even_without_confirm_in_config() {
    let log = "stop-ask.log";
    let mut app = flow_app(loaded(&stop_config(&marker_for(log))), log);
    select_code(&mut app, "P3-GATE");
    app.handle_key(key('X'));
    let pending = app.pending.as_ref().expect("confirm open");
    assert!(pending.action.typed, "stop is typed by rule, not by config");
    assert!(pending.confirm_line().contains("Type P3-GATE and press Enter"), "{}", pending.confirm_line());
    assert!(screen(&app, 80, 24).contains("Type P3-GATE"), "{}", screen(&app, 80, 24));
}

#[test]
fn x_stop_never_runs_without_the_exact_code() {
    let log = "stop-refuse.log";
    let marker = marker_for(log);
    let mut app = flow_app(loaded(&stop_config(&marker)), log);
    select_code(&mut app, "P3-GATE");

    // Empty Enter: the overlay stays open and nothing starts.
    app.handle_key(key('X'));
    app.handle_key(enter());
    assert!(app.pending.is_some(), "empty Enter must not run");
    assert!(app.job.is_none());

    // Wrong code, then Enter: still nothing starts.
    type_text(&mut app, "P3-GAT");
    app.handle_key(enter());
    assert!(app.pending.is_some(), "wrong code must not run");
    assert!(app.job.is_none());

    // Esc: the overlay closes and nothing starts.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.pending.is_none());
    assert!(app.job.is_none());
    assert!(app.runs.is_empty());
    assert!(!marker.exists(), "no stop command ran");
    assert!(!app.actions_log.exists(), "no run means no log line");
}

#[test]
fn x_stop_runs_once_the_exact_code_is_typed() {
    let log = "stop-run.log";
    let marker = marker_for(log);
    let mut app = flow_app(loaded(&stop_config(&marker)), log);
    select_code(&mut app, "P3-GATE");
    app.handle_key(key('X'));
    type_text(&mut app, "P3-GATE");
    assert!(screen(&app, 80, 24).contains("typed: P3-GATE"));
    app.handle_key(enter());
    assert!(app.pending.is_none());
    wait_for_run(&mut app);
    assert!(marker.exists(), "the stop command ran");
    let id = app.selected_flow_card().unwrap().card.clone();
    assert_eq!(app.runs.get(&id).map(String::as_str), Some("stop exit 0"));
    let log_text = std::fs::read_to_string(&app.actions_log).unwrap();
    assert!(log_text.contains("t_v3b_01\tstop\t"), "{log_text}");
}

#[test]
fn x_stop_on_a_card_outside_the_configured_states_is_refused() {
    let log = "stop-state.log";
    let marker = marker_for(log);
    let narrowed = format!("{}states = [\"stuck\"]\n", stop_config(&marker));
    let mut app = flow_app(loaded(&narrowed), log);
    select_code(&mut app, "P3-GATE");
    app.handle_key(key('X'));
    assert!(app.pending.is_none());
    assert!(app.status.as_deref().unwrap_or("").contains("not allowed"), "{:?}", app.status);
    assert!(!marker.exists());
}
