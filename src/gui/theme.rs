//! Graphite + warm-amber design system for the GameUP desktop GUI.
//!
//! Mirrors the TUI palette so both front-ends share one visual identity:
//! calm neutral surfaces, thin hairline borders, a single warm amber accent,
//! and muted semantic colors.

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke};

// Neutral graphite ramp
pub const BG: Color32 = Color32::from_rgb(17, 19, 23); // #111317
pub const SURFACE: Color32 = Color32::from_rgb(24, 27, 33); // #181B21
pub const SURFACE_RAISED: Color32 = Color32::from_rgb(31, 36, 45); // #1F242D
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(38, 44, 55); // #262C37
pub const BORDER: Color32 = Color32::from_rgb(42, 49, 61); // #2A313D

// Text roles
pub const TEXT: Color32 = Color32::from_rgb(230, 232, 236); // #E6E8EC
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 162, 177); // #9AA2B1
pub const TEXT_MUTED: Color32 = Color32::from_rgb(133, 143, 159); // #858F9F

// Accent (warm amber)
pub const ACCENT: Color32 = Color32::from_rgb(224, 164, 88); // #E0A458
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(235, 180, 110); // #EBB46E
pub const ACCENT_BG: Color32 = Color32::from_rgb(43, 36, 26); // #2B241A
pub const ACCENT_TEXT_ON: Color32 = Color32::from_rgb(17, 19, 23); // #111317

// Semantic (toned down to sit inside the graphite ramp)
pub const OK: Color32 = Color32::from_rgb(95, 179, 131); // #5FB383
pub const WARN: Color32 = Color32::from_rgb(217, 160, 91); // #D9A05B
pub const ERR: Color32 = Color32::from_rgb(217, 107, 107); // #D96B6B

/// Install the GameUP dark graphite theme on `ctx`.
pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = BG;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = SURFACE_RAISED;
    visuals.faint_bg_color = SURFACE;

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0, BORDER);

    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = ERR;

    visuals.selection.bg_fill = ACCENT_BG;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    // Noninteractive widgets (labels, separators)
    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive controls
    visuals.widgets.inactive.bg_fill = SURFACE_RAISED;
    visuals.widgets.inactive.weak_bg_fill = SURFACE_RAISED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    // Hovered controls
    visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    // Active / pressed controls
    visuals.widgets.active.bg_fill = ACCENT_BG;
    visuals.widgets.active.weak_bg_fill = ACCENT_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    // Open combo/popup controls
    visuals.widgets.open.bg_fill = SURFACE_HOVER;
    visuals.widgets.open.weak_bg_fill = SURFACE_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.indent = 14.0;
    style.spacing.interact_size = egui::vec2(36.0, 22.0);
    ctx.set_global_style(style);
}

/// Quiet card surface with a thin hairline border.
pub fn card() -> Frame {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
}

/// Raised inner surface (e.g. copyable share code or metric tile).
pub fn tile() -> Frame {
    Frame::new()
        .fill(SURFACE_RAISED)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 5))
}

/// Page title in the workspace header.
pub fn page_title(ui: &mut egui::Ui, title: &str, subtitle: Option<&str>) {
    ui.label(RichText::new(title).size(18.0).strong().color(TEXT));
    if let Some(sub) = subtitle {
        ui.label(RichText::new(sub).size(12.0).color(TEXT_SECONDARY));
    }
    ui.add_space(2.0);
}

/// Section header inside a card.
pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(13.0).strong().color(TEXT));
}

/// Primary amber action button.
pub fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).strong().color(ACCENT_TEXT_ON))
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT))
        .corner_radius(CornerRadius::same(6))
}

/// Secondary neutral action button.
pub fn secondary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(TEXT_SECONDARY))
        .fill(SURFACE_RAISED)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
}

/// Small semantic tag label (`NEW`, `MODIFIED`, `OK`, etc.).
pub fn badge(ui: &mut egui::Ui, label: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.0).strong().color(color));
        });
}

/// Compact key/value metric tile for the Disk impact block.
pub fn metric_tile(ui: &mut egui::Ui, label: &str, value: &str, value_color: Color32) {
    tile().show(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(label).size(11.0).color(TEXT_MUTED));
            ui.label(RichText::new(value).size(14.5).strong().color(value_color));
        });
    });
}
