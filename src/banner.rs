//! The loopview banner. It shows above --help and --version, and as a 1 s splash when the dashboard opens.
use std::io::Write;
use std::time::{Duration, Instant};

use ratatui::crossterm::cursor::MoveTo;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use ratatui::crossterm::style::Print;
use ratatui::crossterm::terminal::{Clear, ClearType};
use ratatui::crossterm::{queue, terminal};

use crate::theme::Theme;

const ANSI: &str = include_str!("../docs/brand/banner.ansi");
const PLAIN: &str = include_str!("../docs/brand/banner.txt");
/// How long the splash stays up unless a key ends it.
const SPLASH: Duration = Duration::from_secs(1);

/// The colour banner only with truecolor and colour on (NO_COLOR unset). Otherwise the plain banner.
/// Callers show a banner only on a terminal.
pub fn pick(theme: &Theme) -> &'static str {
    if theme.truecolor && theme.colour {
        ANSI
    } else {
        PLAIN
    }
}

/// The splash shows only when colour is on. Under NO_COLOR there is no banner at all.
pub fn splash_wanted(theme: &Theme) -> bool {
    theme.colour
}

/// Width in columns of one line of the bundled banner.ansi, not counting its SGR colour codes (ESC [ ... m).
/// Only safe for that fixed file: it knows nothing of other escape codes.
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

/// The text printed above help or version: None under NO_COLOR, so no banner at all.
fn above_help(theme: &Theme) -> Option<&'static str> {
    if !theme.colour {
        return None;
    }
    Some(pick(theme))
}

/// Prints the banner above the help or version text. Call only on a terminal.
pub fn print_above_help(theme: &Theme) {
    let Some(text) = above_help(theme) else {
        return;
    };
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// Draws the banner centred for up to 1 s. Returns the key that ended it early, if any.
/// The caller passes that key to App::splash_key, which consumes it.
pub fn splash(theme: &Theme) -> std::io::Result<Option<KeyEvent>> {
    let (cols, rows) = terminal::size()?;
    let text = pick(theme);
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
    fn colour_banner_only_with_truecolor_and_colour() {
        assert_eq!(pick(&Theme::new(true, true)), ANSI);
        assert_eq!(pick(&Theme::new(false, true)), PLAIN, "NO_COLOR gives the plain banner");
        assert_eq!(pick(&Theme::new(true, false)), PLAIN, "no truecolor gives the plain banner");
        assert!(ANSI.contains('\u{1b}') && !PLAIN.contains('\u{1b}'));
    }

    #[test]
    fn splash_is_skipped_under_no_colour() {
        assert!(!splash_wanted(&Theme::new(false, true)), "NO_COLOR: no splash");
        assert!(!splash_wanted(&Theme::new(false, false)), "NO_COLOR: no splash");
        assert!(splash_wanted(&Theme::new(true, false)));
    }

    #[test]
    fn help_banner_is_skipped_under_no_colour() {
        assert_eq!(above_help(&Theme::new(false, true)), None, "NO_COLOR: no banner above help");
        assert_eq!(above_help(&Theme::new(false, false)), None, "NO_COLOR: no banner above help");
        assert_eq!(above_help(&Theme::new(true, true)), Some(ANSI));
    }

    #[test]
    fn visible_width_skips_colour_codes() {
        assert_eq!(visible_width("\u{1b}[38;2;1;2;3m▼ pl\u{1b}[0m"), 4);
        assert_eq!(visible_width(PLAIN.lines().next().unwrap()), PLAIN.lines().next().unwrap().chars().count());
    }
}
