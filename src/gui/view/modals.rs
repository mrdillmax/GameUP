//! Picker and confirmation modal dialogs.

use super::*;

/// Browse local paths in a modal overlay; the filesystem-backed state lives in
/// `GuiApp`, while the window only renders rows and forwards user actions.
pub(super) fn picker_modal(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(picker) = app.picker() else {
        return;
    };
    let title = picker.mode().title();
    let directory = picker.dir().display().to_string();
    let mode = picker.mode();
    let mut filter = picker.filter().to_owned();
    let entries = picker.entries().to_vec();
    let selected = picker.selected();
    let error = picker.error().map(str::to_owned);
    let mut selected_row = None;
    let mut activate_row = false;
    let mut close = false;
    let mut choose_file = false;
    let mut choose_directory = false;

    let modal = egui::Modal::new(egui::Id::unique("gameup_path_picker"))
        .frame(
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_min_width(420.0);
            ui.set_max_width(560.0);
            ui.label(RichText::new(title).size(16.0).strong().color(theme::TEXT));
            ui.add_space(4.0);
            ui.label(
                RichText::new(directory)
                    .size(11.5)
                    .monospace()
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Filter").color(theme::TEXT_SECONDARY));
                let response = ui.add(
                    egui::TextEdit::singleline(&mut filter)
                        .desired_width(f32::INFINITY)
                        .hint_text("Type to filter files and folders"),
                );
                if response.changed() {
                    app.set_picker_filter(filter.clone());
                }
            });

            if let Some(error) = error {
                ui.add_space(6.0);
                ui.colored_label(theme::WARN, error);
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("path_picker_entries")
                .max_height(280.0)
                .show(ui, |ui| {
                    for (index, entry) in entries.iter().enumerate() {
                        let (name, color) = if entry.is_parent {
                            ("..".to_owned(), theme::TEXT_SECONDARY)
                        } else if entry.is_dir {
                            (format!("{}/", entry.name), theme::ACCENT)
                        } else {
                            (
                                format!("{}  ·  {}", entry.name, human(entry.size)),
                                theme::TEXT,
                            )
                        };
                        let response = ui.add_sized(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Button::selectable(
                                selected == index,
                                RichText::new(name).color(color),
                            ),
                        );
                        if response.clicked() {
                            selected_row = Some(index);
                        }
                        if response.double_clicked() {
                            selected_row = Some(index);
                            activate_row = true;
                        }
                    }
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if mode.is_directory() {
                    choose_directory = ui
                        .add(theme::primary_button("Choose this folder"))
                        .clicked();
                } else {
                    let can_choose = entries.get(selected).is_some_and(|entry| !entry.is_dir);
                    choose_file = ui
                        .add_enabled(can_choose, theme::primary_button("Choose"))
                        .clicked();
                }
                close = ui.add(theme::secondary_button("Cancel")).clicked();
            });
            ui.label(
                RichText::new("↑↓ navigate · Enter open/select · double-click to open")
                    .size(11.0)
                    .color(theme::TEXT_MUTED),
            );
        });

    if let Some(index) = selected_row {
        app.select_picker_index(index);
    }
    if activate_row {
        app.activate_picker_selection();
    } else if choose_directory {
        app.choose_picker_directory();
    } else if choose_file
        && let Some(entry) = entries.get(selected)
        && !entry.is_dir
    {
        app.choose_picker_path(entry.path.clone());
    } else if close || modal.should_close() {
        app.cancel_picker();
    }
}

/// Modal dialog for every confirmation (low-space risk, install replace,
/// deletion, deferred cleanup).
pub(super) fn confirm_modal(ui: &mut egui::Ui, app: &mut GuiApp, confirm: GuiConfirm) {
    let (id, title, body, yes_label) = match confirm {
        GuiConfirm::LowSpaceRisk => (
            "gameup_low_space",
            "Low-space mode",
            "Low-space mode is non-atomic: old files are removed before new ones are written, \
             and an interruption can leave the target broken. Enable it?"
                .to_string(),
            "Enable",
        ),
        GuiConfirm::InstallReplace => (
            "gameup_install_replace",
            "Replace existing directory?",
            "The target directory is not empty. Continuing will replace its contents with the \
             new install."
                .to_string(),
            "Replace",
        ),
        GuiConfirm::Deletion { count } => (
            "gameup_deletion",
            "Delete files?",
            format!(
                "{count} local file(s) are absent from the archive and will be deleted. Continue?"
            ),
            "Delete",
        ),
        GuiConfirm::Cleanup { count } => (
            "gameup_cleanup",
            "Clean deferred data?",
            format!("Remove {count} deferred cleanup item(s) now?"),
            "Clean",
        ),
    };
    let modal = egui::Modal::new(egui::Id::unique(id))
        .frame(
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_max_width(420.0);
            ui.label(RichText::new(title).size(16.0).strong().color(theme::TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(body).size(12.5).color(theme::TEXT_SECONDARY));
            ui.add_space(12.0);
            let mut clicked = None;
            ui.horizontal(|ui| {
                let yes = ui.add(theme::primary_button(yes_label));
                let cancel = ui.add(theme::secondary_button("Cancel"));
                if !yes.has_focus() && !cancel.has_focus() {
                    yes.request_focus();
                }
                if yes.clicked() {
                    clicked = Some(true);
                } else if cancel.clicked() {
                    clicked = Some(false);
                }
            });
            clicked
        });
    let mut choice = modal.inner;
    if choice.is_none() && modal.should_close() {
        choice = Some(false);
    }
    if let Some(yes) = choice {
        let command = app.state_mut().answer_confirm(yes);
        run_command(app, command);
    }
}

