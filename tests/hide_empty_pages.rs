//! Tabs for pages with no data are hidden (#310). CVs and Apps show only when their metrics areas hold data.

use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

const WITH_DATA: &str = include_str!("fixtures/metrics_good.json");
const NO_DATA: &str = include_str!("fixtures/metrics_no_areas.json");
const NOW: i64 = 1_794_823_200;

fn app_from(text: &str) -> App {
    // These tests check the job-hunter pages, so they run with --jobhunter on.
    let mut app = App::new(
        data::parse(text).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter-loop".into(),
        NOW,
    );
    app.jobhunter = true;
    app
}

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn tab(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn screen(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, &Theme::new(true, false))).unwrap();
    let buf = term.backend().buffer().clone();
    buf.content()
        .chunks(w as usize)
        .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn tab_bar_hides_cvs_and_apps_without_data_at_80x24_and_120x30() {
    for (w, h) in [(80, 24), (120, 30)] {
        let bar = tab_bar_text(&app_from(NO_DATA), w, h);
        assert!(!bar.contains("CVs") && !bar.contains("Apps"), "{w}x{h} without data shows CVs/Apps: {bar:?}");
        assert!(bar.contains("Flow") && bar.contains("Health"), "{w}x{h} core tabs lost: {bar:?}");
    }
}

#[test]
fn tab_bar_shows_cvs_and_apps_with_data_at_80x24_and_120x30() {
    for (w, h) in [(80, 24), (120, 30)] {
        let bar = tab_bar_text(&app_from(WITH_DATA), w, h);
        assert!(bar.contains("CVs") && bar.contains("Apps"), "{w}x{h} with data lacks CVs/Apps: {bar:?}");
    }
}

/// The tab bar row: the row that names the Flow tab.
fn tab_bar_text(app: &App, w: u16, h: u16) -> String {
    screen(app, w, h).lines().find(|r| r.contains("Flow")).unwrap_or("").to_string()
}

#[test]
fn tab_key_cycles_only_over_visible_pages() {
    let mut app = app_from(NO_DATA);
    let mut seen = Vec::new();
    for _ in 0..app.pages().len() {
        app.handle_key(tab(KeyCode::Tab));
        seen.push(app.page);
    }
    assert!(
        !seen.contains(&Page::Resumes) && !seen.contains(&Page::Applications),
        "Tab landed on a hidden page: {seen:?}"
    );
    assert_eq!(seen.last(), Some(&Page::Flow), "Tab did not wrap back to Flow");
}

#[test]
fn tab_key_reaches_cvs_and_apps_with_data() {
    let mut app = app_from(WITH_DATA);
    let mut seen = Vec::new();
    for _ in 0..app.pages().len() {
        app.handle_key(tab(KeyCode::Tab));
        seen.push(app.page);
    }
    assert!(seen.contains(&Page::Resumes) && seen.contains(&Page::Applications), "Tab skipped CVs or Apps: {seen:?}");
}

#[test]
fn number_key_for_hidden_page_stays_put_with_hint() {
    for (k, hidden) in [('7', Page::Resumes), ('8', Page::Applications)] {
        let mut app = app_from(NO_DATA);
        app.handle_key(key('1'));
        app.handle_key(key(k));
        assert_ne!(app.page, hidden, "key {k} opened a hidden page");
        let status = app.status.clone().unwrap_or_default();
        assert!(status.contains("no data"), "key {k} gave no hint: {status:?}");
    }
}

#[test]
fn number_key_opens_cvs_with_data() {
    let mut app = app_from(WITH_DATA);
    app.handle_key(key('7'));
    assert_eq!(app.page, Page::Resumes);
}

#[test]
fn help_lists_hidden_pages_as_no_data() {
    let mut app = app_from(NO_DATA);
    app.handle_key(key('?'));
    let text = screen(&app, 120, 30);
    assert!(text.contains("hidden: no data (7 CVs, 8 Apps, S Sessions)"), "help lacks hidden line: {text}");
}

#[test]
fn demo_tab_bar_shows_no_cvs_or_apps_at_80x24_and_120x30() {
    let text = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    for (w, h) in [(80, 24), (120, 30)] {
        let bar = tab_bar_text(&app_from(&text), w, h);
        assert!(!bar.contains("CVs") && !bar.contains("Apps"), "demo shows job pages at {w}x{h}: {bar:?}");
    }
}

fn tab_down() -> KeyEvent {
    KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}

/// Enter on a Top jobs row in --demo: CVs is hidden, so the app stays on Tokens and names the page.
#[test]
fn demo_tokens_enter_on_top_job_stays_on_tokens_with_hint() {
    let text = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    let mut app = app_from(&text);
    app.handle_key(key('6'));
    assert_eq!(app.page, Page::Tokens);
    let mut found = false;
    for _ in 0..app.selectable().len() {
        if matches!(app.selectable().get(app.selected()), Some(loopview::app::Target::Job(_))) {
            found = true;
            break;
        }
        app.handle_key(tab_down());
    }
    assert!(found, "demo Tokens has no Top jobs row");
    app.handle_key(tab(KeyCode::Enter));
    assert_eq!(app.page, Page::Tokens, "Enter on a job row left Tokens with CVs hidden");
    let status = app.status.clone().unwrap_or_default();
    assert!(status.starts_with("7 CVs: no data"), "no hint for hidden CVs: {status:?}");
}

#[test]
fn demo_tokens_title_has_no_enter_opens_cvs() {
    let text = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    let mut app = app_from(&text);
    app.handle_key(key('6'));
    let rows = screen(&app, 120, 40);
    let title = rows.lines().find(|r| r.contains("Top 10 jobs by tokens")).expect("jobs panel title");
    assert!(!title.contains("Enter opens CVs"), "title names hidden CVs: {title:?}");
}

/// A reload that empties CVs while CVs is open moves the app to Flow.
#[test]
fn reload_that_empties_cvs_moves_to_flow() {
    let path = std::env::temp_dir().join(format!("loopview-310-{}.json", std::process::id()));
    std::fs::write(&path, WITH_DATA).unwrap();
    let mut app = App::new(data::parse(WITH_DATA).unwrap(), path.clone(), "jobhunter-loop".into(), NOW);
    app.jobhunter = true;
    app.handle_key(key('7'));
    assert_eq!(app.page, Page::Resumes);
    std::fs::write(&path, NO_DATA).unwrap();
    app.reload();
    let _ = std::fs::remove_file(&path);
    assert_eq!(app.page, Page::Flow, "page stayed on hidden CVs after reload");
}

#[test]
fn help_hidden_line_leaves_out_pages_with_data() {
    let mut app = app_from(WITH_DATA);
    app.handle_key(key('?'));
    let text = screen(&app, 120, 30);
    assert!(text.contains("hidden: no data (S Sessions)"), "help hidden line wrong: {text}");
    assert!(!text.contains("7 CVs,") && !text.contains("8 Apps)"), "help lists CVs/Apps as hidden with data: {text}");
}
