//! The Health page at 80x24 and 130x40: every metric row and every first-pass repo row is on screen.
//! Invented fixtures. The verdict file is set for this test binary only.
use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn screen(w: u16, h: u16) -> Vec<String> {
    let metrics = data::load(std::path::Path::new("tests/fixtures/metrics_good.json")).expect("fixture");
    let names: Vec<String> = metrics.metrics.iter().map(|m| m.name.clone()).collect();
    let mut app = App::new(metrics, std::path::PathBuf::from("main.json"), "main".to_string(), 1_764_849_570);
    app.page = Page::Health;
    let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
    let t = Theme::new(false, false);
    term.draw(|f| ui::draw(f, &app, &t)).expect("draw");
    let buf = term.backend().buffer().clone();
    let rows: Vec<String> = (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    assert!(!names.is_empty(), "the fixture has metrics");
    rows
}

#[test]
fn every_metric_and_repo_row_is_on_screen_at_80x24_and_130x40() {
    std::env::set_var(
        "FACTORY_VERDICTS",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/verdicts_synthetic.jsonl"),
    );
    let metrics = data::load(std::path::Path::new("tests/fixtures/metrics_good.json")).expect("fixture");
    let names: Vec<String> = metrics.metrics.iter().map(|m| m.name.clone()).collect();
    for (w, h) in [(80u16, 24u16), (130, 40)] {
        let rows = screen(w, h);
        let text = rows.join("\n");
        // A long metric name is cut with an ellipsis at 80 columns: its first nine characters stay visible.
        for name in &names {
            let head: String = name.chars().take(9).collect();
            assert!(rows.iter().any(|r| r.contains(&head)), "metric {name} hidden at {w}x{h}:\n{text}");
        }
        for repo in ["acme/alpha", "acme/beta", "acme/gamma"] {
            assert!(rows.iter().any(|r| r.contains(repo)), "repo {repo} hidden at {w}x{h}:\n{text}");
        }
    }
}
