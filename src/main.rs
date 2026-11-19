use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use loopview::app::App;
use loopview::theme::Theme;
use loopview::{data, plain, ui};
use ratatui::crossterm::event::{self, DisableFocusChange, EnableFocusChange, Event, KeyEventKind};
use ratatui::DefaultTerminal;

/// Idle time between redraws. Each idle redraw is one tick of the Flow pulse.
const TICK: Duration = Duration::from_millis(250);
/// How often the metrics and flow files are checked for a new write (the viewer never writes them).
const AUTO_EVERY: Duration = Duration::from_secs(2);

/// Read-only viewer for the loop: the Flow wire and the health metrics (python3 -m loop metrics).
#[derive(Parser)]
#[command(name = "loopview", version, about, long_about = None)]
struct Cli {
    /// Metrics JSON to read (default: latest-live.json when it exists, else latest.json).
    #[arg(long, value_name = "PATH")]
    file: Option<PathBuf>,
    /// Flow JSON to read (default: runs/loop/flow/<board>.json).
    #[arg(long, value_name = "PATH")]
    flow: Option<PathBuf>,
    /// Loop instance (board). Picks runs/loop/flow/<board>.json and is shown in the header.
    #[arg(long, default_value = "jobhunter", value_name = "NAME")]
    board: String,
    /// Print the plain summary and exit. Also used when stdout is not a terminal.
    #[arg(long)]
    plain: bool,
    /// Print the flow data as one JSON object and exit (for the orchestrator). Needs a flow file.
    #[arg(long)]
    json: bool,
    /// Start with the rows narrowed to these terms (any term matches; Backspace or Esc clears).
    #[arg(long, value_name = "TEXT")]
    filter: Option<String>,
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

fn run(terminal: &mut DefaultTerminal, app: &mut App, theme: &Theme) -> std::io::Result<()> {
    let mut checked = Instant::now();
    while !app.quit {
        app.set_clock(now_epoch());
        terminal.draw(|f| ui::draw(f, app, theme))?;
        if event::poll(TICK)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    let before = app.reloads;
                    app.handle_key(key);
                    if app.reloads != before {
                        terminal.clear()?;
                    }
                }
                // A resize, a wake from sleep or a focus change can leave the screen unlike the buffer the diff
                // renderer keeps, and the diff then does not repaint those cells. A full redraw fixes that.
                Event::Resize(..) | Event::FocusGained => terminal.clear()?,
                _ => {}
            }
        } else {
            app.tick();
        }
        if checked.elapsed() >= AUTO_EVERY {
            if app.refresh_changed() {
                terminal.clear()?;
            }
            checked = Instant::now();
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if !data::valid_board(&cli.board) {
        eprintln!("loopview: --board takes letters, digits, '-' and '_' only: {}", cli.board);
        return ExitCode::from(2);
    }
    let file = cli.file.clone().unwrap_or_else(data::default_file);
    let metrics = match data::load(&file) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("loopview: {e}");
            return ExitCode::from(1);
        }
    };
    let now = now_epoch();
    if cli.json {
        let mut app = App::new(metrics, file, cli.board.clone(), now);
        if let Some(flow) = cli.flow.clone() {
            app.flow_path = flow;
        }
        app.reload_flow();
        return match plain::json(&app) {
            Some(value) => {
                println!("{value}");
                ExitCode::SUCCESS
            }
            None => {
                let why = app.flow_error.unwrap_or_else(|| "no flow data".to_string());
                eprintln!("loopview: {why}");
                ExitCode::from(1)
            }
        };
    }
    if cli.plain || !std::io::stdout().is_terminal() {
        print!("{}", plain::summary(&metrics, now));
        print!("{}", plain::queue(data::load_queue(&data::queue_file()).as_ref()));
        return ExitCode::SUCCESS;
    }
    let theme = Theme::from_env();
    let mut app = App::new(metrics, file, cli.board.clone(), now);
    app.text = cli.filter.clone().unwrap_or_default();
    if let Some(flow) = cli.flow.clone() {
        app.flow_path = flow;
    }
    app.reload_flow();
    app.reload_queue();
    let mut terminal = ratatui::init();
    // Focus events let the viewer redraw in full when its window comes back (see run). Off again at exit.
    let _ = ratatui::crossterm::execute!(std::io::stdout(), EnableFocusChange);
    let result = run(&mut terminal, &mut app, &theme);
    let _ = ratatui::crossterm::execute!(std::io::stdout(), DisableFocusChange);
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loopview: terminal error: {e}");
            ExitCode::from(1)
        }
    }
}
