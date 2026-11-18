//! Colours for a dark terminal. Every state also has a symbol and a word, so NO_COLOR loses no meaning.
use ratatui::style::{Color, Modifier, Style};

use crate::data::{CardState, State};

pub const TEXT: (u8, u8, u8) = (0xD4, 0xD7, 0xDC);
pub const DIM: (u8, u8, u8) = (0x8B, 0x92, 0x9C);
pub const LINE: (u8, u8, u8) = (0x3A, 0x3F, 0x47);
pub const ACCENT: (u8, u8, u8) = (0x5F, 0xAF, 0xAF);
pub const SEL_BG: (u8, u8, u8) = (0x1E, 0x2A, 0x2A);
pub const OK: (u8, u8, u8) = (0x87, 0xAF, 0x87);
pub const WARN: (u8, u8, u8) = (0xD7, 0xAF, 0x5F);
pub const DANGER: (u8, u8, u8) = (0xE0, 0x70, 0x70);

// Flow page colours (docs/design/loopview-flow.md, section 9). Only the Flow page uses these.
pub const FLOW_RUN: (u8, u8, u8) = (0x5F, 0xD7, 0xD7);
pub const FLOW_STUCK: (u8, u8, u8) = (0xFF, 0x5A, 0x5A);
pub const FLOW_AMBER: (u8, u8, u8) = (0xFF, 0xC8, 0x3D); // health level only
pub const FLOW_OWNER: (u8, u8, u8) = (0xB4, 0x8C, 0xFF); // the owner queue marker (◆), never a health colour
pub const FLOW_TEXT: (u8, u8, u8) = (0xD4, 0xD7, 0xDC);
pub const FLOW_DIM: (u8, u8, u8) = (0xC3, 0xC8, 0xD0);
pub const FLOW_LINE: (u8, u8, u8) = (0x98, 0xA1, 0xAD);
pub const FLOW_SEL: (u8, u8, u8) = (0x1F, 0x4E, 0x63);

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// False under NO_COLOR: no colour codes at all, only attributes.
    pub colour: bool,
    /// True when COLORTERM says 24-bit. Otherwise colours map to the 256-colour palette.
    pub truecolor: bool,
}

impl Theme {
    pub fn new(colour: bool, truecolor: bool) -> Theme {
        Theme { colour, truecolor }
    }

    pub fn from_env() -> Theme {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let truecolor = matches!(
            std::env::var("COLORTERM").as_deref(),
            Ok("truecolor" | "24bit")
        );
        Theme::new(!no_color, truecolor)
    }

    /// One palette colour in the depth the terminal supports (24-bit, else 256-colour).
    fn color(&self, c: (u8, u8, u8)) -> Color {
        if self.truecolor {
            Color::Rgb(c.0, c.1, c.2)
        } else {
            Color::Indexed(nearest_256(c))
        }
    }

    fn fg(&self, c: (u8, u8, u8)) -> Style {
        if !self.colour {
            return Style::default();
        }
        Style::default().fg(self.color(c))
    }

    pub fn text(&self) -> Style {
        self.fg(TEXT)
    }

    pub fn dim(&self) -> Style {
        self.fg(DIM)
    }

    pub fn line(&self) -> Style {
        self.fg(LINE)
    }

    /// Selected tab: the one accent, bold.
    pub fn tab(&self) -> Style {
        self.fg(ACCENT).add_modifier(Modifier::BOLD)
    }

    /// Selected row: a dark background with the normal text colour. Without colour, reverse video.
    pub fn selected(&self) -> Style {
        if self.colour {
            Style::default().bg(self.color(SEL_BG)).fg(self.color(TEXT))
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        }
    }

    /// Unknown is dim, not a warning: missing data is not an amber state.
    pub fn state(&self, s: State) -> Style {
        self.fg(match s {
            State::Green => OK,
            State::Amber => WARN,
            State::Red => DANGER,
            State::Unknown => DIM,
        })
    }

    pub fn card_state(&self, s: CardState) -> Style {
        match s {
            CardState::Green => self.fg(OK),
            CardState::Amber => self.fg(WARN),
            CardState::Red => self.fg(DANGER),
            CardState::Open => self.dim(),
        }
    }
}

/// Nearest entry of the xterm 256-colour palette (6x6x6 cube or the grey ramp).
pub fn nearest_256(c: (u8, u8, u8)) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| -> usize {
        (0..6)
            .min_by_key(|&i| (i32::from(LEVELS[i]) - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let dist = |a: (u8, u8, u8), b: (i32, i32, i32)| -> i32 {
        (i32::from(a.0) - b.0).pow(2)
            + (i32::from(a.1) - b.1).pow(2)
            + (i32::from(a.2) - b.2).pow(2)
    };
    let (ri, gi, bi) = (level(c.0), level(c.1), level(c.2));
    let cube_rgb = (
        i32::from(LEVELS[ri]),
        i32::from(LEVELS[gi]),
        i32::from(LEVELS[bi]),
    );
    let cube = 16 + 36 * ri as u8 + 6 * gi as u8 + bi as u8;
    let avg = (i32::from(c.0) + i32::from(c.1) + i32::from(c.2)) / 3;
    let gray_i = ((avg - 8 + 5) / 10).clamp(0, 23);
    let gray_v = 8 + 10 * gray_i;
    let gray = 232 + gray_i as u8;
    if dist(c, (gray_v, gray_v, gray_v)) < dist(c, cube_rgb) {
        gray
    } else {
        cube
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_maps_to_the_known_256_entry() {
        assert_eq!(nearest_256(ACCENT), 73);
        assert_eq!(nearest_256((0, 0, 0)), 16);
    }

    #[test]
    fn no_colour_sets_no_fg() {
        assert_eq!(Theme::new(false, true).state(State::Red).fg, None);
    }

    #[test]
    fn selected_row_uses_256_colours_without_truecolor() {
        let s = Theme::new(true, false).selected();
        assert_eq!(s.bg, Some(Color::Indexed(nearest_256(SEL_BG))));
        assert_eq!(s.fg, Some(Color::Indexed(nearest_256(TEXT))));
        let s = Theme::new(true, true).selected();
        assert_eq!(s.bg, Some(Color::Rgb(SEL_BG.0, SEL_BG.1, SEL_BG.2)));
    }

    #[test]
    fn unknown_state_is_dim_not_amber() {
        assert_eq!(State::Unknown.symbol(), "·");
        assert_eq!(
            Theme::new(true, true).state(State::Unknown).fg,
            Some(Color::Rgb(DIM.0, DIM.1, DIM.2))
        );
    }
}
