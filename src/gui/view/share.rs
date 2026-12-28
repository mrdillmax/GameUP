//! Share folder, exclusion tree, and share status pages.

use super::*;

pub(super) fn share_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Share folder",
        Some("Share a directory directly over BitTorrent with no temporary copy."),
    );
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Folder to share directly (no temporary copy is made)")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        let mut folder = app.state().share_folder_text().to_owned();
        let mut browse_folder = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 92.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut folder).desired_width(width));
            browse_folder = ui.add(theme::secondary_button("Browse folder")).clicked();
        });
        if app.state().share_folder_text() != folder {
            app.state_mut().set_share_folder_text(folder);
        }
        if browse_folder {
            let hint = app.state().share_folder_text().to_owned();
            app.open_picker(PickerMode::Directory, &hint, PickerDestination::ShareFolder);
        }
    });
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::WARN, status);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui.add(theme::primary_button("List files")).clicked() {
            let command = app.state_mut().request_share_list();
            run_command(app, command);
        }
    });
}

pub(super) fn share_tree_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Select files to share",
        Some("Everything is selected by default. Uncheck entries to exclude them from the share."),
    );
    let entries = app.state().share_entries().to_vec();
    let mut changes = Vec::new();
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        scrollable(ui, "share_entries", 280.0, |ui| {
            for entry in &entries {
                let mut selected = !app.state().is_share_excluded(&entry.path);
                let size = if entry.is_dir {
                    String::new()
                } else {
                    format!(" ({})", human(entry.size))
                };
                let label = format!(
                    "{} {}{}",
                    if entry.is_dir { "dir " } else { "file" },
                    entry.path,
                    size
                );
                if ui.checkbox(&mut selected, label).changed() {
                    changes.push((entry.path.clone(), !selected));
                }
            }
        });
    });
    for (path, excluded) in changes {
        app.state_mut().set_share_excluded(&path, excluded);
    }
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::WARN, status);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui.add(theme::primary_button("Start sharing")).clicked() {
            let command = app.state_mut().request_share();
            run_command(app, command);
        }
    });
}

pub(super) fn share_status_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(ui, "Sharing", Some("Live peer-to-peer share session."));
    let Some(info) = app.state().share_info().cloned() else {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Preparing share...");
            });
        });
        if let Some(status) = app.state().status() {
            ui.add_space(6.0);
            ui.colored_label(theme::WARN, status);
        }
        ui.add_space(12.0);
        if ui.add(theme::secondary_button("Stop sharing")).clicked() {
            let command = app.state_mut().request_stop_share();
            run_command(app, command);
        }
        return;
    };

    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Give the other person the one-line share code:")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(4.0);
        theme::tile().show(ui, |ui| {
            ui.set_width(ui.available_width());
            copyable_field(ui, "Share code", &info.code);
        });
        ui.add_space(8.0);
        copyable_field(ui, "Share name", &info.name);
        copyable_field(ui, "Info-hash", &info.info_hash);
        copyable_field(ui, "Peer address", &info.peer);
        copyable_field(ui, "SHA-256 fingerprint", &info.sha256);
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "Content: {} file(s), {} ({} pieces x {})",
                info.files,
                human(info.total_size),
                info.num_pieces,
                human(info.piece_length)
            ))
            .size(12.0)
            .color(theme::TEXT_SECONDARY),
        );
    });

    ui.add_space(8.0);
    theme::tile().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(status) = app.state().share_status() {
            ui.horizontal(|ui| {
                theme::badge(ui, "SEEDING", theme::OK);
                ui.label(format!(
                    "{} peer(s) connected | uploaded {} | state {}",
                    status.peers,
                    human(status.uploaded),
                    status.state
                ));
            });
        } else {
            ui.label(RichText::new("Seeding: waiting for status...").color(theme::TEXT_SECONDARY));
        }
    });

    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::WARN, status);
    }
    ui.add_space(12.0);
    if ui.add(theme::secondary_button("Stop sharing")).clicked() {
        let command = app.state_mut().request_stop_share();
        run_command(app, command);
    }
}

