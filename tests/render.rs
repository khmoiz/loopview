//! Terminal rendering through ratatui's TestBackend and key handling. Invented fixtures only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::Theme;
use loopview::ui;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NO_AREAS: &str = include_str!("fixtures/metrics_no_areas.json");
const NOW: i64 = 1_794_823_200; // fixed clock for age checks

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn app_from(text: &str) -> App {
    App::new(
        data::parse(text).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter-loop".into(),
        NOW,
    )
}

/// The good metrics plus the invented flow fixture (3 cards on the wire, 1 advisor run, 1 owner card).
fn flow_app() -> App {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.flow_path = PathBuf::from("tests/fixtures/flow_fixture.json");
    app.reload_flow();
    app
}

fn screen(app: &App, theme: &Theme, w: u16, h: u16) -> (String, Vec<Color>) {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, theme)).unwrap();
    let buf = term.backend().buffer().clone();
    let text = buf.content().iter().map(|c| c.symbol()).collect::<String>();
    let fgs = buf.content().iter().map(|c| c.fg).collect();
    (text, fgs)
}

#[test]
fn health_page_shows_the_overall_state() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (text, _) = screen(&app, &Theme::new(true, true), 100, 30);
    assert!(text.contains("Overall"), "{text}");
    assert!(text.contains("✕ red"), "{text}");
    assert!(text.contains("done_without_ack"));
}

#[test]
fn no_color_keeps_symbols_and_words_and_drops_colour() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (text, fgs) = screen(&app, &Theme::new(false, false), 100, 30);
    assert!(text.contains("✕ red") && text.contains("● green"), "{text}");
    assert!(fgs.iter().all(|c| *c == Color::Reset));
}

#[test]
fn colour_is_applied_to_the_state_word_in_truecolor() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (_, fgs) = screen(&app, &Theme::new(true, true), 100, 30);
    assert!(fgs.contains(&Color::Rgb(0xE0, 0x70, 0x70)));
}

#[test]
fn cards_sort_and_filter_keys_change_the_list() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    assert_eq!(app.page, Page::Cards);
    let worst_first: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(worst_first[0], "t_0a1b2c03");
    app.handle_key(key('s'));
    let by_id: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(by_id[0], "t_0a1b2c01");
    app.handle_key(key('f'));
    let red: Vec<String> = app.visible_cards().iter().map(|c| c.id.clone()).collect();
    assert_eq!(red, vec!["t_0a1b2c03".to_string()]);
}

#[test]
fn missing_areas_show_the_fix_line() {
    let mut app = app_from(NO_AREAS);
    app.handle_key(key('8'));
    let (text, _) = screen(&app, &Theme::new(true, false), 100, 30);
    assert!(
        text.contains("No data. Run python3 -m loop import."),
        "{text}"
    );
}

#[test]
fn every_page_renders_at_80_columns() {
    let mut app = app_from(GOOD);
    for p in Page::ALL {
        app.page = p;
        let (text, _) = screen(&app, &Theme::new(true, false), 80, 24);
        assert!(text.contains(p.title()), "{p:?}: {text}");
    }
}

fn with(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut v: serde_json::Value = serde_json::from_str(GOOD).unwrap();
    edit(&mut v);
    v.to_string()
}

#[test]
fn failures_page_shows_schema_faults_as_invalid_of_entries_with_rate() {
    let text = with(|v| {
        v["system"]["schema_faults"] = serde_json::json!({"entries": 10, "invalid": 3, "rate": 0.3})
    });
    let mut app = app_from(&text);
    app.handle_key(key('5'));
    let (screen_text, _) = screen(&app, &Theme::new(false, false), 120, 40);
    assert!(screen_text.contains("3 of 10 (0.3)"), "{screen_text}");
}

#[test]
fn header_shows_the_scope_live_or_all_time() {
    let live = app_from(&with(|v| v["scope"] = serde_json::json!("live")));
    let (text, _) = screen(&live, &Theme::new(false, false), 120, 10);
    assert!(text.contains("jobhunter-loop · live · metrics"), "{text}");
    let all = app_from(&with(|v| v["scope"] = serde_json::json!("all")));
    let (text, _) = screen(&all, &Theme::new(false, false), 120, 10);
    assert!(text.contains("jobhunter-loop · all time · metrics"), "{text}");
}

#[test]
fn enter_on_a_card_row_opens_cards_and_back_returns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5')); // Failures lists the escalated card first
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.page, Page::Cards);
    app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(app.page, Page::Failures);
}

#[test]
fn q_and_esc_quit_and_question_mark_shows_keys() {
    let mut app = app_from(GOOD);
    app.handle_key(key('?'));
    assert!(app.show_help);
    app.handle_key(key('?'));
    assert!(!app.show_help);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.quit);
}

fn rows(app: &App, theme: &Theme, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app, theme)).unwrap();
    let buf = term.backend().buffer().clone();
    buf.content()
        .chunks(w as usize)
        .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn card_detail_wraps_its_long_lines_at_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    let text = rows(&app, &Theme::new(true, false), 80, 24);
    assert!(text.contains("dated."), "{text}");
}

#[test]
fn no_span_usage_is_named_on_tokens_and_absent_from_roles() {
    let mut app = app_from(GOOD);
    app.handle_key(key('6'));
    let tokens = rows(&app, &Theme::new(true, false), 120, 40);
    assert!(tokens.contains("other (no span)"), "{tokens}");
    assert!(!tokens.contains("not_in_span"), "{tokens}");
    assert!(tokens.contains("Mean tokens in per try"), "{tokens}");
    app.handle_key(key('4'));
    let roles = rows(&app, &Theme::new(true, false), 120, 40);
    assert!(!roles.contains("not_in_span"), "{roles}");
}

fn screen_text(app: &App, w: u16, h: u16) -> String {
    screen(app, &Theme::new(true, false), w, h).0
}

#[test]
fn cards_show_code_and_title_and_the_detail_pane_shows_all_three() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    for (w, h) in [(130, 40), (80, 24)] {
        let text = screen_text(&app, w, h);
        assert!(
            text.contains("LOOP-41") && text.contains("LOOP-43"),
            "{w}: {text}"
        );
    }
    let wide = screen_text(&app, 130, 40);
    assert!(wide.contains("invented sample three"), "{wide}");
    assert!(wide.contains("t_0a1b2c03"), "{wide}");
}

#[test]
fn tokens_show_card_codes_and_company_names_at_130_and_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('6'));
    for (w, h) in [(130, 40), (80, 24)] {
        let text = screen_text(&app, w, h);
        assert!(text.contains("LOOP-42"), "{w}: {text}");
        assert!(text.contains("Example Labs"), "{w}: {text}");
    }
}

#[test]
fn selected_job_shows_its_id_in_the_detail_line() {
    let mut app = app_from(GOOD);
    app.handle_key(key('6'));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)); // past the two cards, onto the first job
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("Job job-demo-001"), "{text}");
}

#[test]
fn per_try_chart_fills_more_than_half_the_width() {
    let mut app = app_from(GOOD);
    app.handle_key(key('6'));
    let text = rows(&app, &Theme::new(true, false), 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains("Mean tokens in per try"))
        .expect("chart title");
    let cols: Vec<usize> = lines[start + 1..]
        .iter()
        .flat_map(|l| {
            l.chars()
                .enumerate()
                .filter(|(_, c)| "▁▂▃▄▅▆▇█".contains(*c))
                .map(|(x, _)| x)
        })
        .collect();
    let (lo, hi) = (cols.iter().min(), cols.iter().max());
    let span = match (lo, hi) {
        (Some(lo), Some(hi)) => hi - lo + 1,
        _ => 0,
    };
    assert!(span > 60, "chart spans {span} of 120 columns\n{text}");
}

#[test]
fn roles_page_names_the_orchestrator_with_role_and_model_at_80_columns() {
    let mut app = app_from(GOOD);
    app.handle_key(key('4'));
    let text = screen_text(&app, 80, 30);
    assert!(text.contains("default · orchestrator · claude-opus-5-5"), "{text}");
    assert!(text.contains("worker-beta · worker · claude-haiku-5-5"), "{text}");
}

#[test]
fn seen_model_that_differs_from_the_config_shows_both_and_auto_is_explained() {
    let mut app = app_from(GOOD);
    app.handle_key(key('4'));
    let text = screen_text(&app, 120, 30);
    assert!(
        text.contains("worker-alpha · worker · claude-haiku-5-5 (cfg: auto (set per chat))"),
        "{text}"
    );
}

#[test]
fn cards_detail_names_the_worker_and_the_reviewers() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    let text = screen_text(&app, 120, 40);
    assert!(text.contains("Worker  worker-beta · worker · claude-haiku-5-5"), "{text}");
    assert!(text.contains("Review  reviewer-one · reviewer · claude-sonnet-5-5"), "{text}");
}

#[test]
fn findings_name_the_worker_of_each_card() {
    let mut app = app_from(GOOD);
    app.handle_key(key('5'));
    let text = screen_text(&app, 120, 40);
    assert!(text.contains("escalated 1 time(s)"), "{text}");
    assert!(text.contains("worker-beta · worker · claude-haiku-5-5"), "{text}");
}

#[test]
fn a_long_model_is_cut_and_the_profile_name_is_kept() {
    let metrics = data::parse(GOOD).unwrap();
    assert_eq!(
        ui::profile_label(&metrics, "worker-alpha", 30),
        "worker-alpha · worker · claud…"
    );
}

#[test]
fn a_file_without_profiles_shows_no_data_not_a_crash() {
    let metrics = data::parse(&with(|v| {
        v.as_object_mut().unwrap().remove("profiles");
    }))
    .unwrap();
    assert_eq!(ui::profile_label(&metrics, "worker-alpha", 80), "worker-alpha · no data · no data");
}

// ---- Flow tab (P3-FLOW-VIEW) ------------------------------------------------

#[test]
fn flow_is_the_first_tab_and_the_wire_names_every_box() {
    let app = flow_app();
    assert_eq!(app.page, Page::Flow);
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("1 Flow") && text.contains("2 Health"), "{text}");
    assert!(text.contains("Flow of jobhunter"), "{text}");
    for name in ["orchestrator", "release", "worker", "receipt", "reviewer", "verdict", "refresh", "ack", "done"] {
        assert!(text.contains(name), "missing box {name}: {text}");
    }
}

#[test]
fn a_card_in_a_box_shows_code_profile_model_and_age() {
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP
    app.handle_key(key('g')); // P2
    app.handle_key(key('g')); // P3: the worker card
    let text = screen_text(&app, 130, 40);
    for part in ["P3-F7", "worker-haiku", "claude-", "haiku-5-5", "4m"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn lit_boxes_have_double_borders_and_empty_boxes_do_not() {
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP: the reviewer card is the only lit box
    let text = screen_text(&app, 130, 40);
    assert_eq!(text.matches('╔').count(), 1, "{text}");
    assert!(text.matches('┌').count() >= 8, "{text}");
    app.handle_key(key('g')); // P2
    app.handle_key(key('g')); // P3: the worker box
    let text = screen_text(&app, 130, 40);
    assert_eq!(text.matches('╔').count(), 1, "{text}");
}

#[test]
fn the_wire_is_lit_up_to_the_furthest_box_and_the_pulse_moves_one_cell_per_tick() {
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP: furthest lit box is the reviewer (5th)
    let shot = |app: &App| rows(app, &Theme::new(true, false), 130, 40);
    let text0 = shot(&app);
    assert!(text0.contains('━'), "lit wire missing: {text0}");
    let at = |text: &str| -> (usize, usize) {
        let row = text.lines().position(|l| l.contains('●')).expect("pulse");
        let col = text.lines().nth(row).unwrap().chars().position(|c| c == '●').unwrap();
        (row, col)
    };
    let (r0, c0) = at(&text0);
    app.tick = 1;
    let (r1, c1) = at(&shot(&app));
    assert_eq!(r0, r1, "the pulse stays on the wire row at 130 columns");
    assert_eq!(c1, c0 + 1, "one cell per tick");
}

#[test]
fn side_boxes_list_their_work_even_when_not_on_the_wire() {
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP: the advisor run of this group
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("advisor") && text.contains("LOOP-12"), "{text}");
    assert!(text.contains("engine") && text.contains("watch"), "{text}");
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP
    app.handle_key(key('g')); // P2: the owner box lists the card waiting for you
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("owner") && text.contains("P2-F4"), "{text}");
}


#[test]
fn groups_cycle_with_g_and_each_group_gets_its_own_wire_in_all_view() {
    let mut app = flow_app();
    assert_eq!(app.group(), None, "the default view is every group");
    let all = screen_text(&app, 130, 40);
    for label in ["LOOP · 2 cards", "P2 · 1 card", "P3 · 1 card"] {
        assert!(all.contains(label), "{label}: {all}");
    }
    app.handle_key(key('g'));
    assert_eq!(app.group(), Some("LOOP".to_string()));
    app.handle_key(key('g'));
    app.handle_key(key('g'));
    assert_eq!(app.group(), Some("P3".to_string()));
    app.handle_key(key('g'));
    assert_eq!(app.group(), None, "g wraps back to every group");
    let one = {
        app.handle_key(key('g'));
        screen_text(&app, 130, 40)
    };
    assert!(one.contains("group LOOP"), "{one}");
    assert!(!one.contains("P3 · 1 card"), "a single group shows one wire: {one}");
}

#[test]
fn at_80_columns_the_boxes_wrap_to_two_rows_and_no_box_text_is_cut() {
    let mut app = flow_app();
    app.handle_key(key('g')); // LOOP only, so the wire fits the 24-row screen
    let text = screen_text(&app, 80, 24);
    // Row two of the wire holds verdict, refresh, ack and done.
    assert!(text.contains("verdict") && text.contains("done"), "{text}");
    assert!(text.contains("orchestrator"), "{text}");
    // Lines break at hyphens and spaces: the whole model name is still there, split across lines.
    assert!(text.contains("claude-"), "{text}");
    assert!(text.contains("sonnet-5-5"), "{text}");
}

#[test]
fn the_flow_page_scrolls_down_when_the_screen_is_too_short() {
    let mut app = flow_app();
    let top = screen_text(&app, 80, 24);
    for _ in 0..40 {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    let bottom = screen_text(&app, 80, 24);
    assert_ne!(top, bottom);
    assert!(bottom.contains("engine") || bottom.contains("owner"), "{bottom}");
}

#[test]
fn missing_flow_file_says_what_to_run() {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.flow_path = PathBuf::from("tests/fixtures/no_such_flow.json");
    app.reload_flow();
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("no_such_flow.json"), "{text}");
    assert!(text.contains("python3 -m loop flow"), "{text}");
}

#[test]
fn a_failed_reload_keeps_the_last_good_flow_on_screen() {
    let mut app = flow_app();
    app.flow_path = PathBuf::from("tests/fixtures/no_such_flow.json");
    app.reload_flow();
    assert!(app.flow.is_some());
    assert!(app.flow_error.is_some());
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("Last reload failed"), "{text}");
    assert!(text.contains("Flow of jobhunter"), "{text}");
}

// ---- Models tab ---------------------------------------------------------------

#[test]
fn models_tab_has_a_row_per_served_model_and_names_the_fallback() {
    let mut app = app_from(GOOD);
    app.handle_key(key('9'));
    assert_eq!(app.page, Page::Models);
    let text = screen_text(&app, 120, 30);
    assert!(text.contains("9 Models"), "{text}");
    assert!(text.contains("claude-haiku-5-5"), "{text}");
    assert!(text.contains("fable-5-5"), "{text}");
    assert!(text.contains("fallback from claude-haiku-5-5"), "{text}");
}

#[test]
fn models_tab_without_a_models_section_says_how_to_get_it() {
    let text = with(|v| {
        v.as_object_mut().unwrap().remove("models");
    });
    let mut app = app_from(&text);
    app.handle_key(key('9'));
    let shown = screen_text(&app, 100, 20);
    assert!(shown.contains("python3 -m loop metrics"), "{shown}");
}
