//! Roles and Models on tall terminals: the extra sections and how many body rows stay blank. Invented data only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

const DEMO: &str = include_str!("../demo/metrics.json");
const NOW: i64 = 1_794_823_200; // fixed clock, as in tests/render.rs
                                // Blank body rows per mille at 120x34 on origin/main (a436e39): Roles 13 of 31, Models 18 of 31.
const MAIN_ROLES_BLANK: usize = 419;
const MAIN_MODELS_BLANK: usize = 580;

fn demo_app(page: Page) -> App {
    let mut app = App::new(data::parse(DEMO).unwrap(), PathBuf::from("demo/metrics.json"), "demo".into(), NOW);
    app.page = page;
    app
}

/// Screen rows as text, and the body rows (between the tab bar and the key footer) that hold no text.
fn screen(app: &App, w: u16, h: u16) -> (Vec<String>, usize) {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, &Theme::new(true, false))).unwrap();
    let buf = term.backend().buffer().clone();
    let width = usize::from(w);
    let lines: Vec<String> =
        buf.content().chunks(width).map(|row| row.iter().map(|c| c.symbol()).collect::<String>()).collect();
    let body = &lines[2..lines.len() - 1];
    let blank = body.iter().filter(|l| l.trim().is_empty()).count();
    (lines.clone(), blank * 1000 / body.len())
}

#[test]
fn roles_at_120x34_shows_tokens_by_role_and_fills_more() {
    let (rows, blank) = screen(&demo_app(Page::Roles), 120, 34);
    let text = rows.join("\n");
    assert!(text.contains("Card outcomes per executor"), "{text}");
    assert!(text.contains("worker-sonnet"), "{text}");
    assert!(text.contains("Tokens per run by role"), "{text}");
    assert!(text.contains("Models (tokens per run)"), "{text}");
    assert!(blank < MAIN_ROLES_BLANK, "blank {blank} per mille, main {MAIN_ROLES_BLANK}\n{text}");
}

#[test]
fn models_at_120x34_lists_cards_and_profiles() {
    let (rows, blank) = screen(&demo_app(Page::Models), 120, 34);
    let text = rows.join("\n");
    assert!(text.contains("Cards and profiles per model"), "{text}");
    assert!(text.contains("worker-haiku"), "{text}");
    assert!(text.contains("Tokens per run"), "{text}");
    assert!(text.contains("Cards per model"), "{text}");
    assert!(text.contains("API-1") && text.contains("claude-haiku-5-5"), "{text}");
    assert!(blank < MAIN_MODELS_BLANK, "blank {blank} per mille, main {MAIN_MODELS_BLANK}\n{text}");
}

#[test]
fn short_terminal_has_no_tall_sections() {
    for page in [Page::Roles, Page::Models] {
        let (rows, _) = screen(&demo_app(page), 80, 24);
        let text = rows.join("\n");
        assert!(!text.contains("Cards and profiles per model"), "{page:?}: {text}");
        assert!(!text.contains("Tokens per run by role"), "{page:?}: {text}");
        assert!(!text.contains("Card outcomes per executor"), "{page:?}: {text}");
        assert!(!text.contains("Cards per model"), "{page:?}: {text}");
    }
}
