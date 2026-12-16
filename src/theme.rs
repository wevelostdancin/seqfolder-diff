//! Colours and type for SeqFolder Diff.
//!
//! A pale, cool paper surface with a deep pine “ink” rail; the accent is a dark sequencer
//! teal. The rail keeps its own dark theme in both appearances, so the frame of the app reads
//! the same in light and dark mode.

use cpui::{Color, Theme};

/// The light appearance: cool paper, ink text, teal accent.
pub fn light() -> Theme {
    Theme {
        background: Color::hex(0xF3F5F2),
        foreground: Color::hex(0x17231F),
        surface: Color::hex(0xFFFFFF),
        muted: Color::hex(0xE8EDE9),
        muted_foreground: Color::hex(0x4E6059),
        border: Color::hex(0xD5DDD9),
        border_strong: Color::hex(0xADBBB5),
        accent: Color::hex(0x0E6B57),
        accent_hover: Color::hex(0x0B5A4A),
        accent_active: Color::hex(0x084A3D),
        accent_foreground: Color::hex(0xFFFFFF),
        secondary: Color::hex(0xE3E9E5),
        secondary_foreground: Color::hex(0x17231F),
        danger: Color::hex(0xB3261E),
        danger_hover: Color::hex(0x971F19),
        danger_active: Color::hex(0x7D1914),
        danger_foreground: Color::hex(0xFFFFFF),
        success: Color::hex(0x1A7F5A),
        success_foreground: Color::hex(0xFFFFFF),
        warning: Color::hex(0x9A5B08),
        warning_foreground: Color::hex(0xFFFFFF),
        ring: Color::hex(0x0E6B57).alpha(0.32),
        shadow: Color::hex(0x0A1F18).alpha(0.08),
        scrim: Color::hex(0x08120F).alpha(0.38),
        tooltip: Color::hex(0x17231F),
        tooltip_foreground: Color::hex(0xF4F7F5),
        selection: Color::hex(0x0E6B57).alpha(0.20),
        font_size_sm: 12.0,
        ..Theme::light()
    }
}

/// The dark appearance: near-black green with a light teal accent.
pub fn dark() -> Theme {
    Theme {
        background: Color::hex(0x0C1311),
        foreground: Color::hex(0xE6EEEA),
        surface: Color::hex(0x131C19),
        muted: Color::hex(0x1B2924),
        muted_foreground: Color::hex(0x9DB0A8),
        border: Color::hex(0x26352F),
        border_strong: Color::hex(0x3C4E47),
        accent: Color::hex(0x55C7A9),
        accent_hover: Color::hex(0x70D6BA),
        accent_active: Color::hex(0x43B394),
        accent_foreground: Color::hex(0x06251E),
        secondary: Color::hex(0x22312B),
        secondary_foreground: Color::hex(0xE6EEEA),
        danger: Color::hex(0xF07A72),
        danger_hover: Color::hex(0xF58F88),
        danger_active: Color::hex(0xE2645D),
        danger_foreground: Color::hex(0x2C0806),
        success: Color::hex(0x46C08C),
        success_foreground: Color::hex(0x042018),
        warning: Color::hex(0xE2A445),
        warning_foreground: Color::hex(0x291A05),
        ring: Color::hex(0x55C7A9).alpha(0.45),
        shadow: Color::hex(0x000000).alpha(0.45),
        scrim: Color::hex(0x000000).alpha(0.62),
        tooltip: Color::hex(0xE6EEEA),
        tooltip_foreground: Color::hex(0x101815),
        selection: Color::hex(0x55C7A9).alpha(0.30),
        font_size_sm: 12.0,
        ..Theme::dark()
    }
}

/// The left rail, always dark: deep pine, light text, a bright mint accent.
pub fn rail() -> Theme {
    Theme {
        background: Color::hex(0x0F201C),
        foreground: Color::hex(0xEAF3EE),
        surface: Color::hex(0x173029),
        muted: Color::hex(0x234238),
        muted_foreground: Color::hex(0xA9C0B7),
        border: Color::hex(0x27463D),
        border_strong: Color::hex(0x3A5A50),
        accent: Color::hex(0x6BD8BC),
        accent_hover: Color::hex(0x84E0C8),
        accent_active: Color::hex(0x53C5A7),
        accent_foreground: Color::hex(0x05221B),
        secondary: Color::hex(0x1F3A32),
        secondary_foreground: Color::hex(0xEAF3EE),
        danger: Color::hex(0xF08A80),
        danger_hover: Color::hex(0xF4A09A),
        danger_active: Color::hex(0xE2746A),
        danger_foreground: Color::hex(0x2C0806),
        success: Color::hex(0x57C997),
        success_foreground: Color::hex(0x05221B),
        warning: Color::hex(0xE8B260),
        warning_foreground: Color::hex(0x2B1D04),
        ring: Color::hex(0x6BD8BC).alpha(0.40),
        shadow: Color::hex(0x000000).alpha(0.35),
        scrim: Color::hex(0x000000).alpha(0.62),
        tooltip: Color::hex(0xEAF3EE),
        tooltip_foreground: Color::hex(0x0F201C),
        selection: Color::hex(0x6BD8BC).alpha(0.24),
        ..Theme::dark()
    }
}
