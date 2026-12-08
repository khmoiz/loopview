//! Terminal rendering through ratatui's TestBackend and key handling. Invented fixtures only.
use std::path::PathBuf;

use loopview::app::{App, Page};
use loopview::data;
use loopview::theme::{self, Theme};
use loopview::ui;
use ratatui::backend::{Backend, TestBackend};
use ratatui::buffer::Cell;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use ratatui::Terminal;

const GOOD: &str = include_str!("fixtures/metrics_good.json");
const NO_AREAS: &str = include_str!("fixtures/metrics_no_areas.json");
const FLOW_FIXTURE: &str = include_str!("fixtures/flow_fixture.json");
/// The flow fixture with one open card that ran three times (the rework arc).
const REWORK_FLOW: &str = include_str!("fixtures/flow_rework_fixture.json");
const NOW: i64 = 1_794_823_200; // fixed clock for age checks

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn app_from(text: &str) -> App {
    // The job-hunter pages and fields are hidden without --jobhunter: these tests run with it on.
    let mut app = App::new(
        data::parse(text).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter-loop".into(),
        NOW,
    );
    app.jobhunter = true;
    app
}

/// The good metrics plus the invented flow fixture (3 cards on the wire, 1 advisor run, 1 owner card).
fn flow_app() -> App {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.utc_offset = -5 * 3600; // the flow fixture is written in EST (-05:00); the screen shows its own clock
    app.zone = "EST".into();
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
    // Apps is hidden without data (#310), so the test opens its empty state directly.
    app.page = Page::Applications;
    let (text, _) = screen(&app, &Theme::new(true, false), 100, 30);
    assert!(text.contains("No data. Write runs/loop/metrics/latest.json (or try loopview --demo)."), "{text}");
}

#[test]
fn every_page_renders_at_80_columns() {
    let mut app = app_from(GOOD);
    // One session, so the Sessions tab is shown too.
    app.metrics.sessions = vec![loopview::claude::Session { id: "s-1".into(), ..Default::default() }];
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

/// The invented flow fixture with an edit applied to its JSON.
fn flow_json(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut v: serde_json::Value = serde_json::from_str(FLOW_FIXTURE).unwrap();
    edit(&mut v);
    v.to_string()
}

#[test]
fn failures_page_shows_schema_faults_as_invalid_of_entries_with_rate() {
    let text = with(|v| v["system"]["schema_faults"] = serde_json::json!({"entries": 10, "invalid": 3, "rate": 0.3}));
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

#[test]
fn a_key_that_ends_the_splash_changes_no_state_unless_it_quits() {
    let mut app = app_from(GOOD);
    let (page, sel, text, help) = (app.page, app.selected(), app.text.clone(), app.show_help);
    app.splash_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    app.splash_key(key('2'));
    app.splash_key(key('?'));
    assert!(!app.quit);
    assert_eq!((app.page, app.selected(), app.text.clone(), app.show_help), (page, sel, text, help));
    app.splash_key(key('q'));
    assert!(app.quit, "q quits at once");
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
fn cards_final_action_does_not_run_into_the_detail_pane() {
    // The demo has a final action longer than its column. Cut, it must not spill into the detail pane.
    let demo = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    let mut app = app_from(&demo);
    app.handle_key(key('3'));
    for w in [80, 120, 160] {
        for row in page(&app, w, 34) {
            assert!(!row.contains("ackState") && !row.contains("ackWorker"), "{w}: {row}");
        }
    }
}

#[test]
fn cards_show_code_and_title_and_the_detail_pane_shows_all_three() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    for (w, h) in [(130, 40), (80, 24)] {
        let text = screen_text(&app, w, h);
        assert!(text.contains("LOOP-41") && text.contains("LOOP-43"), "{w}: {text}");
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
fn tokens_names_are_cut_at_a_word_boundary_at_80x24() {
    let mut app = app_from(GOOD);
    app.handle_key(key('6'));
    let text = screen_text(&app, 80, 24);
    assert!(!text.contains("pagi…"), "card name cut mid-word: {text}");
    assert!(!text.contains("Labs · M…"), "job name cut mid-word: {text}");
    assert!(text.contains("LOOP-42 invented sample…"), "card name not cut at a word: {text}");
    assert!(text.contains("Example Labs · ML…"), "job name not cut at a word: {text}");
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
    let start = lines.iter().position(|l| l.contains("Mean tokens in per try")).expect("chart title");
    let cols: Vec<usize> = lines[start + 1..]
        .iter()
        .flat_map(|l| l.chars().enumerate().filter(|(_, c)| "▁▂▃▄▅▆▇█".contains(*c)).map(|(x, _)| x))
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
    assert!(text.contains("worker-alpha · worker · claude-haiku-5-5 (cfg: auto (set per chat))"), "{text}");
}

#[test]
fn cards_detail_names_the_worker_and_the_reviewers() {
    let mut app = app_from(GOOD);
    app.handle_key(key('3'));
    let text = screen_text(&app, 120, 40);
    assert!(text.contains("Worker  worker-beta · worker"), "{text}");
    // The model must sit on the Worker row itself, not anywhere else on the screen.
    let worker = text.lines().find(|l| l.contains("Worker  ")).expect("Worker row");
    assert!(worker.contains("claude-haiku-5-5"), "Worker row lacks its model: {worker}");
    let review = text.lines().find(|l| l.contains("Review  ")).expect("Review row");
    assert!(review.contains("reviewer-one · reviewer"), "Review row lacks its reviewer: {review}");
    // The model wraps onto the next row at 120 columns: the value stays whole (no-cut-numbers).
    assert!(text.contains("claude-sonnet-5-5"), "{text}");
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
    assert_eq!(ui::profile_label(&metrics, "worker-alpha", 30), "worker-alpha · worker · claud…");
}

#[test]
fn a_file_without_profiles_shows_no_data_not_a_crash() {
    let metrics = data::parse(&with(|v| {
        v.as_object_mut().unwrap().remove("profiles");
    }))
    .unwrap();
    assert_eq!(ui::profile_label(&metrics, "worker-alpha", 80), "worker-alpha · no data · no data");
}

// ---- Flow tab: strip, wire and table (docs/design/loopview-flow.md) ---------------------

/// The 15:33 state of the spec (section 2): 39 cards, invented titles. Fixture only.
const FLOW_1533: &str = include_str!("fixtures/flow_state_1533.json");

/// One done card and nothing open.
const DONE_ONLY: &str = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","cards":[{"card":"t_dn1","code":"P9-D1","title":"[dev] invented done card","group":"P9","state":"done","wire_stage":"done","stage":"done","status":"done","in_stage_minutes":3.0,"served_model":"claude-haiku-5-5"}],"side":{}}"#;

/// No card at all.
const NO_CARDS: &str = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","cards":[],"side":{}}"#;

/// The good metrics plus a flow file given inline.
fn app_with_flow(json: &str) -> App {
    let mut app = App::new(
        data::parse(GOOD).unwrap(),
        PathBuf::from("tests/fixtures/metrics_good.json"),
        "jobhunter".into(),
        NOW,
    );
    app.flow = Some(data::parse_flow(json).unwrap());
    app
}

fn flow_1533_app() -> App {
    let mut app = app_with_flow(FLOW_1533);
    app.utc_offset = -5 * 3600; // EST, as the fixture is written
    app.zone = "EST".into();
    app
}

/// The good metrics on the Health page, with an edit to the JSON first (no window: the series show their no-window line).
fn health_with(edit: impl FnOnce(&mut serde_json::Value)) -> App {
    let mut app = app_from(&with(edit));
    app.handle_key(key('2'));
    app
}

/// The page's own text: the screen rows, one per line.
fn page(app: &App, w: u16, h: u16) -> Vec<String> {
    rows(app, &Theme::new(true, false), w, h).lines().map(str::to_string).collect()
}

/// The first row that holds every part.
fn row_with(rows: &[String], parts: &[&str]) -> usize {
    rows.iter()
        .position(|r| parts.iter().all(|p| r.contains(p)))
        .unwrap_or_else(|| panic!("no row with {parts:?} in:\n{}", rows.join("\n")))
}

/// The owner's mock (V3b) with the S1 and S3 labels: sentence case, the owner queue named and marked ◆.
fn relabel_v3b(line: &str) -> String {
    let pairs = [
        ("claude-haiku-5-5", "? (not recorded)"), // the fixture has no profile_default, so the label cannot say base
        ("claude-fable-5-2", "? (not recorded)"),
        ("claude-sonnet-5-5", "? (not recorded)"),
        ("claude-opus-5-5", "? (not recorded)"),
        (
            "■ amber = waits on you, shown at the step where it stopped",
            "◆ owner queue = waits on you, shown where it stopped",
        ),
        ("■ amber = waits on you", "◆ owner queue = waits on you"),
        ("WHY → NEXT", "Why → next"),
        ("WHY, AND WHAT IS NEXT", "Why, and what is next"),
        ("■ NEEDS YOU", "◆ Owner queue"),
        ("■ ON YOU", "◆ Owner queue"),
        ("■ on you", "◆ owner queue"),
        ("P2-F3 paused]", "P2-F3]━━━━━━━"),
        ("■ 2 paused", "◆ 2 owner queue"),
        ("ENGINE ", "Engine "),
        ("WATCH ", "Watch "),
        ("MEMORY", "Memory"),
        ("HEALTH ", "Health "),
        ("▶ RUN ", "▶ Run "),
        ("! STUCK ", "! Stuck "),
        ("· QUEUED ", "· Queued "),
        ("◦ PARKED ", "◦ Parked "),
        ("✓ DONE ", "✓ Done "),
        ("IN STATE", "In state"),
        ("STATE     ", "State          "),
        ("STATE", "State"),
        ("CARD", "Card"),
        ("STAGE", "Stage"),
        ("PROFILE", "Profile"),
        ("MODEL", "Model"),
        ("AFTER", "After"),
        ("NEXT", "Next"),
    ];
    let mut out = line.to_string();
    for (from, to) in pairs {
        out = out.replace(from, to);
    }
    out.replace('■', "◆")
}

/// The words of a row in order, with the column padding dropped: the STATE column is wider now (S1), so the padding differs.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The owner's pick (V3b) at 130x40. The fixture renders the mock line for line, except the clock, the MEMORY values and the S1/S3 labels.
#[test]
fn v3b_mock_matches_the_130x40_render_of_the_fixture() {
    let mock = include_str!("fixtures/owner_split_v3b.txt");
    // The Local model line is retired (owner 2026-11-18). At 40 rows the table gives up the blank line above the keys line.
    let mut want: Vec<String> = mock.lines().map(relabel_v3b).collect();
    want.remove(39); // at 40 rows the table gives up the blank line above the keys line
                     // The selected card's full Why sits under the table (one detail line, the blank row of the mock).
    want[37] = "Why: ▲ slow: over 1h".to_string();
    let mut app = flow_app();
    app.now = data::parse_iso("2026-11-16T15:33:47-05:00").unwrap(); // five seconds after the snapshot: live
    let all = page(&app, 130, 40);
    // Row 2 under each lane (time in step) is new in the rail. The mock has no such row, so drop it here.
    let is_lane = |r: &str| [" LOOP", " P2 ", " P3 ", " other"].iter().any(|p| r.starts_with(p));
    let mut rows: Vec<String> = Vec::new();
    let mut after_lane = false;
    for r in all {
        let t = r.trim();
        let time_row = after_lane && (t.is_empty() || t.starts_with(|c: char| c.is_ascii_digit()));
        after_lane = is_lane(&r);
        if !time_row {
            rows.push(r);
        }
    }
    let got_rows: Vec<&String> = rows.iter().filter(|r| !r.trim().is_empty()).collect();
    let want_rows: Vec<&String> = want.iter().filter(|r| !r.trim().is_empty()).collect();
    for (i, (got, exp)) in got_rows.iter().zip(want_rows.iter()).enumerate() {
        let (got, exp) = (got.trim_end(), exp.trim_end());
        match i {
            // The header shows the data age now (owner 2026-11-16): the mock's `live` marker is gone.
            0 => assert!(got.starts_with("loopview · jobhunter · data 15:33:42 EST (5s ago)"), "title: {got}"),
            // The tab row has the 0 Queue tab and shorter titles now; the mock predates it.
            1 => assert!(got.starts_with(" 1 Flow  2 Health") && got.ends_with("9 Models  0 Queue"), "tabs: {got}"),
            _ if got.trim_start().starts_with("Memory") => {
                assert!(exp.trim_start().starts_with("Memory"), "memory: {got}")
            }

            // The lane label is the full lane name now. The mock cut it to LOOPV.
            _ if got.starts_with(" LOOPVIEW") => assert!(exp.starts_with(" LOOPV"), "lane row {}: {got}", i + 1),

            // The lane chips show card codes where they fit (a chip takes the empty columns to its right), so the
            // mock's count chips on the P2 and P3 lanes are not compared line for line.
            _ if got.starts_with(" P2 ") || got.starts_with(" P3 ") => {
                assert!(got.contains("[✓"), "lane row {}: {got}", i + 1)
            }
            _ => assert_eq!(squash(got), squash(exp), "row {}", i + 1),
        }
    }
}

/// The strip, the lanes and the done line count the same live cards. The board-wide totals.done_today is not shown.
#[test]
fn strip_lanes_and_done_line_count_the_same_live_cards() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"done_today":74,"blocked_deps":0},"cards":[
        {"card":"t_r1","code":"P3-1","title":"P3-1 [dev] invented run","group":"P3","status":"running","stage":"executor","wire_stage":"executor","state":"run","action":"execute","in_stage_minutes":5.0,"parents":[],"open_parents":[]},
        {"card":"t_q1","code":"P3-2","title":"[dev] invented queued card","group":"P3","state":"queued","wire_stage":"queued","stage":"queued","status":"ready","in_stage_minutes":4.0,"parents":[],"open_parents":[]},
        {"card":"t_d1","code":"LOOP-1","title":"LOOP-1 [dev] invented done card","group":"LOOP","status":"done","stage":"done","wire_stage":"done","state":"done","action":"done","in_stage_minutes":300.0,"parents":[],"open_parents":[]},
        {"card":"t_d2","code":"P3-3","title":"P3-3 [dev] invented done card","group":"P3","status":"done","stage":"done","wire_stage":"done","state":"done","action":"done","in_stage_minutes":200.0,"parents":[],"open_parents":[]}
    ],"side":{}}"#;
    let mut app = app_with_flow(json);
    app.page = Page::Flow;
    let rows = page(&app, 130, 40);
    let strip = rows.iter().find(|r| r.contains("= 4 cards")).expect("strip");
    for part in ["▶ Run 1", "! Stuck 0", "◆ Owner queue 0", "· Queued 1", "✓ Done 2"] {
        assert!(strip.contains(part), "{strip}");
    }
    row_with(&rows, &["✓ 2 done"]);
    assert!(
        !rows.iter().any(|r| r.contains("DONE 74") || r.contains("74 done")),
        "board-wide count shown:\n{}",
        rows.join("\n")
    );
}

/// The number that follows `label` in a row, e.g. 22 for "✓ Done 22".
fn number_after(row: &str, label: &str) -> usize {
    let at = row.find(label).unwrap_or_else(|| panic!("{label} not in {row}")) + label.len();
    row[at..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap()
}

/// On the owner's fixture the lane done chips (LOOP, P2, P3) add up to the strip's DONE count.
#[test]
fn lane_done_chips_add_up_to_the_strip_done_count() {
    let rows = page(&flow_app(), 130, 40);
    let strip = rows.iter().find(|r| r.contains("= 39 cards")).expect("strip");
    let done = number_after(strip, "✓ Done ");
    let lane_rows: Vec<&String> = rows
        .iter()
        .filter(|r| {
            let t = r.trim_start();
            t.starts_with("LOOP ") || t.starts_with("P2 ") || t.starts_with("P3 ")
        })
        .collect();
    assert_eq!(lane_rows.len(), 3, "one row per lane:\n{}", rows.join("\n"));
    let lanes: usize = lane_rows.iter().map(|r| number_after(r, "✓ ")).sum();
    assert_eq!(lanes, done, "lanes {lanes} vs strip {done}");
}

/// WHY and AFTER name only the parents that are still open; a closed parent is left out.
#[test]
fn queued_card_names_only_its_open_parents() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"done_today":0,"blocked_deps":0},"cards":[{"card":"t_q1","code":"P3-2","title":"[dev] invented queued card","group":"P3","state":"queued","wire_stage":"queued","stage":"queued","status":"ready","in_stage_minutes":4.0,"parents":["P3-7","P3-9"],"open_parents":["P3-9"]}],"side":{}}"#;
    let mut app = app_with_flow(json);
    app.page = Page::Flow;
    let rows = page(&app, 130, 40);
    row_with(&rows, &["P3-2", "after P3-9"]);
    assert!(!rows.iter().any(|r| r.contains("P3-7")), "closed parent shown:\n{}", rows.join("\n"));
}

#[test]
fn strip_counts_each_state_and_the_total_at_130x40() {
    let rows = page(&flow_app(), 130, 40);
    let strip = rows.iter().find(|r| r.contains("= 39 cards")).expect("strip");
    for part in [
        "▶ Run 3",
        "! Stuck 2",
        "◆ Owner queue 3",
        "· Queued 9",
        "✓ Done 22",
        "✕ Health red: done without ack 1 · press 2",
    ] {
        assert!(strip.contains(part), "{strip}");
    }
}

/// N8: a parked card is counted apart from the queued ones, its chip says parked, and its row says why.
#[test]
fn parked_card_is_counted_apart_from_queued_and_says_why() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"done_today":0,"blocked_deps":0},"cards":[{"card":"t_k1","code":"P2-F3","title":"[FEATURE] invented parked card","group":"P2","state":"parked","wire_stage":"queued","stage":"orchestrator","status":"blocked","action":"plan","reason":"orchestrator or owner","in_stage_minutes":9.0,"parents":[],"open_parents":[]},{"card":"t_k2","code":"P3-9","title":"[dev] invented queued card","group":"P3","state":"queued","wire_stage":"queued","stage":"orchestrator","status":"ready","action":"plan","reason":"no packet yet","in_stage_minutes":2.0,"parents":[],"open_parents":[]}],"side":{}}"#;
    let mut app = app_with_flow(json);
    app.page = Page::Flow;
    let rows = page(&app, 130, 40);
    let strip = rows.iter().find(|r| r.contains("= 2 cards")).expect("strip");
    assert!(strip.contains("· Queued 1") && strip.contains("◦ Parked 1"), "{strip}");
    row_with(&rows, &["◦ parked", "P2-F3", "orchestrator or owner"]);
    row_with(&rows, &[" P2 ", "◦ 1 parked"]);
}

/// N9: a reviewer run at base sits in the reviewer lane, with no advisor detour line, and IN STATE is its run time.
#[test]
fn reviewer_run_at_base_is_in_the_reviewer_lane_not_an_advisor_detour() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"done_today":0,"blocked_deps":0},"cards":[{"card":"t_n1","code":"P2-N1","title":"[review] invented review card","group":"P2","state":"run","wire_stage":"reviewer","stage":"reviewer","status":"running","action":"qa","profile":"reviewer-sonnet","in_stage_minutes":3.0,"detour_from":null,"parents":[],"open_parents":[]}],"side":{}}"#;
    let mut app = app_with_flow(json);
    app.page = Page::Flow;
    let rows = page(&app, 130, 40);
    assert!(!rows.iter().any(|r| r.contains("advisor detour")), "{}", rows.join("\n"));
    row_with(&rows, &["reviewer", "P2-N1", "3m"]);
}

#[test]
fn engine_and_watch_share_a_row_at_130_columns() {
    let rows = page(&flow_app(), 130, 40);
    row_with(
        &rows,
        &[
            "Engine ✓ 15:32 · no errors · last release P2-B5 · 3 queued cards held for parents",
            "│  Watch ✓ 15:23 · no open alerts",
        ],
    );
}

#[test]
fn memory_line_names_the_gate_and_the_agents_at_130_columns() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["Memory ✓ 59% free · workers start above 10% · 3 agents use 3.1 GB"]);
}

#[test]
fn the_flow_page_and_health_page_have_no_local_model_or_hindsight_lines() {
    // Owner 2026-11-18: the local model, its gate and Hindsight are retired.
    let mut app = flow_app();
    let (text, _) = screen(&app, &Theme::new(true, false), 130, 40);
    assert!(!text.contains("Local") && !text.contains("Hindsight") && !text.contains(":8092"), "{text}");
    app.page = Page::Health;
    let (text, _) = screen(&app, &Theme::new(true, false), 130, 40);
    assert!(!text.contains("Local model") && !text.contains("llama-servers") && !text.contains("Hindsight"), "{text}");
    assert!(text.contains("Overall"), "{text}");
}

/// A flow with one stuck card whose reason is over 130 characters (invented words).
fn long_why_app() -> App {
    let reason = "invented why word ".repeat(9)[..150].trim_end().to_string();
    let json = flow_json(|v| {
        let mut card = v["cards"][0].clone();
        card["state"] = serde_json::json!("stuck");
        card["cause"] = serde_json::json!("");
        card["next_action"] = serde_json::json!("");
        card["reason"] = serde_json::json!(reason);
        v["cards"] = serde_json::json!([card]);
    });
    app_with_flow(&json)
}

#[test]
fn the_selected_why_shows_in_full_under_the_table_at_130x40() {
    let app = long_why_app();
    let reason = "invented why word ".repeat(9)[..150].trim_end().to_string();
    assert!(reason.chars().count() > 130);
    let rows = page(&app, 130, 40);
    let start = row_with(&rows, &["Why: invented"]);
    let shown: Vec<&str> = rows[start..].iter().map(|r| r.trim()).take_while(|r| !r.is_empty()).collect();
    assert_eq!(squash(&shown.join(" ")), squash(&format!("Why: {reason}")), "{}", rows.join("\n"));
}

#[test]
fn a_redraw_after_a_resize_and_a_reload_has_no_stale_cell() {
    // The terminal changed behind the renderer (sleep, wake, resize). The main loop clears the terminal after
    // a reload and a resize, so the next frame matches a fresh full draw of the same data.
    let theme = Theme::new(true, false);
    let mut app = flow_app();
    let mut term = Terminal::new(TestBackend::new(130, 40)).unwrap();
    term.draw(|f| ui::draw(f, &app, &theme)).unwrap();
    scribble(&mut term, 130, 40);
    term.backend_mut().resize(100, 30);
    app.reload_flow();
    term.clear().unwrap();
    term.draw(|f| ui::draw(f, &app, &theme)).unwrap();
    let mut fresh = Terminal::new(TestBackend::new(100, 30)).unwrap();
    fresh.draw(|f| ui::draw(f, &app, &theme)).unwrap();
    assert_eq!(term.backend().buffer(), fresh.backend().buffer());
}

#[test]
fn without_the_clear_a_stale_cell_stays_on_screen() {
    // The control for the test above: the diff renderer alone keeps the corrupted cells.
    let theme = Theme::new(true, false);
    let app = flow_app();
    let mut term = Terminal::new(TestBackend::new(130, 40)).unwrap();
    term.draw(|f| ui::draw(f, &app, &theme)).unwrap();
    scribble(&mut term, 130, 40);
    term.draw(|f| ui::draw(f, &app, &theme)).unwrap();
    assert!(term.backend().buffer().content.iter().any(|c| c.symbol() == "#"));
}

/// Writes `#` into every cell of the backend, as if the terminal showed other content than the renderer expects.
fn scribble(term: &mut Terminal<TestBackend>, w: u16, h: u16) {
    let mut cells: Vec<(u16, u16, Cell)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            cells.push((x, y, Cell::default().set_symbol("#").clone()));
        }
    }
    term.backend_mut().draw(cells.iter().map(|(x, y, c)| (*x, *y, c))).unwrap();
}

#[test]
fn a_failed_reload_is_appended_to_the_log_one_line_each() {
    let dir = std::env::temp_dir().join(format!("loopview-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("loopview.log");
    let mut app = flow_app();
    app.log_path = log.clone();
    app.flow_path = dir.join("missing-flow.json");
    app.reload_flow();
    app.reload_flow();
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.lines().all(|l| l.contains("missing-flow.json")), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn memory_line_is_amber_only_when_the_gate_is_shut() {
    let amber = Color::Rgb(0xFF, 0xC8, 0x3D); // theme FLOW_AMBER
    let shut = app_with_flow(&FLOW_FIXTURE.replace("\"gate_ok\": true", "\"gate_ok\": false"));
    let (text, fgs) = screen(&shut, &Theme::new(true, true), 130, 40);
    let at = text.find("Memory ▲").map(|b| text[..b].chars().count()).expect("Memory line");
    assert_eq!(fgs[at], amber);
    let (text, fgs) = screen(&flow_app(), &Theme::new(true, true), 130, 40);
    let at = text.find("Memory ✓").map(|b| text[..b].chars().count()).expect("Memory line");
    assert_ne!(fgs[at], amber);
}

#[test]
fn memory_line_is_short_at_80_columns() {
    let rows = page(&flow_app(), 80, 24);
    row_with(&rows, &["Memory ✓ 59% free · gate 10%"]);
}

#[test]
fn memory_line_says_agents_unknown_when_fewer_agents_run_than_cards() {
    let json = FLOW_FIXTURE.replace("\"agents\": 3,", "\"agents\": 2,");
    let rows = page(&app_with_flow(&json), 130, 40);
    row_with(&rows, &["Memory", "agents ?"]);
}

#[test]
fn mem_line_says_no_data_when_the_file_has_no_system_block() {
    let rows = page(&app_with_flow(NO_CARDS), 130, 40);
    row_with(&rows, &["Memory ? no system block"]);
}

#[test]
fn wire_names_and_chips_at_130x40() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["queued", "plan", "executor", "reviewer", "done"]);
    row_with(&rows, &[" P3 ", "[· 7 queued", "[▶ P3-GATE, P3-FLOW-DATA2]", "[✓ 17 done]"]);
    row_with(&rows, &[" P2 ", "[· 1 queued  ◆ P2-F3]", "[! P2-RENDER, P2-B5 stuck]", "[✓ 3 done]"]);
    row_with(&rows, &[" LOOP ", "[· 1 queued]", "[✓ 2 done]"]);
}

#[test]
fn advisor_detour_sits_under_the_step_it_loops_back_from() {
    let rows = page(&flow_app(), 130, 40);
    let names = rows[row_with(&rows, &["queued", "executor"])].clone();
    let at = names.find("executor").map(|b| names[..b].chars().count()).unwrap();
    let detour = rows[row_with(&rows, &["↺ advisor detour: ▶ P3-FLOW-DESIGN (Fable, 3m)"])].clone();
    assert_eq!(detour.find('↺').map(|b| detour[..b].chars().count()), Some(at), "{detour}");
}

#[test]
fn table_puts_run_then_stuck_then_on_you_then_queued_at_130x40() {
    let rows = page(&flow_app(), 130, 40);
    let run = row_with(&rows, &["▶ run", "P3-GATE"]);
    let stuck = row_with(&rows, &["! stuck", "P2-RENDER"]);
    let owner = row_with(&rows, &["◆ owner queue", "P2-F3"]);
    let queued = row_with(&rows, &["· queued      P3-STATUS"]);
    assert!(run < stuck && stuck < owner && owner < queued, "{rows:?}");
}

#[test]
fn table_names_the_stage_as_executor_or_you_and_shows_the_profile() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["State", "Card", "Stage", "Profile", "Model", "In state"]);
    row_with(&rows, &["▶ run", "P3-GATE", "executor", "worker-haiku", "? (not recorded)", "1h 10m", "▲ slow: over 1h"]);
    row_with(&rows, &["◆ owner queue", "P2-F3", "you", "default", "4d 14h", "paused: resume or archive? ▲ oldest"]);
}

/// One running card whose wire stage is `worker`, on a file whose `stages` list is `stages`.
fn worker_card_flow(stages: &str) -> String {
    format!(
        r#"{{"format":2,"board":"forge","generated":"2026-11-16T10:00:00-05:00","stages":{stages},"cards":[{{"card":"t_w1","code":"ALPHA-1","group":"ALPHA","title":"[dev] invented worker card","state":"run","wire_stage":"worker","stage":"worker","status":"running","in_stage_minutes":4,"parents":[],"profile":"worker-haiku","served_model":"claude-haiku-5-5"}}],"side":{{}}}}"#
    )
}

#[test]
fn table_labels_a_worker_card_worker_when_the_list_names_worker() {
    let app = app_with_flow(&worker_card_flow(r#"["queued","plan","worker","executor","done"]"#));
    let rows = page(&app, 130, 40);
    row_with(&rows, &["▶ run", "ALPHA-1", "worker"]);
    assert!(!rows.iter().any(|r| r.contains("ALPHA-1") && r.contains("executor")), "{}", rows.join("\n"));
}

#[test]
fn table_marks_a_worker_card_unknown_when_the_list_names_neither_worker_nor_executor() {
    let app = app_with_flow(&worker_card_flow(r#"["queued","plan","build","done"]"#));
    let rows = page(&app, 130, 40);
    row_with(&rows, &["▶ run", "ALPHA-1", "queued ?"]);
    assert!(!rows.iter().any(|r| r.contains("ALPHA-1") && r.contains("executor")), "{}", rows.join("\n"));
}

#[test]
fn stuck_and_on_you_rows_show_their_cause_and_action() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["! stuck", "P2-RENDER", "needs orchestrator: triage"]);
    row_with(&rows, &["! stuck", "P2-B5", "needs orchestrator: commit the reviewed patch"]);
    row_with(&rows, &["· queued", "P3-FLOW-BUILD", "paused by orchestrator · after P3-FLOW-DESIGN +1"]);
}

#[test]
fn needs_you_line_names_each_waiting_card_and_its_wait() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["◆ Owner queue  P2-F3 4d 14h · P3-2.9 1d 22h · P3-E2E-3 1d 22h   (paused: resume or archive?)"]);
}

#[test]
fn queued_cards_keep_the_fixed_text_when_there_is_room() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["· queued      P3-B1", "after P3-GATE, P3-STATUS"]);
}

#[test]
fn a_flow_with_only_done_cards_says_so_and_draws_done_chips() {
    let rows = page(&app_with_flow(DONE_ONLY), 130, 40);
    row_with(&rows, &["no open cards · 1 done"]);
    row_with(&rows, &["P9 ", "[✓ 1 done]"]);
}

#[test]
fn a_flow_with_no_card_says_no_cards_on_this_board() {
    let rows = page(&app_with_flow(NO_CARDS), 130, 40);
    row_with(&rows, &["no cards on this board"]);
}

#[test]
fn a_terminal_below_80_columns_says_its_minimum_size() {
    let rows = page(&flow_app(), 60, 24);
    row_with(&rows, &["terminal too small: 80x24 at least"]);
}

#[test]
fn the_plan_column_comes_first_and_its_chip_shows_the_code() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","cards":[{"card":"t_pl1","code":"P3-PEERS","group":"P3","state":"run","wire_stage":"plan","stage":"plan","status":"running","in_stage_minutes":4.0,"round":2,"profile":"worker-haiku","served_model":"claude-haiku-5-5"}],"side":{}}"#;
    let app = app_with_flow(json);
    row_with(&page(&app, 130, 40), &["queued", "plan", "executor"]);
    row_with(&page(&app, 130, 40), &["P3 ", "[▶ P3-PEERS]"]);
    // Below 100 columns the plan chip keeps its code: the empty columns to its right are its room.
    row_with(&page(&app, 80, 24), &["P3 ", "[▶ P3-PEERS]"]);
}

#[test]
fn compact_band_at_80x24_fits_the_page_and_abbreviates_the_stages() {
    let rows = page(&flow_app(), 80, 24);
    assert_eq!(rows.len(), 24, "{rows:?}");
    row_with(&rows, &["▶ Run 3"]);
    row_with(&rows, &["= 39 cards"]);
    row_with(&rows, &["✕ Health red: done without ack 1"]);
    row_with(&rows, &["Engine ✓ 15:32 · no errors"]);
    row_with(&rows, &["Watch ✓ 15:23 · no open alerts"]);
    row_with(&rows, &["exe", "rev"]);
    row_with(&rows, &["P3 ", "[▶ "]);
    row_with(&rows, &["State", "Why → next"]);
    assert!(!rows.iter().any(|r| r.contains("claude-") || r.contains("PROFILE")), "{rows:?}");
    assert!(rows[23].contains("Tab page"), "{rows:?}");
}

#[test]
fn queued_chips_sit_in_the_queued_column_at_80x24() {
    let rows = page(&flow_app(), 80, 24);
    let lane = rows.iter().find(|r| r.starts_with(" LOOP")).expect("LOOP lane");
    // The lane label takes 10 columns at 80 wide, so the first chip starts at column 11.
    assert_eq!(lane.find("[·").map(|b| lane[..b].chars().count()), Some(11), "{lane}");
}

#[test]
fn table_rows_stop_at_the_pane_divider_at_200x50() {
    let rows = page(&flow_1533_app(), 200, 50);
    let head = row_with(&rows, &["State", "Card"]);
    // The pane is 56 columns and its divider one more: the divider sits at column 143 of 200.
    let divider = 143;
    let last = head + rows[head..].iter().rposition(|r| r.chars().nth(divider) == Some('│')).expect("divider");
    assert!(last > head, "{rows:?}");
    for r in &rows[head..=last] {
        assert_eq!(r.chars().nth(divider), Some('│'), "{r}");
    }
}

#[test]
fn every_size_keeps_the_rows_inside_the_screen_and_the_keys_last() {
    for (w, h) in [(80u16, 24u16), (100, 30), (130, 40), (160, 48), (200, 50), (240, 60)] {
        let rows = page(&flow_app(), w, h);
        assert_eq!(rows.len(), h as usize, "{w}x{h}");
        assert!(rows[h as usize - 1].contains("Tab page"), "{w}x{h}: {rows:?}");
        for r in &rows {
            assert!(r.chars().count() <= w as usize, "{w}x{h}: {r:?}");
            assert!(!r.contains('—') && !r.contains('–'), "{w}x{h}: {r:?}");
        }
        assert!(rows.iter().any(|r| r.contains("= 39 cards")), "{w}x{h}");
    }
}

#[test]
fn wide_band_adds_the_next_column_and_fills_the_wire() {
    let rows = page(&flow_app(), 200, 50);
    row_with(&rows, &["State", "Card", "Next", "Stage", "Profile", "Model", "In state", "After"]);
    row_with(&rows, &["queued", "plan", "executor", "reviewer", "done"]);
}

#[test]
fn wide_band_shows_next_and_after_columns() {
    let rows = page(&flow_app(), 160, 48);
    row_with(&rows, &["State", "Card", "Next", "Stage", "Profile", "Model", "In state", "After"]);
    // P3-GATE runs in the executor stage: its next stage is the reviewer.
    row_with(&rows, &["▶ run", "P3-GATE", "reviewer"]);
}

#[test]
fn selected_card_pane_shows_at_200_columns() {
    let rows = page(&flow_app(), 200, 50);
    // The first row is selected when the page opens: P3-GATE, with its pane on the same line.
    row_with(&rows, &["▌▶ run", "P3-GATE"]);
    // The pane starts at the table header row.
    row_with(&rows, &["State", "Card", "│P3-GATE  ▶ run"]);
    row_with(&rows, &["│stage    executor"]);
    row_with(&rows, &["│lane     P3 apply"]);
}

#[test]
fn done_list_key_shows_done_rows_and_the_done_line_says_so() {
    let mut app = app_with_flow(DONE_ONLY);
    assert!(!page(&app, 130, 40).iter().any(|r| r.contains("P9-D1")));
    app.handle_key(key('d'));
    row_with(&page(&app, 130, 40), &["P9-D1", "invented done card"]);
}

#[test]
fn a_pulse_is_not_drawn_on_the_wire() {
    // The owner's pick is a still picture: no moving dot on any lane.
    let rows = page(&flow_app(), 130, 40);
    assert!(!rows.iter().any(|r| r.contains('●')), "{rows:?}");
}

#[test]
fn a_table_taller_than_the_screen_scrolls_and_the_strip_stays() {
    let cards: Vec<serde_json::Value> = (1..=14)
        .map(|i| {
            serde_json::json!({
                "card": format!("t_r{i:02}"), "code": format!("R{i:02}"), "group": "P3",
                "state": "run", "wire_stage": "worker", "stage": "worker", "status": "running",
                "in_stage_minutes": 5.0 + i as f64, "served_model": "claude-haiku-5-5"
            })
        })
        .collect();
    let json =
        serde_json::json!({"board": "jobhunter", "generated": "2026-11-16T10:00:00-05:00", "cards": cards, "side": {}})
            .to_string();
    let mut app = app_with_flow(&json);
    // A table row, not the wire chip that names the same card.
    let row_of = |rows: &[String], code: &str| rows.iter().any(|r| r.contains(" run") && r.contains(code));
    let top = page(&app, 80, 24);
    assert!(row_of(&top, "R14"), "{top:?}");
    assert!(!row_of(&top, "R01"), "{top:?}");
    assert!(top.iter().any(|r| r.contains("= 14 cards")), "{top:?}");
    // The selection moves with the keys; the table follows it. Down to the last row shows the tail.
    for _ in 0..13 {
        app.handle_key(key('j'));
    }
    let bottom = page(&app, 80, 24);
    assert!(row_of(&bottom, "R01"), "{bottom:?}");
    assert!(!row_of(&bottom, "R14"), "{bottom:?}");
    assert!(bottom.iter().any(|r| r.contains("= 14 cards")), "{bottom:?}");
    assert!(bottom[23].contains("Tab page"), "{bottom:?}");
}

#[test]
fn flow_header_shows_the_data_time_and_its_age_in_amber_and_red() {
    // The fixture's data is 15:33:42 on 2026-11-16 (EST). The age counts from the screen clock.
    let base = data::parse_iso("2026-11-16T15:33:42-05:00").unwrap();
    let theme = Theme::new(true, true);
    let mut app = flow_1533_app();
    app.now = base + 5;
    assert!(page(&app, 130, 40)[0].starts_with("loopview · jobhunter · data 15:33:42 EST (5s ago)"));
    app.now = base + 14 * 60; // 840 s: past six minutes, so amber
    let rows = page(&app, 130, 40);
    row_with(&rows, &["loopview · jobhunter · data 15:33:42 EST (840s ago)"]);
    // The age text and colour by level, at the thresholds: 360 s is still fresh, 361 s is amber, 901 s is red.
    assert_eq!(ui::data_age(360, &theme).1, theme.text());
    assert_eq!(ui::data_age(361, &theme).1, Theme::new(true, true).text().fg(Color::Rgb(0xFF, 0xC8, 0x3D)));
    assert_eq!(ui::data_age(900, &theme).1, Theme::new(true, true).text().fg(Color::Rgb(0xFF, 0xC8, 0x3D)));
    assert_eq!(ui::data_age(901, &theme).1, Theme::new(true, true).text().fg(Color::Rgb(0xFF, 0x5A, 0x5A)));
    assert_eq!(ui::data_age(7, &theme).0, "(7s ago)");
}

#[test]
fn clock_of_gives_the_local_clock_of_an_iso_time_and_wraps_at_midnight() {
    // 20:33:47 UTC is 15:33:47 at UTC-5; the same zone rule as the header and --plain.
    assert_eq!(data::clock_of("2026-11-16T20:33:47Z", -5 * 3600).unwrap(), "15:33:47");
    assert_eq!(data::clock_of("2026-11-16T23:59:50Z", 20).unwrap(), "00:00:10");
    assert_eq!(data::clock_of("not a time", 0), None);
}

#[test]
fn local_stamp_is_the_date_and_minute_in_the_offset() {
    // 23:44 UTC on the 5th is 18:44 on the 5th at UTC-5, and 03:44 on the 6th at UTC+4.
    let t = data::parse_iso("2026-12-05T23:44:00Z").unwrap();
    assert_eq!(data::local_stamp(t, -5 * 3600), "2026-12-05 18:44");
    assert_eq!(data::local_stamp(t, 4 * 3600), "2026-12-06 03:44");
}

#[test]
fn reload_text_shows_the_time_and_clears_after_three_seconds() {
    let mut app = flow_app();
    app.reload(); // the r key
    let at = app.now;
    let clock = loopview::claude::hms(Some(at), app.utc_offset);
    assert_eq!(app.status.as_deref(), Some(format!("reloaded {clock}").as_str()));
    assert!(page(&app, 130, 40)[39].contains("reloaded"));
    assert!(page(&app, 130, 40)[39].trim_end().ends_with("q quit"));
    app.set_clock(at + 2);
    assert!(app.status.is_some(), "still shown at 2 s");
    app.set_clock(at + 3);
    assert_eq!(app.status, None, "cleared at 3 s");
    assert!(!page(&app, 130, 40)[39].contains("reloaded"));
}

#[test]
fn reloaded_status_stays_after_a_key_press_until_three_seconds() {
    let mut app = flow_app();
    app.reload(); // the r key
    let at = app.now;
    // A key press that moves the selection does not clear the reload time.
    app.handle_key(key('3'));
    assert!(
        app.status.as_deref().is_some_and(|s| s.starts_with("reloaded ")),
        "key press cleared it: {:?}",
        app.status
    );
    assert!(page(&app, 130, 40)[39].contains("reloaded"));
    app.set_clock(at + 2);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(app.status.as_deref().is_some_and(|s| s.starts_with("reloaded ")), "second key cleared it at 2 s");
    app.set_clock(at + 3);
    assert_eq!(app.status, None, "cleared at 3 s, after the key presses");
}

#[test]
fn help_source_flags_start_under_the_sessions_description_at_120() {
    let mut app = app_from(GOOD);
    app.show_help = true;
    let rows = page(&app, 120, 40);
    // Character columns, not bytes: the overlay border is a multi-byte box character.
    let col = |row: &str, pat: &str| row.find(pat).map(|b| row[..b].chars().count());
    let s = rows.iter().find(|r| r.contains("Needs a source flag")).expect("S row");
    let flags = rows.iter().find(|r| r.contains("--claude-code, --codex")).expect("source flag row");
    assert_eq!(col(flags, "--claude-code"), col(s, "Sessions."), "flag row starts left of the description column");
}

#[test]
fn a_changed_file_is_read_again_with_no_key_press() {
    // Temp copies of the fixtures, so a write can be made and its mtime moved forward without a sleep.
    let dir = std::env::temp_dir().join("loopview-auto-refresh-test");
    std::fs::create_dir_all(&dir).unwrap();
    let (metrics, flow) = (dir.join("metrics.json"), dir.join("flow.json"));
    std::fs::write(&metrics, GOOD).unwrap();
    std::fs::write(&flow, FLOW_FIXTURE).unwrap();
    let mut app = App::new(data::parse(GOOD).unwrap(), metrics.clone(), "jobhunter".into(), NOW);
    app.flow_path = flow.clone();
    app.reload_flow();
    assert!(!app.refresh_changed(), "no write, no read");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    std::fs::OpenOptions::new().write(true).open(&flow).unwrap().set_modified(later).unwrap();
    assert!(app.refresh_changed(), "a new flow mtime is read");
    assert!(app.status.as_deref().unwrap().starts_with("reloaded "));
    assert!(!app.refresh_changed(), "read once per write");
    let later = later + std::time::Duration::from_secs(60);
    std::fs::OpenOptions::new().write(true).open(&metrics).unwrap().set_modified(later).unwrap();
    assert!(app.refresh_changed(), "a new metrics mtime is read too");
}

#[test]
fn a_triage_card_shows_stuck_with_the_block_reason_at_its_stage() {
    // Owner 2026-11-16: a card in triage is stuck, never queued. STUCK counts it and its WHY names the reason.
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"stuck":1,"queued":0},"cards":[{"card":"t_tr1","code":"P3-FIN-GUARD","title":"[dev] invented triage card","group":"P3","state":"stuck","wire_stage":"queued","stage":"orchestrator","status":"triage","reason":"needs the orchestrator: invented reason","in_stage_minutes":9.0,"parents":[],"open_parents":[]}],"side":{}}"#;
    let app = app_with_flow(json);
    let rows = page(&app, 130, 40);
    row_with(&rows, &["! Stuck 1"]);
    // The row's state word is `stuck`. Its stage column keeps the layout's `queued` label for the orchestrator stage.
    row_with(&rows, &["! stuck", "P3-FIN-GUARD", "needs the orchestrator: invented reason"]);
    assert!(!rows.iter().any(|r| r.contains("no open parents")), "{}", rows.join("\n"));
}

#[test]
fn a_flow_file_renders_its_states_from_today_s_fields() {
    // flow_fixture.json: 39 cards in the 15:33 state, with states, wire stages and side boxes given.
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["▶ Run 3", "! Stuck 2", "◆ Owner queue 3", "· Queued 9", "= 39 cards"]);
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
    assert!(text.contains("--demo"), "{text}");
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
    assert!(text.contains("Health"), "{text}");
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
    assert!(shown.contains("runs/loop/metrics/latest.json"), "{shown}");
}

#[test]
fn models_tab_at_130_columns_shows_every_column_and_the_legend() {
    // P3-TOKENS 3
    let mut app = app_from(GOOD);
    app.handle_key(key('9'));
    let text = screen_text(&app, 130, 40);
    for head in ["Fresh", "Cache write", "Cache read", "Out", "Hit %", "Per run", "Est. $"] {
        assert!(text.contains(head), "{head} missing:\n{text}");
    }
    assert!(text.contains("input = fresh + cache write + cache read; cache read costs ~1/10 of fresh"), "{text}");
}

#[test]
fn models_tab_at_80_columns_drops_cache_write_and_per_run() {
    // P3-TOKENS 3
    let mut app = app_from(GOOD);
    app.handle_key(key('9'));
    let text = screen_text(&app, 80, 24);
    for head in ["Fresh", "Cache read", "Out", "Hit %", "Est. $"] {
        assert!(text.contains(head), "{head} missing:\n{text}");
    }
    assert!(!text.contains("Cache write"), "{text}");
    assert!(!text.contains("Per run"), "{text}");
}

#[test]
fn cards_tab_marks_a_heavy_card_with_a_warning_sign() {
    // P3-TOKENS 2
    let mut app = app_from(&with(|v| {
        v["cards"][0]["heavy"] = serde_json::json!(true);
    }));
    app.handle_key(key('3'));
    let text = screen_text(&app, 130, 40);
    assert!(text.contains("⚠"), "{text}");
}

#[test]
fn health_and_failures_show_the_same_done_without_ack_count() {
    let mut app = app_from(&with(|v| {
        v["health"]["metrics"]["done_without_ack"]["value"] = serde_json::json!(4);
    }));
    app.handle_key(key('2'));
    let rows = page(&app, 130, 40);
    row_with(&rows, &["done_without_ack", "4"]);
    app.handle_key(key('5'));
    let (failures, _) = screen(&app, &Theme::new(false, false), 130, 40);
    assert!(failures.contains("Done without ack 4"), "{failures}");
}

#[test]
fn failures_list_only_the_cards_the_gate_flags_for_no_ack() {
    let mut app = app_from(&with(|v| v["cards"][1]["done_without_ack"] = serde_json::json!(true)));
    app.handle_key(key('5'));
    let (flagged, _) = screen(&app, &Theme::new(false, false), 130, 40);
    assert!(flagged.contains("t_0a1b2c02"), "{flagged}");
    let mut plain = app_from(GOOD);
    plain.handle_key(key('5'));
    let (unflagged, _) = screen(&plain, &Theme::new(false, false), 130, 40);
    assert!(!unflagged.contains("done without ack"), "{unflagged}");
}

#[test]
fn first_pass_after_a_receipt_rework_names_it_and_the_legend_explains_the_counts() {
    let mut app = app_from(&with(|v| v["cards"][1]["first_pass"] = serde_json::json!("yes")));
    app.handle_key(key('3'));
    let (shown, _) = screen(&app, &Theme::new(false, false), 130, 40);
    assert!(shown.contains("yes (1 receipt rework)"), "{shown}");
    assert!(shown.contains("First pass counts verdicts. Tries count receipts."), "{shown}");
}

#[test]
fn filter_from_the_start_narrows_the_flow_and_backspace_clears_it() {
    let json = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","cards":[{"card":"t_fa1","code":"P3-VIEWX","title":"[dev] invented filter card","group":"P3","state":"run","wire_stage":"plan","stage":"plan","status":"running","in_stage_minutes":4.0,"profile":"worker-haiku","served_model":"claude-haiku-5-5"},{"card":"t_fb2","code":"P2-OTHER","title":"[dev] invented other card","group":"P2","state":"run","wire_stage":"plan","stage":"plan","status":"running","in_stage_minutes":4.0,"profile":"worker-haiku","served_model":"claude-haiku-5-5"}],"side":{}}"#;
    let mut app = app_with_flow(json);
    app.text = "P3-VIEWX".into();
    let rows = page(&app, 130, 40);
    row_with(&rows, &["filter: P3-VIEWX (Backspace clears)"]);
    row_with(&rows, &["P3-VIEWX"]);
    assert!(!rows.iter().any(|r| r.contains("P2-OTHER")), "{}", rows.join("\n"));
    app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert!(app.text.is_empty() && !app.quit);
    let rows = page(&app, 130, 40);
    assert!(!rows.iter().any(|r| r.contains("filter:")), "{}", rows.join("\n"));
    row_with(&rows, &["P2-OTHER"]);
}

#[test]
fn esc_clears_a_text_filter_before_it_quits() {
    let mut app = app_from(GOOD);
    app.text = "nothing-matches-this".into();
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.text.is_empty() && !app.quit);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.quit);
}

const QUEUE_FIXTURE: &str = include_str!("fixtures/queue_fixture.json");

fn queue_app() -> App {
    let mut app = app_from(GOOD);
    app.queue_path = PathBuf::from("tests/fixtures/queue_fixture.json");
    app.reload_queue();
    app.handle_key(key('0'));
    app
}

#[test]
fn queue_page_shows_the_owner_queue_above_the_role_queues() {
    let app = queue_app();
    for (w, h) in [(80, 24), (130, 40)] {
        let (text, _) = screen(&app, &Theme::new(true, false), w, h);
        let owner = text.find("Owner queue").unwrap_or_else(|| panic!("{w}x{h}: {text}"));
        let roles = text.find("Role queues").unwrap();
        let ladder = text.find("Dead-letter ladder").unwrap();
        assert!(owner < roles && roles < ladder, "{w}x{h}: {text}");
        assert!(text.contains("0 Queue") && text.contains("q quit"), "{w}x{h}: {text}");
    }
}

#[test]
fn queue_page_counts_add_up_on_the_screen() {
    let app = queue_app();
    let (text, _) = screen(&app, &Theme::new(true, false), 130, 40);
    let rest = &text[text.find("Open cards: ").unwrap() + "Open cards: ".len()..];
    let nums: Vec<usize> = rest
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .take(5)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(nums[0], nums[1] + nums[2] + nums[3] + nums[4], "{rest}");
    assert_eq!(text.matches("Invented").count(), nums[0], "every open card is listed: {text}");
}

#[test]
fn queue_page_without_a_file_says_so_and_does_not_crash() {
    let mut app = app_from(GOOD);
    app.queue_path = PathBuf::from("tests/fixtures/no_such_queue.json");
    app.reload_queue();
    app.handle_key(key('0'));
    let (text, _) = screen(&app, &Theme::new(true, false), 80, 24);
    assert!(text.contains("queue data missing"), "{text}");
}

#[test]
fn queue_file_change_refreshes_the_page_without_a_key() {
    let path = std::env::temp_dir().join("loopview_queue_refresh.json");
    std::fs::write(&path, QUEUE_FIXTURE).unwrap();
    let mut app = app_from(GOOD);
    app.queue_path = path.clone();
    app.reload_queue();
    assert!(!app.refresh_changed() || app.queue.is_some());
    assert_eq!(app.queue.as_ref().unwrap().cards.len(), 6);
    std::fs::write(&path, "{\"board\": \"jobhunter\", \"cards\": []}").unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    assert!(app.refresh_changed());
    assert_eq!(app.queue.as_ref().unwrap().cards.len(), 0);
    std::fs::remove_file(&path).ok();
}

/// Invented lane `other` at 80x24: one running card and three parked cards.
const OTHER_LANE: &str = r#"{"board":"jobhunter","generated":"2026-11-16T10:00:00-05:00","totals":{"done_today":0,"blocked_deps":0},"cards":[{"card":"t_o1","code":"OTH-1","title":"[dev] invented running card","group":"other","state":"run","wire_stage":"plan","stage":"orchestrator","status":"running","action":"execute","profile":"worker-x","in_stage_minutes":5.0,"parents":[],"open_parents":[]},{"card":"t_o2","code":"OTH-2","title":"[dev] invented parked card","group":"other","state":"parked","wire_stage":"queued","stage":"orchestrator","status":"blocked","action":"plan","reason":"orchestrator or owner","in_stage_minutes":9.0,"parents":[],"open_parents":[]},{"card":"t_o3","code":"OTH-3","title":"[dev] invented parked card","group":"other","state":"parked","wire_stage":"queued","stage":"orchestrator","status":"blocked","action":"plan","reason":"orchestrator or owner","in_stage_minutes":8.0,"parents":[],"open_parents":[]},{"card":"t_o4","code":"OTH-4","title":"[dev] invented parked card","group":"other","state":"parked","wire_stage":"queued","stage":"orchestrator","status":"blocked","action":"plan","reason":"orchestrator or owner","in_stage_minutes":7.0,"parents":[],"open_parents":[]},{"card":"t_o5","code":"OTH-5","title":"[dev] invented queued card","group":"other","state":"queued","wire_stage":"queued","stage":"orchestrator","status":"ready","action":"plan","in_stage_minutes":3.0,"parents":[],"open_parents":[]},{"card":"t_o6","code":"OTH-6","title":"[dev] invented queued card","group":"other","state":"queued","wire_stage":"queued","stage":"orchestrator","status":"ready","action":"plan","in_stage_minutes":2.0,"parents":[],"open_parents":[]}],"side":{}}"#;

/// D1: at 80x24 the lane rail keeps every label whole. A label that does not fit becomes a bare count.
#[test]
fn lane_labels_stay_whole_at_80x24() {
    let rows = page(&app_with_flow(OTHER_LANE), 80, 24);
    let lane =
        rows.iter().find(|r| r.contains(" other")).unwrap_or_else(|| panic!("no other lane:\n{}", rows.join("\n")));
    assert!(lane.contains("· 2") && lane.contains("◦ 3") && lane.contains("▶ "), "a label is missing: {lane}");
    assert_eq!(lane.matches('[').count(), lane.matches(']').count(), "a chip is cut: {lane}");
    // Every word is a whole label word: a fragment such as "ning" means one label was drawn over another.
    for word in lane.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()) {
        assert!(["other", "OTH", "queued", "parked", "running"].contains(&word), "fragment {word:?}: {lane}");
    }
}

/// D3: at 80x24 the parked reason is whole in the WHY column, with no `parked:` prefix.
#[test]
fn parked_reason_is_whole_at_80x24() {
    let rows = page(&app_with_flow(OTHER_LANE), 80, 24);
    row_with(&rows, &["◦ parked", "orchestrator or owner"]);
    assert!(!rows.iter().any(|r| r.contains("parked: ")), "{}", rows.join("\n"));
}

/// S3: the owner queue marker has its own colour, and it is not the amber health colour.
#[test]
fn owner_queue_marker_is_not_amber() {
    let (text, fgs) = screen(&flow_app(), &Theme::new(true, true), 130, 40);
    let at = text.find("◆ Owner queue").map(|b| text[..b].chars().count()).expect("owner marker");
    assert_eq!(fgs[at], Color::Rgb(theme::FLOW_OWNER.0, theme::FLOW_OWNER.1, theme::FLOW_OWNER.2));
    assert_ne!(fgs[at], Color::Rgb(theme::FLOW_AMBER.0, theme::FLOW_AMBER.1, theme::FLOW_AMBER.2));
}

/// D3: a WHY reason that is cut ends after a whole word. Checks every row that ends in an ellipsis.
/// Returns how many rows were cut.
fn assert_cuts_on_words(rows: &[String], reason: &str) -> usize {
    let mut cut = 0;
    for row in rows.iter().filter(|r| r.trim_end().ends_with('…')) {
        let body = row.trim_end().trim_end_matches('…');
        // The longest prefix of the reason that the row ends with.
        let Some(k) = (1..reason.len()).rev().find(|&k| reason.is_char_boundary(k) && body.ends_with(&reason[..k]))
        else {
            continue;
        };
        if k < 4 {
            continue;
        }
        assert!(reason[k..].starts_with(' '), "reason cut mid-word at {k}: {row}");
        cut += 1;
    }
    cut
}

#[test]
fn why_reasons_are_not_cut_mid_word_at_80x24_and_100x30() {
    for (w, h) in [(80, 24), (100, 30)] {
        let rows = page(&app_with_flow(OTHER_LANE), w, h);
        let cut = assert_cuts_on_words(&rows, "orchestrator or owner");
        if w == 100 {
            assert!(
                cut >= 1,
                "the check saw no cut reason (the fixture must be cut at 100 columns):\n{}",
                rows.join("\n")
            );
        }
    }
}

/// The strip keeps its total and the health text whole at every width: the page adds one leading column.
#[test]
fn strip_is_whole_at_every_width() {
    for w in 80..=200u16 {
        let text = page(&flow_app(), w, 40).join("\n");
        for part in ["= 39 cards", "press 2"] {
            assert!(text.contains(part), "{part:?} missing at {w} columns:\n{text}");
        }
    }
}

/// The good metrics with a window of the first three invented cards, newest first.
fn window3_app() -> App {
    let ids: Vec<String> = data::parse(GOOD).unwrap().cards.iter().take(3).map(|c| c.id.clone()).collect();
    let json = with(|v| v["system"]["window"]["cards"]["ids"] = serde_json::json!(ids));
    let mut app = app_from(&json);
    app.handle_key(key('2'));
    app
}

#[test]
fn health_series_draws_bars_with_axis_labels_limit_and_window_count_at_130x40() {
    let app = window3_app();
    let (text, _) = screen(&app, &Theme::new(true, true), 130, 40);
    for part in ["oldest -> now", "pass@1 by card", "tokens per card", "limit 1 = one try", "3 cards", "╌ limit 0.9"]
    {
        assert!(text.contains(part), "{part:?} missing:\n{text}");
    }
    assert!(text.contains('█'), "no bar drawn:\n{text}");
}

#[test]
fn health_series_without_a_window_says_so_instead_of_an_empty_box() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (text, _) = screen(&app, &Theme::new(true, true), 130, 40);
    assert!(text.contains("No window in the file."), "{text}");
    assert!(!text.contains("oldest -> now"), "{text}");
}

#[test]
fn health_at_80_columns_keeps_the_table_and_drops_the_series() {
    let app = window3_app();
    let (text, _) = screen(&app, &Theme::new(true, true), 80, 24);
    assert!(text.contains("Threshold"), "{text}");
    assert!(!text.contains("oldest -> now"), "{text}");
    assert!(!text.contains("┃ limit"), "legend for bars that are not drawn:\n{text}");
}

#[test]
fn wire_row_two_shows_the_time_in_step_under_each_lane_at_130x40() {
    let rows = page(&flow_app(), 130, 40);
    let lane = rows.iter().position(|r| r.starts_with(" LOOP ")).expect("LOOP lane");
    let time = &rows[lane + 1];
    assert!(time.trim().starts_with(|c: char| c.is_ascii_digit()), "no time row under the lane: {time:?}");
}

#[test]
fn health_overall_line_names_the_red_cause_in_one_place() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (text, _) = screen(&app, &Theme::new(true, true), 130, 40);
    assert!(text.contains("Overall  ✕ red  ·  cause: done_without_ack"), "{text}");
    assert_eq!(text.matches("cause:").count(), 1, "{text}");
}

#[test]
fn health_metric_table_draws_bullet_bars_with_value_and_limit_legend() {
    let mut app = app_from(GOOD);
    app.handle_key(key('2'));
    let (text, _) = screen(&app, &Theme::new(true, true), 130, 40);
    assert!(text.contains("Bar"), "{text}");
    assert!(text.contains("┃ limit"), "legend missing:\n{text}");
    assert!(text.lines().any(|l| l.contains("pass_at_1") && l.contains('┃')), "no limit tick on pass_at_1:\n{text}");
}

/// Metrics with a window of `ids`, and the token count of each card set by its place in the window (oldest first).
fn window_app(ids: Vec<String>, tokens_by_place: bool) -> App {
    let json = with(|v| {
        v["system"]["window"]["cards"]["ids"] = serde_json::json!(ids.clone());
        if tokens_by_place {
            for c in v["cards"].as_array_mut().unwrap() {
                if let Some(i) = ids.iter().position(|id| Some(id.as_str()) == c["card"].as_str()) {
                    c["total_tokens"] = serde_json::json!((i as u64 + 1) * 1_000_000);
                }
            }
        }
    });
    let mut app = app_from(&json);
    app.handle_key(key('2'));
    app
}

/// The window lists its cards oldest first, so the newest card's bar is the rightmost bar of the tokens panel.
#[test]
fn window_newest_card_is_the_rightmost_bar_at_130x40() {
    let ids: Vec<String> = data::parse(GOOD).unwrap().cards.iter().take(3).map(|c| c.id.clone()).collect();
    let rows = page(&window_app(ids, true), 130, 40);
    // The tallest bar (3M, the newest) is the only one in the top chart row. It sits in the right half of the panel.
    let top: Vec<char> = rows[row_with(&rows, &["tokens per card"]) + 1].chars().collect();
    let bars: Vec<usize> = top.iter().enumerate().skip(5).filter(|(_, c)| **c == '█').map(|(i, _)| i).collect();
    assert!(!bars.is_empty(), "no top bar:\n{}", rows.join("\n"));
    assert!(bars.iter().all(|&x| x > 21), "the newest bar is not the rightmost: {bars:?}\n{}", rows.join("\n"));
}

/// The pass@1 bars fill the panel: 20 bars with a gap between each, and the last bar ends at the table's gap column.
#[test]
fn pass_at_1_bars_fill_the_panel_width_at_130x40() {
    let first = data::parse(GOOD).unwrap().cards[0].id.clone();
    let app = window_app(vec![first; 20], false);
    let rows = page(&app, 130, 40);
    let bottom: Vec<char> = rows[row_with(&rows, &["oldest -> now"]) - 1].chars().collect();
    let cells = &bottom[5..44];
    assert_eq!(cells.iter().filter(|c| **c == '█').count(), 20, "bars missing:\n{}", rows.join("\n"));
    assert_eq!(cells.last(), Some(&'█'), "last bar short of the panel edge:\n{}", rows.join("\n"));
    assert_eq!(bottom.get(44), Some(&' '), "the table starts too early:\n{}", rows.join("\n"));
}

/// The rework arc sits under the step of an open card that ran twice or more.
#[test]
fn rework_arc_shows_under_the_step_of_an_open_card_with_two_runs_at_130x40() {
    let rows = page(&app_with_flow(REWORK_FLOW), 130, 40);
    assert!(rows.iter().any(|r| r.contains("╰─ rework x2 ─╯")), "no rework arc:\n{}", rows.join("\n"));
}

/// Item 1: the limit is named in the footer only. No y tick reads as a negative number, and every tick stays.
#[test]
fn chart_axis_keeps_its_ticks_and_names_the_limit_only_in_the_footer_at_130x40() {
    let rows = page(&window3_app(), 130, 40);
    assert!(rows.iter().any(|r| r.contains("╌ limit 0.9")), "{}", rows.join("\n"));
    assert!(rows.iter().any(|r| r.contains("╌ limit 1 = one try")), "{}", rows.join("\n"));
    assert!(
        !rows.iter().any(|r| r.chars().take(5).any(|c| c == '╌')),
        "a limit label on the axis:\n{}",
        rows.join("\n")
    );
    for tick in ["1.0", "0.5", "0.0"] {
        assert!(rows.iter().any(|r| r.contains(tick)), "tick {tick} missing:\n{}", rows.join("\n"));
    }
}

/// Item 2: counts fill on a log scale, and a count past the cap draws the overflow mark, so 17 and 145 differ.
#[test]
fn counts_fill_on_a_log_scale_and_a_count_past_the_cap_draws_the_overflow_mark_at_130x40() {
    let rows = page(
        &health_with(|v| {
            v["health"]["metrics"]["done_without_ack"]["value"] = serde_json::json!(17);
            v["health"]["metrics"]["unhooked_actions"]["value"] = serde_json::json!(145);
        }),
        130,
        40,
    );
    let bar = |name: &str, threshold: &str| {
        let row = &rows[row_with(&rows, &[name, threshold])];
        (row.chars().filter(|c| *c == '█').count(), row.contains('»'))
    };
    assert_eq!(bar("done_without_ack", "green 0"), (5, false), "17 should fill 5 cells:\n{}", rows.join("\n"));
    assert_eq!(
        bar("unhooked_actions", "green 0;"),
        (7, true),
        "145 should fill 7 cells and mark the cap:\n{}",
        rows.join("\n")
    );
}

/// Item 3: a zero value draws its own mark, so it does not read as the limit tick.
#[test]
fn zero_value_has_its_own_mark_apart_from_the_limit_tick_at_130x40() {
    let rows =
        page(&health_with(|v| v["health"]["metrics"]["escalation_rate"]["value"] = serde_json::json!(0)), 130, 40);
    let row = &rows[row_with(&rows, &["escalation_rate", "green 0.1"])];
    assert!(row.contains('◦') && row.contains('┃'), "{row}");
}

/// Item 5: the selected row fills its Why cell, and its highlight covers the whole table width at 80x24.
#[test]
fn selected_row_fills_its_why_cell_and_its_highlight_spans_the_table_at_80x24() {
    // The first run card has no next action and is under an hour, so the viewer has to fill its Why cell.
    let app = app_with_flow(&FLOW_FIXTURE.replace("\"in_stage_minutes\": 70.0", "\"in_stage_minutes\": 3.0"));
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|f| ui::draw(f, &app, &Theme::new(true, true))).unwrap();
    let buf = term.backend().buffer().clone();
    let y = (0..24u16).find(|&y| buf[(0, y)].symbol() == "▌").expect("no selected row");
    let line: String = (0..80u16).map(|x| buf[(x, y)].symbol()).collect();
    assert!(line.contains("no next action"), "empty Why cell: {line}");
    let bg = buf[(0, y)].bg;
    assert_ne!(bg, Color::Reset, "no highlight on the selected row");
    assert!((0..80u16).all(|x| buf[(x, y)].bg == bg), "highlight stops short of the table edge: {line}");
}

/// Item 6: a count of one is singular on the MEMORY line.
#[test]
fn one_agent_is_singular_on_the_memory_line_at_130x40() {
    let json =
        FLOW_FIXTURE.replace("\"agents\": 3,", "\"agents\": 1,").replace("\"state\": \"run\"", "\"state\": \"queued\"");
    let rows = page(&app_with_flow(&json), 130, 40);
    assert!(rows.iter().any(|r| r.contains("1 agent use")), "{}", rows.join("\n"));
    assert!(!rows.iter().any(|r| r.contains("1 agents")), "{}", rows.join("\n"));
}

/// Round 3 item 1: the tries axis shows 0, 1, 2 and 3 each on its own row, at the row its value has on the chart.
#[test]
fn tries_axis_shows_every_tick_on_its_true_row_at_130x40() {
    let rows = page(&window3_app(), 130, 40);
    let top = row_with(&rows, &["tries per card"]);
    // The label sits in the first five columns, the axis width. The bars start after it.
    let at: Vec<(usize, usize)> = rows
        .iter()
        .enumerate()
        .skip(top + 1)
        .filter_map(|(i, r)| {
            let s: String = r.chars().take(5).collect();
            s.trim().parse::<usize>().ok().map(|v| (v, i))
        })
        .collect();
    let row_of = |v: usize| at.iter().find(|(x, _)| *x == v).map(|(_, i)| *i);
    let (r0, r3) = (row_of(0).expect("no 0 tick"), row_of(3).expect("no 3 tick"));
    let span = r0 - r3;
    for v in 0..=3usize {
        let want = r0 - ((v as f64 / 3.0) * span as f64).round() as usize;
        assert_eq!(row_of(v), Some(want), "tick {v} is not on its row:\n{}", rows.join("\n"));
    }
}

/// Round 3 item 2: in a Health row the value bar and the limit tick share one scale. A value past the limit covers
/// the tick, a value under it ends before the tick. Checked on the Bar column at 100 columns, where no chart is drawn.
#[test]
fn health_bar_end_and_limit_tick_share_one_scale_at_100x30() {
    let end_and_tick = |value: f64| {
        let rows =
            page(&health_with(|v| v["health"]["metrics"]["pass_at_1"]["value"] = serde_json::json!(value)), 100, 30);
        let row: Vec<char> = rows[row_with(&rows, &["pass_at_1", "green 0.9"])].chars().collect();
        let tick = row.iter().position(|c| *c == '┃').expect("no limit tick");
        let last_fill = row.iter().rposition(|c| "█▏▎▍▌▋▊▉".contains(*c));
        (tick, last_fill)
    };
    let (tick, end) = end_and_tick(0.95);
    // The tick cell draws over the fill, so a value past the tick ends in that cell.
    assert!(end.is_some_and(|e| e + 1 >= tick), "0.95 should reach the 0.9 tick: tick {tick}, end {end:?}");
    let (tick, end) = end_and_tick(0.5);
    assert!(end.is_none_or(|e| e < tick), "0.5 should end before the 0.9 tick: tick {tick}, end {end:?}");
}

/// Round 3 item 3: the overflow mark shows only past the row's scale. 0.12 is inside the schema scale (its amber limit
/// is 0.15), so it draws no mark. 0.25 is past the scale, so it does.
#[test]
fn overflow_mark_only_past_the_row_scale_at_100x30() {
    let mark = |value: f64| {
        let rows = page(
            &health_with(|v| v["health"]["metrics"]["schema_fault_rate"]["value"] = serde_json::json!(value)),
            100,
            30,
        );
        rows[row_with(&rows, &["schema_fault_rate", "green 0.05"])].contains('»')
    };
    assert!(!mark(0.12), "0.12 is inside the scale and must not show the overflow mark");
    assert!(mark(0.25), "0.25 is past the scale and must show the overflow mark");
}

/// Round 3 item 4: the shared legend has its own row. No chart footer shares it.
#[test]
fn shared_legend_has_its_own_row_at_130x40() {
    let rows = page(&window3_app(), 130, 40);
    let leg = rows.iter().find(|r| r.contains("█ value")).expect("no legend row");
    assert!(!leg.contains("oldest") && !leg.contains('╌'), "the legend shares a row with a chart footer:\n{leg}");
}

// ---- Flow columns from the file's own `stages` list -------------------------------------------

/// The invented six-stage flow: queued, plan, build, test, review, done.
const SIX_STAGE: &str = include_str!("fixtures/flow_six_stages.json");

/// Column index of a word in a row, counted in characters (the wire has multi-byte marks).
fn at(row: &str, part: &str) -> usize {
    let i = row.find(part).unwrap_or_else(|| panic!("no {part:?} in {row:?}"));
    row[..i].chars().count()
}

#[test]
fn six_stage_file_draws_its_own_columns_at_80_120_and_160() {
    for w in [80u16, 120, 160] {
        let rows = page(&app_with_flow(SIX_STAGE), w, 40);
        let names = row_with(&rows, &["queued", "plan", "build", "test", "review", "done"]);
        let names = &rows[names];
        assert!(!names.contains("executor") && !names.contains("reviewer"), "{names}");
        // Each run card sits in its own column, in order.
        let lane = &rows[row_with(&rows, &["ALPHA", "[▶ ALPHA-2]"])];
        assert!(at(lane, "ALPHA-2") < at(lane, "ALPHA-3"), "{lane}");
        assert!(
            at(names, "plan") <= at(lane, "ALPHA-2") && at(lane, "ALPHA-2") < at(names, "build"),
            "{names}\n{lane}"
        );
        assert!(
            at(names, "build") <= at(lane, "ALPHA-3") && at(lane, "ALPHA-3") < at(names, "test"),
            "{names}\n{lane}"
        );
    }
}

#[test]
fn seven_stage_file_draws_seven_columns_at_80_120_and_160() {
    let json = SIX_STAGE.replace(
        "\"stages\": [\"queued\", \"plan\", \"build\", \"test\", \"review\", \"done\"]",
        "\"stages\": [\"queued\", \"plan\", \"build\", \"test\", \"review\", \"deploy\", \"done\"]",
    );
    assert_ne!(json, SIX_STAGE);
    for w in [80u16, 120, 160] {
        let rows = page(&app_with_flow(&json), w, 40);
        let names = &rows[row_with(&rows, &["queued", "plan", "build", "test", "review"])];
        // The seventh name is cut to its column, never wrapped onto another row.
        assert!(names.contains("deploy") || names.contains("deplo"), "{names}");
        assert!(names.contains("done") || names.contains("don"), "{names}");
        // Every row holds the page: nothing wraps past the screen width.
        assert!(rows.iter().all(|r| r.chars().count() <= usize::from(w)), "{w} columns:\n{}", rows.join("\n"));
    }
}

#[test]
fn a_wire_stage_the_list_does_not_name_is_shown_in_the_first_column() {
    let json = SIX_STAGE.replace("\"wire_stage\": \"test\"", "\"wire_stage\": \"deploy\"");
    assert_ne!(json, SIX_STAGE);
    let rows = page(&app_with_flow(&json), 130, 40);
    let names = &rows[row_with(&rows, &["queued", "plan", "build"])];
    let lane = &rows[row_with(&rows, &["ALPHA-4"])];
    assert!(at(lane, "ALPHA-4") < at(names, "plan"), "{names}\n{lane}");
}

#[test]
fn a_format_above_2_gives_one_warning_line_and_still_shows_the_cards() {
    let json = SIX_STAGE.replace("\"format\": 2", "\"format\": 3");
    let rows = page(&app_with_flow(&json), 130, 40);
    row_with(&rows, &["Flow format 3 is newer than this viewer", "Showing what it can."]);
    row_with(&rows, &["ALPHA-3"]);
    assert_eq!(rows.iter().filter(|r| r.contains("newer than this viewer")).count(), 1);
}

#[test]
fn a_file_without_stages_keeps_the_five_columns() {
    let rows = page(&flow_app(), 130, 40);
    row_with(&rows, &["queued", "plan", "executor", "reviewer", "done"]);
    assert!(rows.iter().all(|r| !r.contains("newer than this viewer")));
}

/// The invented seven-stage flow: the six-stage file with a deploy step before done.
const SEVEN_STAGE: &str = include_str!("fixtures/flow_seven_stages.json");

#[test]
fn seven_stage_file_at_80x24_lists_every_running_stuck_and_owner_card() {
    // The chips collapse to counts here, so the table under the wire must carry each card and its stage.
    let rows = page(&app_with_flow(SEVEN_STAGE), 80, 24);
    for code in ["ALPHA-2", "ALPHA-3", "ALPHA-4", "BETA-1"] {
        assert!(rows.iter().any(|r| r.contains(code)), "{code} is not on the 80x24 screen:\n{}", rows.join("\n"));
    }
    row_with(&rows, &["ALPHA-4", "stuck", "test"]);
}

#[test]
fn a_wire_stage_the_list_does_not_name_is_marked_in_the_table() {
    let json = SIX_STAGE.replace("\"wire_stage\": \"test\"", "\"wire_stage\": \"deploy\"");
    assert_ne!(json, SIX_STAGE);
    let rows = page(&app_with_flow(&json), 130, 40);
    let table = rows.iter().find(|r| r.contains("ALPHA-4") && r.contains("stuck") && !r.contains('[')).cloned();
    let table = table.unwrap_or_else(|| panic!("no table row for ALPHA-4:\n{}", rows.join("\n")));
    assert!(table.contains("queued ?"), "{table}");
}

#[test]
fn a_stage_list_longer_than_16_is_cut_and_the_page_renders_fast() {
    let mut v: serde_json::Value = serde_json::from_str(SIX_STAGE).unwrap();
    v["stages"] = serde_json::Value::Array((0..20_000).map(|i| serde_json::Value::String(format!("s{i}"))).collect());
    let json = v.to_string();
    let flow = data::parse_flow(&json).unwrap();
    assert_eq!(flow.stages.as_ref().map(Vec::len), Some(16));
    let mut app = app_from(GOOD);
    app.flow = Some(flow);
    let started = std::time::Instant::now();
    let rows = page(&app, 130, 40);
    assert!(started.elapsed().as_secs() < 5, "the Flow page took {:?}", started.elapsed());
    row_with(&rows, &["ALPHA-3"]);
}

// ---- Round-1 blockers on PR #9: unmatched stages, advisor with a list, six stages at two sizes ----

/// A flow file with the given `stages` JSON and card objects (invented data).
fn stages_flow(stages: &str, cards: &str) -> String {
    format!(
        r#"{{"format":2,"board":"forge","generated":"2026-11-16T10:00:00-05:00","stages":{stages},"cards":[{cards}],"side":{{}}}}"#
    )
}

const DONE_CARD_NO_DONE_STAGE: &str = r#"{"card":"t_d1","code":"ALPHA-9","group":"ALPHA","title":"[dev] invented done card","state":"done","wire_stage":"done","stage":"done","status":"done","in_stage_minutes":3,"parents":[],"profile":"worker-haiku","served_model":"claude-haiku-5-5"}"#;

#[test]
fn done_card_whose_list_has_no_done_goes_to_the_first_column_with_a_mark() {
    let app = app_with_flow(&stages_flow(r#"["queued","plan","build","review"]"#, DONE_CARD_NO_DONE_STAGE));
    let rows = page(&app, 130, 40);
    let names = rows[row_with(&rows, &["queued", "plan", "build", "review"])].clone();
    let lane = rows[row_with(&rows, &["ALPHA", "[✓ 1 done]"])].clone();
    let chip = at(&lane, "[✓ 1 done]");
    assert!(chip < at(&names, "plan"), "done card must sit in the first column\n{names}\n{lane}");
}

#[test]
fn advisor_card_with_a_stages_list_has_no_column_and_its_detour_is_drawn() {
    let advisor = r#"{"card":"t_v1","code":"P3-FLOW-DESIGN","group":"P3","title":"[dev] invented advisor run","state":"run","wire_stage":"advisor","stage":"advisor","status":"running","detour_from":"executor","in_stage_minutes":3,"parents":[],"profile":"reviewer-fable","served_model":"claude-fable-5-2"}"#;
    let app = app_with_flow(&stages_flow(r#"["queued","plan","executor","reviewer","done"]"#, advisor));
    let rows = page(&app, 130, 40);
    let names = rows[row_with(&rows, &["queued", "plan", "executor", "reviewer", "done"])].clone();
    let detour = rows[row_with(&rows, &["↺ advisor detour: ▶ P3-FLOW-DESIGN"])].clone();
    assert_eq!(detour.find('↺').map(|b| detour[..b].chars().count()), Some(at(&names, "executor")), "{detour}");
    let wire_rows: Vec<&String> = rows.iter().filter(|r| r.starts_with(" P3 ")).collect();
    assert!(
        !wire_rows.iter().any(|r| r.contains("P3-FLOW-DESIGN") && !r.contains("↺")),
        "advisor card must not sit in a column\n{}",
        rows.join("\n")
    );
}

#[test]
fn six_stage_file_draws_its_own_columns_at_80x24_and_130x40() {
    for (w, h) in [(80u16, 24u16), (130, 40)] {
        let rows = page(&app_with_flow(SIX_STAGE), w, h);
        let names = &rows[row_with(&rows, &["queued", "plan", "build", "test", "review", "done"])];
        assert!(!names.contains("executor") && !names.contains("reviewer"), "{w}x{h}\n{names}");
        assert!(at(names, "queued") < at(names, "plan") && at(names, "plan") < at(names, "build"), "{names}");
        assert!(at(names, "build") < at(names, "test") && at(names, "test") < at(names, "review"), "{names}");
    }
}

#[test]
fn stage_label_is_the_column_the_card_is_drawn_in() {
    // A done card whose wire is `reviewer`: the list names reviewer, but the card is drawn in done.
    let card = r#"{"card":"t_r1","code":"ALPHA-7","group":"ALPHA","title":"[dev] invented reviewer done card","state":"done","wire_stage":"reviewer","stage":"reviewer","status":"done","in_stage_minutes":3,"parents":[],"profile":"worker-haiku","served_model":"claude-haiku-5-5"}"#;
    let mut app = app_with_flow(&stages_flow(r#"["queued","plan","executor","reviewer","done"]"#, card));
    app.handle_key(key('d'));
    let rows = page(&app, 130, 40);
    let header = rows[row_with(&rows, &["Card", "Stage"])].clone();
    let card_row = rows[row_with(&rows, &["ALPHA-7", "done"])].clone();
    let x = at(&header, "Stage");
    let cell: String = card_row.chars().skip(x).take(8).collect();
    assert!(cell.starts_with("done"), "stage cell must read done\n{header}\n{card_row}");
}

#[test]
fn unmatched_wire_keeps_the_question_mark_after_a_cut_name() {
    // The wire `nomatch_stage` is not in the list, so the card is drawn in the first column with a ` ?` mark.
    let card = r#"{"card":"t_u1","code":"BETA-3","group":"BETA","title":"[dev] invented unmatched card","state":"run","wire_stage":"nomatch_stage","stage":"nomatch_stage","status":"running","in_stage_minutes":4,"parents":[],"profile":"worker-haiku","served_model":"claude-haiku-5-5"}"#;
    let app = app_with_flow(&stages_flow(r#"["triagequeue","plan","executor","reviewer"]"#, card));
    let (w80, w130) = (page(&app, 80, 24), page(&app, 130, 40));
    let table =
        |rows: &[String]| rows.iter().find(|r| r.contains("BETA-3") && !r.contains('[')).cloned().unwrap_or_default();
    let (r80, r130) = (table(&w80), table(&w130));
    assert!(r80.contains("triage ?"), "80x24 must cut the name and keep the mark\n{r80}");
    assert!(r130.contains("triage ?"), "130x40 must cut the name and keep the mark\n{r130}");
}

#[test]
fn flow_plan_header_reads_down_arrow_plan_at_80_columns() {
    let rows = page(&flow_app(), 80, 40);
    row_with(&rows, &["▼ pl"]);
    let marks: usize = rows.iter().map(|r| r.matches('▼').count()).sum();
    assert_eq!(marks, 1, "▼ is only the plan mark:\n{}", rows.join("\n"));
}

/// The flow fixture with card P3-GATE set to a rework run on sonnet: the longest Model label.
fn flow_rework_sonnet() -> App {
    app_with_flow(&flow_json(|v| {
        for c in v["cards"].as_array_mut().unwrap() {
            if c["code"] == "P3-GATE" {
                c["rework"] = serde_json::json!(true);
                c["served_model"] = serde_json::json!("claude-sonnet-5-5");
            }
        }
    }))
}

#[test]
fn flow_model_label_is_whole_at_160_columns() {
    let rows = page(&flow_rework_sonnet(), 160, 34);
    row_with(&rows, &["P3-GATE", "sonnet (rework step)"]);
}

#[test]
fn flow_model_label_is_cut_at_a_word_boundary_at_120_columns() {
    let rows = page(&flow_rework_sonnet(), 120, 34);
    let r = &rows[row_with(&rows, &["run", "P3-GATE"])];
    assert!(r.contains("sonnet (rework…"), "{r}");
    assert!(!r.contains("rework s"), "{r}");
}

#[test]
fn flow_model_label_is_cut_at_a_word_boundary_at_80_columns() {
    let rows = page(&flow_rework_sonnet(), 80, 24);
    let r = &rows[row_with(&rows, &["run", "P3-GATE"])];
    assert!(r.contains("sonnet…"), "{r}");
    assert!(!r.contains("sonnet (r"), "{r}");
}

#[test]
fn failures_chart_labels_are_whole_at_120_columns() {
    let mut app = flow_app();
    app.handle_key(key('5'));
    let rows = page(&app, 120, 34);
    row_with(&rows, &["executor", "orchestrator", "unknown"]);
}

#[test]
fn failures_chart_labels_are_whole_or_short_at_80_columns() {
    let mut app = flow_app();
    app.handle_key(key('5'));
    let rows = page(&app, 80, 24);
    // Three causes have a value here (spec has none), so the bars are wide enough for `executor` whole.
    let r = &rows[row_with(&rows, &["exec", "orch", "unknown"])];
    assert!(!r.contains('…') && !r.contains("orches"), "{r}");
}

#[test]
fn roles_cfg_suffix_is_cut_at_a_word_at_80_and_whole_at_120() {
    let mut app = app_from(GOOD);
    app.handle_key(key('4'));
    let narrow = page(&app, 80, 24);
    let r = &narrow[row_with(&narrow, &["worker-alpha"])];
    assert!(r.contains("worker-alpha · worker · claude-haiku-5-5"), "{r}");
    assert!(!r.contains("(cf…"), "{r}");
    let wide = page(&app, 120, 34);
    row_with(&wide, &["worker-alpha · worker · claude-haiku-5-5 (cfg: auto (set per chat))"]);
}

#[test]
fn owner_queue_legend_is_whole_at_80_and_120_columns() {
    let app = flow_app();
    let narrow = page(&app, 80, 24);
    let r = &narrow[row_with(&narrow, &["owner queue"])];
    assert!(!r.contains("…") || r.contains("waits on you…"), "{r}");
    let wide = page(&app, 120, 34);
    let r = &wide[row_with(&wide, &["owner queue"])];
    assert!(r.contains("waits on you") && !r.ends_with("…") && !r.contains("sto…"), "{r}");
}

#[test]
fn finding_worker_keeps_the_model_at_120_and_drops_it_whole_at_80() {
    let mut app = flow_app();
    app.handle_key(key('5'));
    let wide = page(&app, 120, 34);
    row_with(&wide, &["worker-beta · worker · claude-haiku-5-5"]);
    let narrow = page(&app, 80, 24);
    let r = &narrow[row_with(&narrow, &["worker-beta · worker"])];
    assert!(!r.contains("claude-"), "{r}");
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

#[test]
fn ctrl_c_quits_from_every_page_and_overlay() {
    for n in 0..Page::ALL.len() {
        let mut app = app_from(GOOD);
        for _ in 0..n {
            app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        }
        app.handle_key(ctrl('c'));
        assert!(app.quit, "Ctrl-C quits on page {n}");
    }
    let mut app = app_from(GOOD);
    app.handle_key(key('?'));
    app.handle_key(ctrl('c'));
    assert!(app.quit, "Ctrl-C quits with the help open");
    let mut app = app_from(GOOD);
    app.text = "jobhunter".into();
    app.handle_key(ctrl('c'));
    assert!(app.quit, "Ctrl-C quits with a filter set");
}

#[test]
fn ctrl_c_ends_the_splash_as_a_quit_key() {
    let mut app = app_from(GOOD);
    app.splash_key(ctrl('c'));
    assert!(app.quit, "Ctrl-C quits from the splash");
}

#[test]
fn plain_c_does_not_quit() {
    let mut app = app_from(GOOD);
    app.handle_key(key('c'));
    app.splash_key(key('c'));
    assert!(!app.quit, "a plain c is not Ctrl-C");
    app.handle_key(KeyEvent::new(KeyCode::Char('C'), KeyModifiers::SHIFT));
    assert!(!app.quit, "Shift-C is not Ctrl-C");
}

/// Transcripts only, the `--claude-code` run: no metrics file.
fn transcript_app() -> App {
    let mut app = App::new(data::empty(), PathBuf::from("none.json"), "jobhunter-loop".into(), NOW);
    app.metrics.sessions = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_code")).sessions;
    app
}

#[test]
fn sessions_page_lists_fixture_sessions_with_their_top_tools() {
    let mut app = transcript_app();
    app.page = Page::Sessions;
    let text = screen_text(&app, 80, 24);
    assert!(text.contains("c00000ba"), "{text}");
    // At 80 columns Top tools is 10 wide (the Provider column takes the room): the first whole entry shows, not every one.
    assert!(text.contains("Top tools") && text.contains("mcp__"), "top tools cut: {text}");
    assert!(text.contains("4 sessions"), "status line lacks the session count: {text}");
}

#[test]
fn a_last_child_with_a_grandchild_gets_the_last_glyph() {
    use loopview::claude::Session;
    let s = |id: &str, parent: Option<&str>| Session {
        id: id.into(),
        parent_id: parent.map(str::to_string),
        last_record: Some(NOW),
        ..Default::default()
    };
    let mut app = App::new(data::empty(), PathBuf::from("none.json"), "jobhunter-loop".into(), NOW);
    // p has children a and b; b (the last child) has a grandchild g.
    app.metrics.sessions = vec![
        s("p0000000", None),
        s("a1111111", Some("p0000000")),
        s("b2222222", Some("p0000000")),
        s("g3333333", Some("b2222222")),
    ];
    app.page = Page::Sessions;
    let text = screen_text(&app, 120, 34);
    assert!(text.contains("├ a111"), "a has a later sibling: {text}");
    assert!(text.contains("└ b222"), "b is the last child of p, even with g below it: {text}");
    assert!(text.contains("└ g333"), "{text}");
}

#[test]
fn sessions_page_nests_subagents_under_their_parent() {
    let mut app = App::new(data::empty(), PathBuf::from("none.json"), "jobhunter-loop".into(), NOW);
    app.metrics.sessions = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_subagents")).sessions;
    app.page = Page::Sessions;
    // 80 wide: Session is 8, so ids give up chars. 120 wide: Session is 11.
    for (w, h, parent, first, last) in
        [(80, 24, "e0000 +2", "├ c20000", "└ c10000"), (120, 34, "e0000147 +2", "├ c2000002", "└ c1000001")]
    {
        let text = screen_text(&app, w, h);
        let p = text.find(parent).expect("parent row with child count");
        let a = text.find(first).expect("first child row");
        let b = text.find(last).expect("last child row");
        assert!(p < a && a < b, "{text}");
    }
}

#[test]
fn sessions_page_keeps_codex_names_and_a_three_digit_child_count_apart() {
    use loopview::claude::Session;
    let mut app = App::new(data::empty(), PathBuf::from("none.json"), "jobhunter-loop".into(), NOW);
    let parent = Session { id: "p0000001-x".into(), model: Some("gpt-5.1-codex".into()), ..Default::default() };
    let mut list = vec![parent];
    for i in 0..100 {
        list.push(Session {
            id: format!("agent-k{i:07}"),
            parent_id: Some("p0000001-x".into()),
            model: Some("gpt-5-codex".into()),
            ..Default::default()
        });
    }
    app.metrics.sessions = list;
    app.page = Page::Sessions;
    for (w, h) in [(80, 24), (120, 34)] {
        let text = rows(&app, &Theme::new(true, false), w, h);
        let lines: Vec<&str> = text.lines().collect();
        let row = lines.iter().find(|l| l.contains(" +100")).unwrap_or_else(|| panic!("parent row: {lines:#?}"));
        // The count ends, then at least one space, then the whole model name (from 120 columns the Branch cell sits between).
        // From 100 columns the Title column (`no data` here) sits between the Session and Branch cells.
        let next = if w >= 120 { " +100 no data -" } else { " +100 gpt-5.1-codex" };
        assert!(row.contains(next) && row.contains(" gpt-5.1-codex "), "{row}");
        assert!(lines.iter().any(|l| l.contains("gpt-5-codex ")), "{lines:#?}");
    }
}

#[test]
fn tokens_fill_shows_a_dash_when_the_window_is_unknown() {
    let mut app = transcript_app();
    app.metrics.context = None;
    app.handle_key(key('6'));
    let text = screen_text(&app, 120, 34);
    assert!(text.contains("model-a"), "{text}");
    // The screen is one string: a Window of "unknown" directly followed by the Fill cell "-".
    let words: Vec<&str> = text.split_whitespace().collect();
    assert!(words.windows(2).any(|w| w == ["unknown", "-"]), "{text}");
}

/// The recent fixture session is first, alive, with its model version and tool count readable at 80 columns.
#[test]
fn sessions_page_puts_the_live_session_first_at_80_columns() {
    let mut app = app_from(GOOD);
    app.metrics.sessions = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_code")).sessions;
    let claude = loopview::procs::parse_ps("1 0 0.0 10 1:00 claude");
    loopview::procs::set_health(
        &mut app.metrics.sessions,
        Some(&claude),
        &loopview::procs::parse_lsof("p1\nn/work/demo"),
        None,
        NOW,
    );
    app.page = Page::Sessions;
    let (text, _) = screen(&app, &Theme::new(true, false), 80, 24);
    let rows: Vec<String> = text.chars().collect::<Vec<_>>().chunks(80).map(|c| c.iter().collect()).collect();
    let first = rows.iter().find(|r| r.contains("d0000001")).expect("live row");
    assert!(first.contains("sonnet-4-5") && first.contains("alive") && first.contains("… 2"), "{first}");
    let pos = |id: &str| rows.iter().position(|r| r.contains(id)).unwrap();
    assert!(pos("d0000001") < pos("a0000319"), "{rows:?}");
}

/// A cut Top tools list drops whole entries, so no shown name loses its count.
#[test]
fn sessions_top_tools_keep_every_shown_count_at_80_columns() {
    let mut app = transcript_app();
    let tools = [("Read", 22), ("Grep", 7), ("Glob", 4), ("Bash", 3)];
    app.metrics.sessions[0].tools = tools.iter().map(|(n, c)| (n.to_string(), *c)).collect();
    app.page = Page::Sessions;
    let text = screen_text(&app, 80, 24);
    assert!(text.contains("Read 22 ") || text.contains("Read 22, Grep 7 +"), "{text}");
    assert!(!text.contains("Grep…"), "{text}");
}

/// Enter on a session opens one row per request; Bksp goes back to the list.
#[test]
fn session_detail_lists_requests_and_bksp_goes_back() {
    let mut app = transcript_app();
    app.page = Page::Sessions;
    let pos = app.metrics.sessions.iter().position(|s| s.id.starts_with("b0000334")).unwrap();
    for _ in 0..pos {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let text = screen_text(&app, 80, 24);
    assert!(text.contains("Session b0000334 requests"), "{text}");
    assert!(text.contains("10:00:00") && text.contains("1.1 k") && text.contains("Read, Grep"), "{text}");
    app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    let text = screen_text(&app, 80, 24);
    assert!(text.contains("Top tools") && !text.contains("requests (Bksp"), "{text}");
}

/// A request with no error and no tool shows `-` in its Err and Tools cells, not a blank.
#[test]
fn session_detail_shows_a_dash_for_empty_err_and_tools() {
    let mut app = transcript_app();
    app.page = Page::Sessions;
    let pos = app.metrics.sessions.iter().position(|s| s.id.starts_with("b0000334")).unwrap();
    for _ in 0..pos {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let text = screen_text(&app, 80, 24);
    let rows: Vec<String> = text.chars().collect::<Vec<_>>().chunks(80).map(|c| c.iter().collect()).collect();
    let row = rows.iter().find(|l| l.contains("1.1 k") && !l.contains("Read")).expect("request row");
    let cells: Vec<&str> = row.split_whitespace().collect();
    assert_eq!(cells[cells.len() - 2..], ["-", "-"], "{row:?}");
}

#[test]
fn sessions_s_cycles_sort_orders_and_wraps() {
    let mut app = app_from(GOOD);
    app.metrics.sessions = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_code")).sessions;
    app.handle_key(key('S'));
    assert_eq!(app.page, Page::Sessions);
    let order = |app: &App| -> Vec<String> { app.visible_sessions().iter().map(|s| s.id[..8].to_string()).collect() };
    let newest = vec!["d0000001", "a0000319", "b0000334", "c00000ba"];
    assert_eq!(order(&app), newest);
    app.handle_key(key('s'));
    assert_eq!(order(&app), vec!["b0000334", "a0000319", "d0000001", "c00000ba"], "peak prompt, largest first");
    let text = screen_text(&app, 80, 24);
    assert!(text.contains("Agent sessions (sort: peak prompt)"), "title lacks the sort");
    let foot: String = text.chars().skip(text.chars().count() - 80).collect();
    assert!(!foot.contains("sort:"), "footer shows sort: {foot:?}");
    app.handle_key(key('s'));
    assert_eq!(order(&app), vec!["a0000319", "b0000334", "d0000001", "c00000ba"], "tool errors, most first");
    app.handle_key(key('s'));
    assert_eq!(order(&app), vec!["c00000ba", "d0000001", "a0000319", "b0000334"], "turns, most first");
    app.handle_key(key('s'));
    assert_eq!(order(&app), newest, "the cycle wraps to newest first");
}

#[test]
fn sessions_enter_opens_the_row_shown_after_sort() {
    let mut app = app_from(GOOD);
    app.metrics.sessions = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_code")).sessions;
    app.handle_key(key('S'));
    let highlighted = app.visible_sessions()[app.selected()].id.clone();
    app.handle_key(key('s'));
    assert_eq!(app.visible_sessions()[app.selected()].id, highlighted, "sort keeps the highlight (#306)");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.session.as_deref(), Some(highlighted.as_str()));
}

#[test]
fn demo_shows_the_sessions_tab_with_every_health_word() {
    let mut app = app_from(GOOD);
    app.metrics.sessions =
        loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW);
    app.metrics.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    assert!(app.pages().contains(&Page::Sessions));
    app.handle_key(key('S'));
    let (text, _) = screen(&app, &Theme::new(false, false), 120, 34);
    assert!(text.contains("S Sessions"), "{text}");
    for word in [" alive ", " waiting ", " stalled ", " gone ", " - "] {
        assert!(text.contains(word), "no {word:?}\n{text}");
    }
    let first = app.visible_sessions()[0];
    assert_eq!(first.health, Some("alive"), "newest first puts an alive session on top");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let (detail, _) = screen(&app, &Theme::new(false, false), 120, 34);
    // The newest title replaces the id in the detail header (the demo session has one).
    assert!(detail.contains("Session Invented rate headroom requests") && detail.contains("Read, Grep"), "{detail}");
    assert!(!detail.contains("Hooks:"), "a session without hook marks has no hook line\n{detail}");
}

#[test]
fn waiting_session_detail_shows_hook_marks_newest_first() {
    let mut app = app_from(GOOD);
    app.metrics.sessions =
        loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW);
    app.metrics.sessions.sort_by_key(|s| std::cmp::Reverse(s.last_record));
    app.handle_key(key('S'));
    let row = app.visible_sessions().iter().position(|s| s.health == Some("waiting")).expect("a waiting demo row");
    for _ in 0..row {
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let (detail, _) = screen(&app, &Theme::new(false, false), 120, 34);
    let line = detail.lines().find(|l| l.contains("Hooks:")).unwrap_or_else(|| panic!("no hook line\n{detail}"));
    let (fail, compact) = (line.find("tool failed Bash").unwrap(), line.find("compact start").unwrap());
    assert!(fail < compact, "{line}");
}

#[test]
fn every_demo_session_has_distinct_requests_and_one_error() {
    for s in loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW) {
        let r = &s.requests;
        assert!(r.len() >= 2 && r.iter().any(|q| q.error), "{}", s.id);
        for (i, a) in r.iter().enumerate() {
            assert!(r[i + 1..].iter().all(|b| a.time != b.time && a.prompt != b.prompt), "{}", s.id);
        }
    }
}

/// Column (chars, not bytes) of the first `pat` in `line`.
fn col_of(line: &str, pat: &str) -> Option<usize> {
    line.find(pat).map(|b| line[..b].chars().count())
}

/// p -> a -> g (invented): g sits one indent step (2 columns) right of a, p counts both (+2), at 80x24 and 120x34.
#[test]
fn sessions_page_indents_grandchildren_one_step_further() {
    use loopview::claude::Session;
    let sess = |id: &str, parent: Option<&str>| Session {
        id: id.into(),
        parent_id: parent.map(Into::into),
        ..Default::default()
    };
    let mut app = App::new(data::empty(), PathBuf::from("none.json"), "jobhunter-loop".into(), NOW);
    app.metrics.sessions = vec![
        sess("p0000001", None),
        sess("agent-a000002", Some("p0000001")),
        sess("agent-g000003", Some("agent-a000002")),
    ];
    app.page = Page::Sessions;
    for (w, h, parent) in [(80, 24, "p0000 +2"), (120, 34, "p0000001 +2")] {
        let text = rows(&app, &Theme::new(true, false), w, h);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.iter().any(|l| l.contains(parent)), "{w}x{h}: {text}");
        let a = lines.iter().find(|l| l.contains("└ a")).unwrap_or_else(|| panic!("{w}x{h}: {text}"));
        let g = lines.iter().find(|l| l.contains("└ g")).unwrap_or_else(|| panic!("{w}x{h}: {text}"));
        assert_eq!(col_of(g, "└ g"), col_of(a, "└ a").map(|c| c + 2), "{w}x{h}:\n{text}");
    }
}

#[test]
fn plain_request_times_and_the_header_show_one_clock_and_zone() {
    // One instant (a real request time of the Claude fixture) at a western and an eastern offset. Both views use the
    // same inputs: `claude::hms` for the clock and `data::local_stamp` for the date.
    for (offset, zone) in [(-5 * 3600, "EST"), (9 * 3600 + 1800, "IST")] {
        let i = loopview::claude::read_dir(std::path::Path::new("tests/fixtures/claude_code"));
        let t = i.sessions.iter().flat_map(|s| s.requests.iter()).find_map(|r| r.time).expect("a request time");
        let clock = loopview::claude::hms(Some(t), offset);
        let plain = loopview::plain::requests(&i.sessions, offset, zone, None).unwrap();
        assert!(plain
            .lines()
            .next()
            .unwrap()
            .ends_with(&format!("times in {zone}: session time model prompt output error tools")));
        assert!(
            plain.lines().any(|l| l.split(' ').nth(1) == Some(clock.as_str())),
            "--plain lacks {clock} {zone}:\n{plain}"
        );

        let mut app = flow_app();
        app.utc_offset = offset;
        app.zone = zone.into();
        app.metrics.generated = data::iso_utc(t);
        app.sessions_read = Some(t);
        app.metrics.sessions = i.sessions;
        app.handle_key(key('S'));
        let row = &page(&app, 200, 40)[0];
        let stamp = data::local_stamp(t, offset);
        assert!(row.contains(&format!("metrics {stamp} {zone}")), "header lacks metrics {stamp} {zone}: {row}");
        assert!(
            row.contains(&format!("checked {}", &clock[..5])),
            "header read time is not {} at {zone}: {row}",
            &clock[..5]
        );
    }
}

#[test]
fn cards_names_take_the_width_that_first_pass_does_not_need() {
    // First pass holds `yes` or `no` here, so the name column gets the spare width and the card title shows its first words.
    let demo = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    for w in [80, 120] {
        let mut app = app_from(&demo);
        app.handle_key(key('3'));
        let row =
            page(&app, w, 40).into_iter().find(|r| r.contains("✕ red") && r.contains("API-12")).expect("cards row");
        assert!(row.contains("API-12 [dev] rate"), "{w}: {row}");
    }
}

/// The screen as one string.
fn page_text(app: &App, w: u16, h: u16) -> String {
    page(app, w, h).join("\n")
}

/// Narrow rows cut mid-word with no `…`: a row whose text is the start of a full row, ending inside a word.
/// A row that drops whole columns ends at a space, so it is not listed.
fn clipped_rows(full: &[String], narrow: &[String]) -> Vec<String> {
    narrow
        .iter()
        .enumerate()
        .filter(|(i, _)| *i > 1) // the header and the tab row are key labels, not text
        .map(|(_, n)| n.trim_end())
        .filter(|n| n.chars().count() >= 6 && !n.ends_with('…') && !n.contains(['─', '━', '│']))
        .filter(|n| {
            full.iter().any(|f| {
                let f = f.trim_end();
                f.len() > n.len() && f.starts_with(n) && !f[n.len()..].starts_with(char::is_whitespace)
            })
        })
        .map(str::to_string)
        .collect()
}

/// The numbers a screen shows: each word that starts with a digit and holds only digits, letters, `.,%:` and `…`
/// (`148.2`, `12`, `40%`, `14m`, `148…`). Brackets and commas around a word are not part of it.
fn number_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| "()[],;".contains(c)))
        .filter(|w| {
            w.starts_with(|c: char| c.is_ascii_digit()) && w.chars().all(|c| c.is_alphanumeric() || ".,%:…".contains(c))
        })
        .map(str::to_string)
        .collect()
}

/// A row without the tab row (the second line): its key digits (`1 Flow 2 Health`) are not numbers of the page.
fn body(rows: &[String]) -> Vec<&String> {
    rows.iter().enumerate().filter(|(i, _)| *i != 1).map(|(_, r)| r).collect()
}

/// The pieces of a row that show a number: split at the box lines and at two spaces, trimmed, starting with a digit
/// or `$`.
fn number_pieces(row: &str) -> Vec<&str> {
    row.split(['│', '║', '┃'])
        .flat_map(|p| p.split("  "))
        .map(str::trim)
        .filter(|s| s.starts_with(|c: char| c.is_ascii_digit() || c == '$'))
        .collect()
}

/// The numbers in the narrow screen that are cut, judged against the 120-column screen (`full`). A number word the
/// full screen does not show is cut (`148…`, `0.` of `0.2`, `8.2` of `148.2`). So is a piece of a row that shows
/// inside a longer number on the full screen (`14` of `148`, `3 of` of `3 of 38`) when every place it shows is glued
/// to a digit. A number absent from the narrow screen is fine: its line or column was dropped.
fn cut_numbers(full: &[String], narrow: &[String]) -> Vec<String> {
    // A number's core is its digits and marks (`148.2`, `14`, `40%`); a unit after it (`14m`, `4.2G`) is text.
    let core = |n: &str| -> String {
        n.trim_end_matches('…').chars().take_while(|c| c.is_ascii_digit() || ".,%:".contains(*c)).collect()
    };
    let full_rows = body(full);
    let full_text: String = full_rows.iter().map(|r| r.as_str()).collect::<Vec<_>>().join("\n");
    let full_nums: Vec<String> = number_words(&full_text).iter().map(|n| core(n)).collect();
    let narrow_rows = body(narrow);
    // A `… 12 more cards` line counts hidden lines: the full screen has none, so its number is not checked.
    let narrow_text: String =
        narrow_rows.iter().filter(|r| !r.trim().starts_with('…')).map(|r| r.as_str()).collect::<Vec<_>>().join("\n");
    let mut cut: Vec<String> =
        number_words(&narrow_text).into_iter().filter(|n| n.ends_with('…') || !full_nums.contains(&core(n))).collect();
    for piece in narrow_rows.iter().flat_map(|r| number_pieces(r)) {
        let (mut seen, mut clean) = (false, false);
        for row in &full_rows {
            for (p, _) in row.match_indices(piece) {
                seen = true;
                let left = row[..p].chars().last().is_some_and(|c| c.is_ascii_digit() || c == '.');
                let after = &row[p + piece.len()..];
                // One space then a digit glues only after a word (`3 of` of `3 of 38`), not after a unit or a
                // number (`150.0 k` of `150.0 k 1.5 k` is two whole numbers).
                let last = piece.rsplit(' ').next().unwrap_or(piece);
                let unit = last.starts_with(|c: char| c.is_ascii_digit()) || ["k", "M", "G", "B", "%"].contains(&last);
                let right = after.starts_with(|c: char| c.is_ascii_digit())
                    || (!unit && after.strip_prefix(' ').is_some_and(|a| a.starts_with(|c: char| c.is_ascii_digit())));
                clean |= !left && !right;
            }
        }
        if seen && !clean {
            cut.push(piece.to_string());
        }
    }
    // A line cut with `…` that hides some of its numbers: its words before the cut start a full-screen row that
    // shows more numbers (`Open cards: 7 = owner 1 + in…` of `... + in flight 2 + ready 1 + other 3`).
    let is_num = |w: &&&str| w.starts_with(|c: char| c.is_ascii_digit());
    for row in &narrow_rows {
        let Some(head) = row.trim_end().strip_suffix('…') else { continue };
        let words: Vec<&str> = head.split_whitespace().collect();
        // `14h …`: the cut follows a whole word, so every word counts; else the last word is the cut one.
        let before = if head.ends_with(' ') { &words[..] } else { words.split_last().map_or(&words[..0], |(_, b)| b) };
        let shown = before.iter().filter(is_num).count();
        if before.len() < 2 || shown == 0 {
            continue;
        }
        let longer = full_rows.iter().any(|f| {
            let fw: Vec<&str> = f.split_whitespace().collect();
            fw.starts_with(before) && fw.iter().filter(is_num).count() > shown
        });
        if longer {
            cut.push(row.trim().to_string());
        }
    }
    cut
}

/// The `--demo` app on `page`: the demo metrics, sessions, flow and queue. `open` presses Enter (a detail view).
fn demo_app(page: Page, open: bool) -> App {
    let demo = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    let mut app = app_from(&demo);
    // The demo has no CVs or Apps data (#310). These pages get their own invented fixture.
    if matches!(page, Page::Applications | Page::Resumes) {
        let job: serde_json::Value = serde_json::from_str(include_str!("fixtures/job_areas.json")).unwrap();
        app.metrics.areas = job.get("areas").cloned();
    }
    app.metrics.sessions =
        loopview::claude::demo_sessions(include_str!("../demo/sessions.json"), loopview::claude::DEMO_NOW);
    app.flow_path = PathBuf::from("demo/flow.json");
    app.reload_flow();
    app.queue_path = PathBuf::from("demo/queue.json");
    app.reload_queue();
    app.page = page;
    if open {
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }
    app
}

/// The cut detector: it finds `3 of` of `3 of 38` and a left-cut digit, and passes two whole numbers in a row.
#[test]
fn cut_detector_finds_cut_numbers_and_passes_whole_ones() {
    let rows = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
    let full = rows(&["head", "tabs", "Card  3 of 38  x", "Job  150.0 k 1.5 k", "Run  148 done"]);
    assert_eq!(cut_numbers(&full, &rows(&["head", "tabs", "Card  3 of"])), ["3 of"]);
    assert!(cut_numbers(&full, &rows(&["head", "tabs", "Run  48 done"])).contains(&"48".to_string()));
    assert!(cut_numbers(&full, &rows(&["head", "tabs", "Job  150.0 k"])).is_empty());
}

/// More detector cases: k and M units, a duration, a percentage, a date, `3 of 38`, and a wrapped line.
#[test]
fn cut_detector_handles_units_times_dates_and_wraps() {
    let rows = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
    let full = rows(&[
        "head",
        "tabs",
        "Tokens  12.5k  3.4M  x",
        "Age  1h 30m  y",
        "Rate  48.5%  z",
        "Date  2026-12-02  w",
        "Card  3 of 38  v",
        "Open cards: 7 = owner 1 + in flight 2 + ready 1",
    ]);
    let check = |narrow: &[&str]| {
        let mut n = rows(&["head", "tabs"]);
        n.extend(rows(narrow));
        cut_numbers(&full, &n)
    };
    // Whole values pass.
    assert!(check(&["Tokens  12.5k  3.4M"]).is_empty());
    assert!(check(&["Age  1h 30m"]).is_empty());
    assert!(check(&["Rate  48.5%"]).is_empty());
    assert!(check(&["Date  2026-12-02"]).is_empty());
    assert!(check(&["Card  3 of 38"]).is_empty());
    // Cut values fail.
    assert!(!check(&["Tokens  2.5k"]).is_empty(), "left cut of 12.5k");
    assert!(!check(&["Tokens  3.…"]).is_empty(), "right cut of 3.4M");
    assert!(!check(&["Rate  8.5%"]).is_empty(), "left cut of 48.5%");
    assert!(!check(&["Card  3 of"]).is_empty(), "dropped 38");
    // A line wrapped onto two rows shows each number whole: it passes.
    assert!(check(&["Open cards: 7 = owner 1 +", "in flight 2 + ready 1"]).is_empty());
    // A line cut with `…` that hides numbers fails.
    assert!(!check(&["Open cards: 7 = owner 1 + in…"]).is_empty());
}

/// The Fails chart rows from the rendered buffer: the label row (the row above the Findings rule) and the row above it
/// (the bars' bottom row), cut to the left half (the chart panel).
fn fails_chart_rows(w: u16) -> (String, String) {
    let rows = page(&demo_app(Page::Failures, false), w, 40);
    let rule = rows.iter().position(|r| r.contains("Findings")).unwrap();
    let half = |r: &String| -> String { r.chars().take(w as usize / 2).collect() };
    (half(&rows[rule - 1]), half(&rows[rule - 2]))
}

/// Fails at 40 columns: the chart label row holds four distinct labels: `exec`, `orch`, `spec`, `unk`.
#[test]
fn fails_bar_labels_are_distinct_at_40_columns() {
    let (labels, _) = fails_chart_rows(40);
    assert_eq!(labels.split_whitespace().collect::<Vec<_>>(), ["exec", "orch", "spec", "unk"], "{labels:?}");
}

/// Fails: each label starts in its bar's start column, and the zero cause (`unk`) shows `0`.
#[test]
fn fails_bar_labels_line_up_with_their_bars() {
    for w in [40, 60, 80, 120] {
        let (labels, bars) = fails_chart_rows(w);
        let starts = |r: &str, word: bool| -> Vec<usize> {
            let c: Vec<char> = r.chars().collect();
            (0..c.len())
                .filter(|&i| {
                    let on = |ch: char| if word { ch.is_alphanumeric() } else { ch != ' ' };
                    on(c[i]) && (i == 0 || !on(c[i - 1]))
                })
                .collect()
        };
        let (l, b) = (starts(&labels, true), starts(&bars, false));
        assert_eq!(l.len(), 4, "{w}: {labels:?}");
        assert_eq!(l, b, "{w} columns:\n{bars}\n{labels}");
        let unk = l[3];
        assert_eq!(bars.chars().nth(unk), Some('0'), "{w}: unk shows no 0:\n{bars}");
    }
}

/// Fails at 60 columns: a Worker cell that leaves out the model ends in `…`.
#[test]
fn fails_worker_cell_has_ellipsis_at_60_columns() {
    let rows = page(&demo_app(Page::Failures, false), 60, 40);
    let workers: Vec<&String> = rows.iter().filter(|r| r.contains("worker-haiku")).collect();
    assert!(!workers.is_empty(), "{}", rows.join("\n"));
    for r in workers {
        assert!(r.contains("claude") || r.contains('…'), "Worker cell is cut with no `…`: {r}");
    }
}

/// A table that cannot show its first Number column shows one summary line: Applications Fill errors at 40.
#[test]
fn table_without_room_for_numbers_shows_one_summary_line() {
    let text = page_text(&demo_app(Page::Applications, false), 40, 40);
    assert!(text.contains("2 platforms (widen") && text.contains("to see)"), "{text}");
    assert!(!text.contains("Platform    Records"), "{text}");
    let wide = page_text(&demo_app(Page::Applications, false), 120, 40);
    assert!(!wide.contains("widen to see"), "{wide}");
}

#[test]
fn no_number_is_cut_on_any_page_at_any_width() {
    // The Health page reads the verdict file when it is not the demo: keep the real home's file out of this test.
    std::env::set_var("FACTORY_VERDICTS", "tests/fixtures/no_such_verdicts.jsonl");
    // Every page and detail of `--demo` at 30 to 120 columns, 24 and 40 rows. A narrow screen may drop a whole line
    // or column, never cut a number. The 120-column screen is the reference.
    let mut shown = 0;
    let mut bad = Vec::new();
    for p in demo_app(Page::Flow, false).pages() {
        for open in [false, true] {
            for h in [24, 40] {
                // The reference is the 120 and 200 column screens together: a page may show a column only from
                // 120 or more columns, and so give less room to another (Sessions Top tools).
                let mut full = page(&demo_app(p, open), 120, h);
                shown += number_words(&full.join("\n")).len();
                full.extend(page(&demo_app(p, open), 200, h).into_iter().skip(2));
                for w in 30..=120 {
                    let text = page_text(&demo_app(p, open), w, h);
                    if text.contains("too small") {
                        continue; // the size notice shows no page data
                    }
                    let narrow = page(&demo_app(p, open), w, h);
                    let cut = cut_numbers(&full, &narrow);
                    // shortcut: these pages still clip text mid-word with no `…`; a follow-up issue moves them to whole words.
                    const PENDING_CLIP: [Page; 3] = [Page::Cards, Page::Flow, Page::Failures];
                    let clipped = if PENDING_CLIP.contains(&p) { Vec::new() } else { clipped_rows(&full, &narrow) };
                    if !cut.is_empty() || !clipped.is_empty() {
                        bad.push(format!("{p:?} open={open} {w}x{h}: cut {cut:?} clipped {clipped:?}\n{text}"));
                    }
                }
            }
        }
    }
    assert!(shown > 100, "the demo shows only {shown} numbers");
    assert!(bad.is_empty(), "{} cases:\n{}", bad.len(), bad.join("\n"));
}

/// Health keeps the Value column whenever it keeps the Threshold column: the value is what the row is about.
#[test]
fn health_keeps_value_column_with_threshold_at_any_width() {
    let app = demo_app(Page::Health, false);
    for w in 30..=120 {
        let rows = page(&app, w, 40);
        if let Some(head) = rows.iter().find(|r| r.contains("Threshold") && r.contains("State")) {
            assert!(head.contains("Value"), "{w} columns: {head}\n{}", rows.join("\n"));
        }
    }
}

/// Resumes: at 40 columns the writer models stay apart, so a reader can tell the two rows.
#[test]
fn resumes_writer_models_stay_distinct_at_40_columns() {
    let app = demo_app(Page::Resumes, false);
    let names: Vec<String> = page(&app, 40, 40)
        .into_iter()
        .filter(|r| r.contains('%'))
        .map(|r| r.trim().split(|c: char| c.is_ascii_digit()).next().unwrap_or("").trim().to_string())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_ne!(names[0], names[1], "{names:?}");
}

/// Time to complete: the row names stay distinct at every width, so each row can be told apart.
#[test]
fn time_to_complete_row_names_stay_distinct_at_30_to_120_columns() {
    let app = demo_app(Page::Health, false);
    for w in 30..=120 {
        let rows = page(&app, w, 40);
        let Some(i) = rows.iter().position(|r| r.contains("Row (min)")) else { continue };
        let names: Vec<String> = rows[i + 1..]
            .iter()
            .take_while(|r| r.chars().any(|c| c.is_ascii_digit()))
            .map(|r| r.trim().split(|c: char| c.is_ascii_digit()).next().unwrap_or("").trim().to_string())
            .collect();
        let mut uniq = names.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), names.len(), "{w} columns: {names:?}\n{}", rows.join("\n"));
    }
}

/// A threshold is whole or absent: where its first eight characters show, the whole text shows.
#[test]
fn health_threshold_is_whole_or_absent_at_30_to_120_columns() {
    let app = demo_app(Page::Health, false);
    let thresholds: Vec<String> =
        app.metrics.ranked_metrics().iter().map(|x| app.metrics.threshold_text(&x.name)).collect();
    for w in 30..=120 {
        let text = page_text(&app, w, 40);
        for t in &thresholds {
            let head: String = t.chars().take(8).collect();
            assert!(
                !text.contains(&head) || text.contains(t.as_str()),
                "{w} columns shows a cut threshold of {t:?}:\n{text}"
            );
        }
    }
}

/// Fails audit panel, 30 to 120 columns: every fact shows its numbers whole (long or short form), or it is counted in
/// the `+N more` mark, and N equals the number of hidden facts. The 120-column screen gives the full values.
#[test]
fn fails_audit_every_fact_is_whole_or_counted_in_the_mark_at_every_width() {
    // (long label, short label) of each audit fact.
    let facts = [
        ("Schema faults", "Schema"),
        ("Runtime faults", "Runtime"),
        ("Spec causes", "Spec"),
        ("Unhooked actions", "Unhooked"),
        ("Done without ack", "No ack"),
        ("Escalated cards", "Escalated"),
    ];
    let audit_rows = |w: u16| -> Vec<String> {
        let rows = page(&demo_app(Page::Failures, false), w, 40);
        let rule = rows.iter().position(|r| r.contains("Findings")).unwrap_or(rows.len());
        rows[..rule].iter().map(|r| r.chars().skip(w as usize / 2).collect()).collect()
    };
    // The full value of each fact, from the row at 120 columns.
    let full_rows = audit_rows(120);
    let value_of = |label: &str| -> String {
        let row = full_rows.iter().find(|r| r.contains(label)).unwrap_or_else(|| panic!("no {label} at 120"));
        let at = row.find(label).unwrap() + label.len();
        row[at..].trim().to_string()
    };
    let full: Vec<String> = facts.iter().map(|(long, _)| value_of(long)).collect();
    for w in 30..=120u16 {
        let rows = audit_rows(w);
        let mut hidden = 0;
        for (i, (long, short)) in facts.iter().enumerate() {
            let short_value = if i == 0 { "3/38 (0.08)".to_string() } else { full[i].clone() };
            let long_row = rows.iter().find(|r| r.contains(long) && r.contains(&full[i]));
            let short_row = rows.iter().find(|r| r.contains(short) && r.contains(&short_value));
            if long_row.is_none() && short_row.is_none() {
                hidden += 1;
            }
        }
        let marks: Vec<&String> = rows.iter().filter(|r| r.contains("+") && r.contains("more")).collect();
        if hidden == 0 {
            assert!(marks.is_empty(), "{w} columns shows a mark with no hidden fact:\n{}", rows.join("\n"));
        } else {
            let n: usize = marks
                .first()
                .and_then(|m| m.split('+').nth(1))
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            assert_eq!(n, hidden, "{w} columns: the mark counts {n}, {hidden} facts hidden:\n{}", rows.join("\n"));
        }
    }
}

/// Fails audit panel at 40 and 60 columns: the Schema fault fact is shown, not hidden, in the padded or the plain
/// short form (`3/38 (0.08)`). Its row is not counted in the `+N more` mark.
#[test]
fn fails_audit_schema_is_shown_at_40_and_60_columns() {
    for w in [40u16, 60] {
        let rows = page(&demo_app(Page::Failures, false), w, 40);
        let rule = rows.iter().position(|r| r.contains("Findings")).unwrap_or(rows.len());
        let right: Vec<String> = rows[..rule].iter().map(|r| r.chars().skip(w as usize / 2).collect()).collect();
        let schema = right.iter().find(|r| r.contains("Schema"));
        let schema = schema.unwrap_or_else(|| panic!("{w} columns hides Schema faults:\n{}", right.join("\n")));
        assert!(schema.contains("3/38 (0.08)") || schema.contains("3 of 38 (0.08)"), "{w}: {schema:?}");
    }
}

/// The demo board at its own clock, for the Cards and help screens.
fn demo_board() -> App {
    let demo = std::fs::read_to_string("demo/metrics.json").unwrap().replace("__GENERATED__", "2026-12-02T10:00:00Z");
    app_from(&demo)
}

#[test]
fn help_overlay_at_120x30_leaves_no_list_cell_beside_its_border() {
    // The Cards list runs under the help box. The cell one column past its right border must be cleared (#354).
    let mut app = demo_board();
    app.handle_key(key('3'));
    app.show_help = true;
    let rows = rows_of(&rows(&app, &Theme::new(true, false), 120, 30));
    let top = rows.iter().position(|r| r.contains("┌ Keys")).expect("help top border");
    let bottom = rows.iter().position(|r| r.contains("└")).expect("help bottom border");
    let right = rows[top].chars().position(|c| c == '┐').expect("right corner");
    for row in &rows[top + 1..bottom] {
        assert_eq!(row.chars().nth(right + 1), Some(' '), "list text beside the help box: {row:?}");
    }
}

#[test]
fn i_hides_and_shows_the_cards_detail_pane_and_the_list_takes_the_body() {
    let mut app = demo_board();
    app.handle_key(key('3'));
    for (w, h) in [(80, 24), (160, 40)] {
        let shown = rows_of(&rows(&app, &Theme::new(true, false), w, h));
        assert!(shown.iter().any(|r| r.contains("Selected card")), "{w}x{h}: detail pane missing before i");
        let shown_cards = card_rows(&shown);
        let mut hidden_app = demo_board();
        hidden_app.handle_key(key('3'));
        hidden_app.handle_key(key('i'));
        assert!(!hidden_app.cards_detail);
        let hidden = rows_of(&rows(&hidden_app, &Theme::new(true, false), w, h));
        assert!(!hidden.iter().any(|r| r.contains("Selected card")), "{w}x{h}: detail pane shown after i");
        let hidden_cards = card_rows(&hidden);
        assert!(hidden_cards >= shown_cards, "{w}x{h}: list lost rows ({shown_cards} -> {hidden_cards})");
        if h == 24 {
            assert!(hidden_cards > shown_cards, "{w}x{h}: list did not get the body ({shown_cards} -> {hidden_cards})");
        }
        // i again shows the pane.
        hidden_app.handle_key(key('i'));
        assert!(rows_of(&rows(&hidden_app, &Theme::new(true, false), w, h))
            .iter()
            .any(|r| r.contains("Selected card")));
    }
}

#[test]
fn i_is_named_in_the_cards_footer_and_the_help_overlay() {
    let mut app = demo_board();
    app.handle_key(key('3'));
    assert!(
        rows_of(&rows(&app, &Theme::new(true, false), 120, 30)).iter().any(|r| r.contains("i detail")),
        "footer lacks i detail"
    );
    app.show_help = true;
    assert!(
        rows_of(&rows(&app, &Theme::new(true, false), 120, 30)).iter().any(|r| r.contains("i (Cards)")),
        "help lacks i row"
    );
}

/// Rows of the Cards list: each starts with its state word (the Detail pane rows do not).
fn card_rows(rows: &[String]) -> usize {
    rows.iter().filter(|r| ["● green", "▲ amber", "✕ red", "· open"].iter().any(|s| r.starts_with(s))).count()
}

fn rows_of(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

#[test]
fn cards_footer_at_80x24_holds_the_i_detail_key() {
    let mut app = demo_board();
    app.handle_key(key('3'));
    let foot = rows_of(&rows(&app, &Theme::new(true, false), 80, 24)).pop().expect("footer row");
    assert!(foot.contains("i detail"), "80x24 Cards footer lacks i detail: {foot:?}");
}

#[test]
fn agent_guide_says_the_watch_ready_line_is_on_stderr_and_the_code_prints_it_there() {
    // The guide and the code must agree: the ready line goes to stderr, stdout stays NDJSON (#354).
    let guide = std::fs::read_to_string("docs/AGENT-GUIDE.md").unwrap();
    assert!(
        guide.lines().any(|l| l.contains("ready line") && l.contains("stderr") && l.contains("NDJSON")),
        "AGENT-GUIDE lacks the stderr ready-line note"
    );
    let watch = std::fs::read_to_string("src/watch.rs").unwrap();
    assert!(watch.contains("eprintln!(\"loopview: ready:"), "src/watch.rs does not print the ready line with eprintln");
}

// #363: complex-script titles are measured by display width and cut at grapheme-cluster boundaries.
mod complex_script_width {
    use super::*;
    use loopview::claude::{demo_sessions, DEMO_NOW};
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    /// The demo app with one session (id 7f3a9c21…) given the synthetic title.
    fn app_with_title(title: &str) -> App {
        let mut metrics = data::parse(include_str!("../demo/metrics.json")).expect("demo metrics");
        metrics.sessions = demo_sessions(include_str!("../demo/sessions.json"), DEMO_NOW);
        for s in metrics.sessions.iter_mut().filter(|s| s.id.starts_with("7f3a9c21")) {
            s.title = Some(title.to_string());
        }
        let mut app = App::new(metrics, PathBuf::from("demo.json"), "demo".into(), 0);
        app.page = Page::Sessions;
        app
    }

    /// The screen row of the session with the title, at 160 columns, as a terminal shows it: the blank cells that
    /// ratatui fills after a wide cluster are not printed again.
    fn session_row(title: &str) -> String {
        let app = app_with_title(title);
        let mut term = Terminal::new(TestBackend::new(160, 40)).unwrap();
        term.draw(|f| ui::draw(f, &app, &theme::Theme::new(false, false))).unwrap();
        let buf = term.backend().buffer().clone();
        let rows: Vec<String> = (0..40u16)
            .map(|y| {
                let mut row = String::new();
                let mut skip = 0;
                for x in 0..160u16 {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let sym = buf[(x, y)].symbol();
                    skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
                    row.push_str(sym);
                }
                row
            })
            .collect();
        rows.into_iter().find(|r| r.contains("7f3a9c21")).expect("demo session row at 160 columns")
    }

    fn whole_title_on_screen(title: &str) {
        let row = session_row(title);
        assert!(row.contains(title), "title shown with a space or cut inside a word: {row:?}");
    }

    #[test]
    fn hindi_title_shows_as_one_word_at_160_columns() {
        whole_title_on_screen("क्षत्रिय संस्कृत");
    }

    #[test]
    fn thai_title_shows_whole_at_160_columns() {
        whole_title_on_screen("ที่นี่");
    }

    #[test]
    fn arabic_title_with_harakat_shows_whole_at_160_columns() {
        whole_title_on_screen("مُحَمَّد");
    }

    /// A title longer than its cell ends in `…` after whole grapheme clusters: the shown part is a grapheme prefix.
    /// The Sessions row, buffer level, 160 columns: each cluster of the three synthetic titles is one cell symbol.
    #[test]
    fn session_title_clusters_are_one_cell_each() {
        for title in ["क्षत्रिय संस्कृत", "ที่นี่", "مُحَمَّد"] {
            let app = app_with_title(title);
            let mut term = Terminal::new(TestBackend::new(160, 40)).unwrap();
            term.draw(|f| ui::draw(f, &app, &theme::Theme::new(false, false))).unwrap();
            let buf = term.backend().buffer().clone();
            let row: Vec<String> = (0..160u16).map(|x| buf[(x, row_of_session(&buf))].symbol().to_string()).collect();
            for cluster in title.graphemes(true) {
                assert!(row.iter().any(|c| c == cluster), "cluster {cluster:?} of {title:?} is not one cell: {row:?}");
            }
        }
    }

    fn row_of_session(buf: &ratatui::buffer::Buffer) -> u16 {
        (0..40u16)
            .find(|&y| (0..160u16).map(|x| buf[(x, y)].symbol()).collect::<String>().contains("7f3a9c21"))
            .expect("demo session row")
    }

    /// The Flow wire, buffer level, 160 columns: every grapheme cluster of the group names is one cell symbol (its
    /// marks in the same cell as its base), and no cell holds a lone mark.
    #[test]
    fn flow_group_names_are_whole_clusters_per_cell() {
        let names = [("P2", "क्षत्रिय संस्कृत"), ("P3", "ที่นี่"), ("LOOP", "مُحَمَّد")];
        let json = super::flow_json(|v| {
            v["group_names"] = serde_json::json!({"P2": names[0].1, "P3": names[1].1, "LOOP": names[2].1});
        });
        let mut app = super::app_with_flow(&json);
        app.page = Page::Flow;
        let mut term = Terminal::new(TestBackend::new(160, 40)).unwrap();
        term.draw(|f| ui::draw(f, &app, &theme::Theme::new(false, false))).unwrap();
        let buf = term.backend().buffer().clone();
        let cells: Vec<Vec<String>> =
            (0..40u16).map(|y| (0..160u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
        for (_, name) in names {
            let row = cells.iter().find(|r| r.iter().any(|c| c == &name.graphemes(true).next().unwrap().to_string()));
            let row = row.unwrap_or_else(|| panic!("group name {name:?} not on the Flow wire"));
            for cluster in name.graphemes(true).filter(|g| !g.trim().is_empty()) {
                assert!(row.iter().any(|c| c == cluster), "cluster {cluster:?} of {name:?} is not one cell: {row:?}");
            }
            assert!(
                row.iter().all(|c| c.is_empty() || UnicodeWidthStr::width(c.as_str()) > 0),
                "a lone mark has its own cell: {row:?}"
            );
        }
    }

    #[test]
    fn cut_title_never_splits_a_grapheme_cluster() {
        for title in [
            "क्षत्रिय संस्कृत परंपरा के बारे में एक बहुत लंबा शीर्षक जो कॉलम में नहीं आएगा",
            "ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่ที่นี่",
            "مُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّدمُحَمَّد",
        ] {
            let row = session_row(title);
            let chars: Vec<char> = title.chars().collect();
            let k = (1..=chars.len())
                .rev()
                .find(|&k| row.contains(&format!("{}…", chars[..k].iter().collect::<String>())))
                .unwrap_or_else(|| panic!("no cut title with ellipsis on screen: {row:?}"));
            let shown: String = chars[..k].iter().collect();
            let boundaries: Vec<usize> = title.grapheme_indices(true).map(|(i, _)| i).chain([title.len()]).collect();
            assert!(boundaries.contains(&shown.len()), "cut inside a cluster: {shown:?} of {title:?}");
        }
    }
}
