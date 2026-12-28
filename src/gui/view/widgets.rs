//! Reusable rendering widgets and cards.

use super::*;

/// A vertical scroll area that is also keyboard-scrollable: Tab focuses it
/// (drawing a focus outline), and ArrowUp/Down, PageUp/Down, Home, End move
/// the view. The mouse wheel and drag keep working as usual.
pub(super) fn scrollable(
    ui: &mut egui::Ui,
    id_salt: &str,
    max_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    enum Command {
        By(f32),
        To(f32),
    }

    let focus_id = ui.make_persistent_id(("scroller", id_salt));
    let pending_id = focus_id.with("pending");
    let mut area = egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .max_height(max_height);
    if let Some(target) = ui.data_mut(|d| d.remove_temp::<f32>(pending_id)) {
        area = area.vertical_scroll_offset(target);
    }
    let output = area.show(ui, add_contents);
    let response = ui.interact(
        output.inner_rect,
        focus_id,
        egui::Sense::focusable_noninteractive(),
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            output.inner_rect,
            4.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }

    let offset = output.state.clamped_offset().y;
    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    if max_offset > 0.0 && (response.has_focus() || response.hovered()) {
        let page = (output.inner_rect.height() * 0.8).max(1.0);
        let line = ui.text_style_height(&egui::TextStyle::Body).max(16.0);
        let mut command = None;
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                command = Some(Command::By(line));
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                command = Some(Command::By(-line));
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown) {
                command = Some(Command::By(page));
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp) {
                command = Some(Command::By(-page));
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Home) {
                command = Some(Command::To(0.0));
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::End) {
                command = Some(Command::To(max_offset));
            }
        });
        if let Some(command) = command {
            let target = match command {
                Command::By(delta) => (offset + delta).clamp(0.0, max_offset),
                Command::To(target) => target.clamp(0.0, max_offset),
            };
            ui.data_mut(|d| d.insert_temp(pending_id, target));
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn disk_impact_card(
    ui: &mut egui::Ui,
    net: i64,
    peak: u64,
    history: Option<u64>,
    free: Option<u64>,
    total: Option<u64>,
    extra: Option<String>,
) {
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_title(ui, "Disk impact");
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let net_color = if net > 0 { theme::WARN } else { theme::OK };
            theme::metric_tile(ui, "Net change", &human_signed(net), net_color);
            theme::metric_tile(ui, "Temporary peak", &human(peak), theme::TEXT);
            if let (Some(free_b), Some(total_b)) = (free, total) {
                theme::metric_tile(
                    ui,
                    "Free on target",
                    &format!("{} / {}", human(free_b), human(total_b)),
                    theme::TEXT_SECONDARY,
                );
            }
            if let Some(hist_b) = history {
                theme::metric_tile(ui, "History cost", &human(hist_b), theme::WARN);
            }
        });
        if let Some(detail) = extra {
            ui.add_space(4.0);
            ui.label(
                RichText::new(detail)
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
        }
    });
}

pub(super) fn copyable_field(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(theme::TEXT_MUTED));
        if ui.add(theme::secondary_button("Copy")).clicked() {
            ui.ctx().copy_text(value.to_string());
        }
    });
    ui.add(
        egui::Label::new(
            RichText::new(value)
                .size(12.0)
                .monospace()
                .color(theme::TEXT),
        )
        .wrap(),
    );
}

