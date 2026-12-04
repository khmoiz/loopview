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
    assert!(text.contains("Card rows (tokens and cost per card)"), "{text}");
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

/// The first all-digit cell after `name` on each rendered row that starts with `name` (the Cards count).
fn count_cells(rows: &[String], name: &str) -> Vec<String> {
    rows.iter()
        .filter_map(|r| {
            let mut t = r.trim_start_matches(|c: char| !c.is_alphanumeric()).split_whitespace();
            (t.next() == Some(name))
                .then(|| t.find(|c| c.chars().all(|ch| ch.is_ascii_digit())).unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn model_and_executor_card_counts_agree_at_120x34() {
    // Both tables count cards[] (demo: haiku 8 cards, sonnet 5). Each executor shows the same count in Executors and Card outcomes.
    let (roles, _) = screen(&demo_app(Page::Roles), 120, 34);
    for ex in ["worker-haiku", "worker-sonnet"] {
        let counts = count_cells(&roles, ex);
        assert!(counts.len() >= 2 && counts.iter().all(|c| c == &counts[0]), "{ex}: {counts:?}");
    }
    let (models, _) = screen(&demo_app(Page::Models), 120, 34);
    // Only the "Cards and profiles per model" table: its rows follow the title (the Models-served table above has runs).
    let at = models.iter().position(|r| r.contains("Cards and profiles per model")).expect("per-model table");
    let per_model = &models[at..];
    assert_eq!(count_cells(per_model, "claude-haiku-5-5"), ["8"]);
    assert_eq!(count_cells(per_model, "claude-sonnet-5-5"), ["5"]);
    assert_eq!(count_cells(&roles, "worker-haiku"), ["8", "8"]);
    assert_eq!(count_cells(&roles, "worker-sonnet"), ["5", "5"]);
}

#[test]
fn first_pass_never_exceeds_done_in_outcome_rows() {
    // First pass = done on the first try. Demo: haiku 8 cards, 6 done, 6 first; sonnet 5 cards, 3 done, 1 first.
    let (roles, _) = screen(&demo_app(Page::Roles), 120, 34);
    let at = roles.iter().position(|r| r.contains("Card outcomes per executor")).expect("outcome table");
    let rows = &roles[at..];
    for (name, want) in [("worker-haiku", ["8", "6", "6"]), ("worker-sonnet", ["5", "3", "1"])] {
        let row = rows.iter().find(|r| r.trim_start().starts_with(name)).expect(name);
        let nums: Vec<&str> = row.split_whitespace().filter(|c| c.chars().all(|ch| ch.is_ascii_digit())).collect();
        assert_eq!(&nums[..3], want, "{row}");
    }
}

#[test]
fn executors_first_pass_rate_matches_card_outcomes() {
    // Same cards[] source: haiku 6 first of 6 done, sonnet 1 first of 3 done.
    let (roles, _) = screen(&demo_app(Page::Roles), 120, 34);
    let end = roles.iter().position(|r| r.contains("Card outcomes per executor")).expect("outcome table");
    for (name, want) in [("worker-haiku", "100.0%"), ("worker-sonnet", "33.3%")] {
        let row = roles[..end].iter().find(|r| r.contains(name)).expect(name);
        assert!(row.contains(want), "{row}");
    }
}
