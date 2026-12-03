//! Layout on tall and short terminals: how many body rows stay blank with the demo data. Invented data only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

const DEMO: &str = include_str!("../demo/metrics.json");
const NOW: i64 = 1_794_823_200; // fixed clock, as in tests/render.rs

fn demo_app(page: Page) -> App {
    let mut app = App::new(data::parse(DEMO).unwrap(), PathBuf::from("demo/metrics.json"), "demo".into(), NOW);
    app.page = page;
    app
}

/// The body rows (between the tab bar and the key footer) that hold no text, and the body row count.
fn blank_body_rows(app: &App, w: u16, h: u16) -> (usize, usize) {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, &Theme::new(true, false))).unwrap();
    let buf = term.backend().buffer().clone();
    let width = usize::from(w);
    let lines: Vec<String> =
        buf.content().chunks(width).map(|row| row.iter().map(|c| c.symbol()).collect::<String>()).collect();
    let body = &lines[2..lines.len() - 1];
    let blank = body.iter().filter(|l| l.trim().is_empty()).count();
    (blank, body.len())
}

#[test]
fn health_at_120x34_leaves_at_most_a_third_empty() {
    let (blank, body) = blank_body_rows(&demo_app(Page::Health), 120, 34);
    assert!(blank * 3 <= body, "health: {blank} of {body} body rows blank");
}

#[test]
fn cards_at_120x34_leaves_at_most_a_third_empty() {
    let (blank, body) = blank_body_rows(&demo_app(Page::Cards), 120, 34);
    assert!(blank * 3 <= body, "cards: {blank} of {body} body rows blank");
}

#[test]
fn every_tall_page_keeps_its_title_at_120x34_and_80x24() {
    for (w, h) in [(120, 34), (80, 24)] {
        for p in [Page::Health, Page::Cards, Page::Roles, Page::Models] {
            let app = demo_app(p);
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| ui::draw(f, &app, &Theme::new(true, false))).unwrap();
            let text: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
            assert!(text.contains(p.title()), "{p:?} at {w}x{h}");
        }
    }
}
