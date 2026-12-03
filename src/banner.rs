//! The loopview banner. It shows above --help and --version, and as a 1 s splash when the dashboard opens.
use std::io::Write;
use std::time::{Duration, Instant};

use ratatui::crossterm::cursor::MoveTo;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use ratatui::crossterm::style::Print;
use ratatui::crossterm::terminal::{Clear, ClearType};
use ratatui::crossterm::{queue, terminal};

const ANSI: &str = include_str!("../docs/brand/banner.ansi");
const PLAIN: &str = include_str!("../docs/brand/banner.txt");
/// How long the splash stays up unless a key ends it.
const SPLASH: Duration = Duration::from_secs(1);

/// The colour banner only on a terminal with colour on (NO_COLOR unset). Otherwise the plain banner.
pub fn pick(tty: bool, colour: bool) -> &'static str {
    if tty && colour {
        ANSI
    } else {
        PLAIN
    }
}

/// The splash runs only on the dashboard: terminal stdout, and not --plain, --json or --check.
pub fn splash_allowed(tty: bool, plain: bool, json: bool, check: bool) -> bool {
    tty && !plain && !json && !check
}

/// True when the arguments ask for help or the version (the two places the banner is shown).
pub fn asks_for_banner(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| matches!(a.as_str(), "-h" | "--help" | "-V" | "--version"))
}

/// Width in columns of one banner line, not counting colour codes (ESC [ ... m).
fn visible_width(line: &str) -> usize {
    let mut width = 0;
    let mut in_code = false;
    for c in line.chars() {
        match c {
            '\u{1b}' => in_code = true,
            'm' if in_code => in_code = false,
            _ if !in_code => width += 1,
            _ => {}
        }
    }
    width
}

/// Prints the banner above the help or version text. Call only on a terminal.
pub fn print_above_help(colour: bool) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{}", pick(true, colour));
    let _ = out.flush();
}

/// Draws the banner centred for up to 1 s. Returns the key that ended it early, if any.
/// It changes no app state: the caller hands that key to the app as a normal key press.
pub fn splash(colour: bool) -> std::io::Result<Option<KeyEvent>> {
    let (cols, rows) = terminal::size()?;
    let text = pick(true, colour);
    let lines: Vec<&str> = text.lines().collect();
    let width = lines.iter().map(|l| visible_width(l)).max().unwrap_or(0);
    let top = usize::from(rows).saturating_sub(lines.len()) / 2;
    let left = usize::from(cols).saturating_sub(width) / 2;
    let mut out = std::io::stdout();
    queue!(out, Clear(ClearType::All))?;
    for (i, line) in lines.iter().enumerate() {
        queue!(out, MoveTo(u16::try_from(left).unwrap_or(0), u16::try_from(top + i).unwrap_or(0)), Print(line))?;
    }
    out.flush()?;
    let end = Instant::now() + SPLASH;
    loop {
        let left_time = end.saturating_duration_since(Instant::now());
        if left_time.is_zero() || !event::poll(left_time)? {
            return Ok(None);
        }
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                return Ok(Some(key));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_banner_only_on_a_terminal_with_colour() {
        assert_eq!(pick(true, true), ANSI);
        assert_eq!(pick(true, false), PLAIN, "NO_COLOR gives the plain banner");
        assert_eq!(pick(false, true), PLAIN, "piped output gives the plain banner");
        assert!(ANSI.contains('\u{1b}') && !PLAIN.contains('\u{1b}'));
    }

    #[test]
    fn no_splash_on_the_plain_paths() {
        assert!(splash_allowed(true, false, false, false));
        assert!(!splash_allowed(true, true, false, false), "--plain");
        assert!(!splash_allowed(true, false, true, false), "--json");
        assert!(!splash_allowed(true, false, false, true), "--check");
        assert!(!splash_allowed(false, false, false, false), "stdout not a terminal");
    }

    #[test]
    fn banner_shows_only_for_help_and_version_flags() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(asks_for_banner(&args(&["loopview", "--help"])));
        assert!(asks_for_banner(&args(&["loopview", "-V"])));
        assert!(!asks_for_banner(&args(&["loopview", "--demo"])));
        assert!(!asks_for_banner(&args(&["--help"])), "the program name is not a flag");
    }

    #[test]
    fn visible_width_skips_colour_codes() {
        assert_eq!(visible_width("\u{1b}[38;2;1;2;3m▼ pl\u{1b}[0m"), 4);
        assert_eq!(visible_width(PLAIN.lines().next().unwrap()), PLAIN.lines().next().unwrap().chars().count());
    }
}
