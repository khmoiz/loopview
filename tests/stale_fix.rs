//! Round 1 fixes for #410: a hostile `closed_at` is no date, an override-closed card is unconfirmed,
//! the stale line fits 80 columns, and the TUI and `--plain` both say `no date`. Invented fixtures only.
use std::path::PathBuf;
use std::process::Command;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

const BIN: &str = env!("CARGO_BIN_EXE_loopview");

/// One unconfirmed card whose `closed_at` is a valid date-time with ESC and OSC 52 bytes after it (JSON escapes).
const HOSTILE: &str = r#"{"generated":"2026-12-07T00:00:00Z","health":{"overall":"green","metrics":{}},"cards":[{"card":"h1","code":"API-1","done":true,"acked":false,"closed_at":"2026-11-20T10:00:00Z\u001b]52;c;QUJD\u0007"}]}"#;

fn screen(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, &Theme::new(true, true))).unwrap();
    term.backend().buffer().content().iter().map(|c| c.symbol()).collect()
}

fn rows(text: &str, w: usize) -> Vec<String> {
    text.chars().collect::<Vec<_>>().chunks(w).map(|c| c.iter().collect()).collect()
}

fn health_app(text: &str, now: i64) -> App {
    let mut app = App::new(data::parse(text).unwrap(), PathBuf::from("synthetic.json"), "synthetic".into(), now);
    app.page = Page::Health;
    app
}

#[test]
fn plain_prints_no_control_byte_from_a_hostile_closed_at() {
    let dir = std::env::temp_dir().join(format!("loopview-fix410-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("metrics.json");
    std::fs::write(&file, HOSTILE).unwrap();
    let out = Command::new(BIN).arg("--plain").arg("--file").arg(&file).output().expect("run loopview");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "control byte in --plain: {text:?}");
    assert!(!text.contains("QUJD") && !text.contains("2026-11-20"), "hostile date shown: {text}");
    assert!(text.contains("unconfirmed: 1 (oldest no date)"), "{text}");
}

#[test]
fn tui_prints_no_control_byte_from_a_hostile_closed_at() {
    let now = data::parse_iso("2026-12-07T00:00:00Z").unwrap();
    let app = health_app(HOSTILE, now);
    let text = screen(&app, 120, 40);
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "control byte in TUI");
    assert!(!text.contains("QUJD"), "hostile text in TUI");
    assert!(text.contains("oldest: no date"), "{text}");
}

#[test]
fn closed_at_is_kept_only_when_it_is_a_valid_iso_date_time() {
    let card = |at: &str| {
        format!(
            r#"{{"generated":"2026-12-07T00:00:00Z","health":{{"overall":"green"}},"cards":[{{"card":"c1","code":"API-1","done":true,"acked":false,"closed_at":"{at}"}}]}}"#
        )
    };
    let kept = data::parse(&card("2026-11-20T10:00:00+01:00")).unwrap();
    assert_eq!(kept.cards[0].closed_at.as_deref(), Some("2026-11-20T10:00:00+01:00"));
    assert_eq!(kept.oldest_unconfirmed().as_deref(), Some("2026-11-20"));
    for bad in [
        "2026-13-20T10:00:00Z",
        "2026-11-20 10:00:00Z",
        "yesterday",
        "2026-11-20T10:00:00Z trailing",
        "2026-11-20T10:00:00.Z",
    ] {
        let m = data::parse(&card(bad)).unwrap();
        assert_eq!(m.cards[0].closed_at, None, "{bad} kept");
        assert_eq!(m.oldest_unconfirmed(), None, "{bad} gives a date");
    }
}

#[test]
fn card_closed_by_override_counts_as_unconfirmed() {
    let text = r#"{"generated":"2026-12-07T00:00:00Z","health":{"overall":"green"},"cards":[{"card":"o1","code":"API-1","done":true,"acked":true,"closed_by_override":true,"closed_at":"2026-11-20T10:00:00Z"},{"card":"c2","code":"API-2","done":true,"acked":true}]}"#;
    let m = data::parse(text).unwrap();
    assert_eq!(m.unconfirmed().len(), 1);
    assert_eq!(m.oldest_unconfirmed().as_deref(), Some("2026-11-20"));
}

#[test]
fn stale_line_fits_80_columns_and_names_the_fix() {
    let now = data::parse_iso("2026-12-07T00:00:00Z").unwrap();
    let text = r#"{"generated":"2026-11-01T00:00:00Z","health":{"overall":"green"},"cards":[{"card":"c1","code":"API-1","done":true,"acked":true}]}"#;
    let app = health_app(text, now);
    let screen_text = screen(&app, 80, 24);
    let line = rows(&screen_text, 80).into_iter().find(|r| r.contains("Data age")).expect("no Data age row");
    assert!(line.contains("stale") && line.contains("Fix: write the metrics file"), "{line:?}");
}

#[test]
fn tui_shows_oldest_no_date_like_plain() {
    let now = data::parse_iso("2026-12-07T00:00:00Z").unwrap();
    let text = r#"{"generated":"2026-12-07T00:00:00Z","health":{"overall":"green"},"cards":[{"card":"u1","code":"API-1","done":true,"acked":false}]}"#;
    let screen_text = screen(&health_app(text, now), 120, 40);
    assert!(screen_text.contains("oldest: no date"), "{screen_text}");
}
