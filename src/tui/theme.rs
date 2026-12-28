//! Graphite + warm-amber visual tokens for the GameUP TUI.
//!
//! Inspired by calm, modern terminal tools: neutral graphite surfaces,
//! hairline borders, one warm amber accent, and muted semantic colors.

use ratatui::style::{Color, Modifier, Style};

// Neutral graphite ramp
pub const BG: Color = Color::Rgb(17, 19, 23); // #111317
pub const SURFACE: Color = Color::Rgb(24, 27, 33); // #181B21
pub const SURFACE_RAISED: Color = Color::Rgb(31, 36, 45); // #1F242D
pub const BORDER: Color = Color::Rgb(42, 49, 61); // #2A313D

// Text roles
pub const TEXT: Color = Color::Rgb(230, 232, 236); // #E6E8EC
pub const TEXT_SECONDARY: Color = Color::Rgb(154, 162, 177); // #9AA2B1
pub const TEXT_MUTED: Color = Color::Rgb(133, 143, 159); // #858F9F

// Accent (warm amber)
pub const ACCENT: Color = Color::Rgb(224, 164, 88); // #E0A458
pub const ACCENT_BG: Color = Color::Rgb(43, 36, 26); // #2B241A
pub const ACCENT_TEXT_ON: Color = Color::Rgb(17, 19, 23); // #111317

// Semantic (toned down to sit inside the graphite ramp)
pub const OK: Color = Color::Rgb(95, 179, 131); // #5FB383
pub const WARN: Color = Color::Rgb(217, 160, 91); // #D9A05B
pub const ERR: Color = Color::Rgb(217, 107, 107); // #D96B6B

// Reusable styles
pub const BASE: Style = Style::new().bg(BG).fg(TEXT);
pub const BAR: Style = Style::new().bg(SURFACE).fg(TEXT_SECONDARY);
pub const TITLE_BRAND: Style = Style::new()
    .bg(SURFACE)
    .fg(TEXT)
    .add_modifier(Modifier::BOLD);
pub const TITLE_MARK: Style = Style::new()
    .bg(SURFACE)
    .fg(ACCENT)
    .add_modifier(Modifier::BOLD);
pub const TITLE_CRUMB: Style = Style::new().bg(SURFACE).fg(TEXT_MUTED);
pub const TITLE_SCREEN: Style = Style::new().bg(SURFACE).fg(ACCENT);

pub const PLAIN: Style = Style::new().bg(BG).fg(TEXT);
pub const SECONDARY: Style = Style::new().bg(BG).fg(TEXT_SECONDARY);
pub const MUTED: Style = Style::new().bg(BG).fg(TEXT_MUTED);
pub const HEADER: Style = Style::new().bg(BG).fg(TEXT).add_modifier(Modifier::BOLD);
pub const SELECT: Style = Style::new()
    .bg(ACCENT_BG)
    .fg(ACCENT)
    .add_modifier(Modifier::BOLD);
pub const INPUT: Style = Style::new().bg(SURFACE_RAISED).fg(TEXT);
pub const TAB_ACTIVE: Style = Style::new()
    .bg(SURFACE_RAISED)
    .fg(ACCENT)
    .add_modifier(Modifier::BOLD);
pub const TAB_INACTIVE: Style = Style::new().bg(BG).fg(TEXT_MUTED);

pub const BTN_PRIMARY: Style = Style::new()
    .bg(ACCENT)
    .fg(ACCENT_TEXT_ON)
    .add_modifier(Modifier::BOLD);
pub const BTN_SECONDARY: Style = Style::new().bg(SURFACE_RAISED).fg(TEXT_SECONDARY);

pub const BADGE_OK: Style = Style::new().bg(BG).fg(OK).add_modifier(Modifier::BOLD);
pub const BADGE_WARN: Style = Style::new().bg(BG).fg(WARN).add_modifier(Modifier::BOLD);
pub const BADGE_ERR: Style = Style::new().bg(BG).fg(ERR).add_modifier(Modifier::BOLD);

pub const GAUGE_FILLED: Style = Style::new().bg(BG).fg(ACCENT);
pub const GAUGE_EMPTY: Style = Style::new().bg(BG).fg(BORDER);

pub const MODAL_SURFACE: Style = Style::new().bg(SURFACE).fg(TEXT);
pub const MODAL_BORDER: Style = Style::new().bg(SURFACE).fg(WARN);
pub const STATUS_BAR: Style = Style::new().bg(SURFACE).fg(TEXT_MUTED);
pub const STATUS_TEXT: Style = Style::new().bg(SURFACE).fg(ACCENT);
pub const BORDER_LINE: Style = Style::new().bg(BG).fg(BORDER);
