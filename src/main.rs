use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use loopview::app::App;
use loopview::theme::Theme;
use loopview::{data, plain, ui};
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;

/// Read-only viewer for the loop health metrics written by `python3 -m loop metrics`.
#[derive(Parser)]
#[command(name = "loopview", version, about, long_about = None)]
struct Cli {
    /// Metrics JSON to read.
    /// Metrics JSON to read (default: latest-live.json when it exists, else latest.json).
    #[arg(long, value_name = "PATH")]
    file: Option<PathBuf>,
    /// Board name shown in the header (label only; the viewer never reads the board).
    #[arg(long, default_value = "jobhunter", value_name = "NAME")]
    board: String,
    /// Print the plain summary and exit. Also used when stdout is not a terminal.
    #[arg(long)]
    plain: bool,
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

fn run(terminal: &mut DefaultTerminal, app: &mut App, theme: &Theme) -> std::io::Result<()> {
    while !app.quit {
        terminal.draw(|f| ui::draw(f, app, theme))?;
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                app.handle_key(key);
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let file = cli.file.clone().unwrap_or_else(data::default_file);
    let metrics = match data::load(&file) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("loopview: {e}");
            return ExitCode::from(1);
        }
    };
    let now = now_epoch();
    if cli.plain || !std::io::stdout().is_terminal() {
        print!("{}", plain::summary(&metrics, now));
        return ExitCode::SUCCESS;
    }
    let theme = Theme::from_env();
    let mut app = App::new(metrics, file, cli.board, now);
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app, &theme);
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loopview: terminal error: {e}");
            ExitCode::from(1)
        }
    }
}
