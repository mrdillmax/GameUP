//! `gameup-gui`: native desktop GUI (SPEC C7, T6). One window: screens are
//! pages within it. All flow logic lives in the headless `gameup::gui` state
//! layer; this file only renders state and wires widget input to it.

use eframe::egui;
use gameup::diff::ChangeReason;
use gameup::flow::{PlanOutcome, SourceMode};
use gameup::format::{human, human_signed};
use gameup::gui::app::GuiApp;
use gameup::gui::state::{GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MENU_ITEMS};
use std::time::Duration;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([640.0, 480.0])
            .with_title("GameUP"),
        ..Default::default()
    };
    eframe::run_native(
        "GameUP",
        options,
        Box::new(|_cc| Ok(Box::new(GuiWindow::default()))),
    )
}

/// The window: owns the GUI app (state + glue) and renders its current screen.
struct GuiWindow {
    app: GuiApp,
}

impl Default for GuiWindow {
    fn default() -> Self {
        Self {
            app: GuiApp::new(GuiState::new()),
        }
    }
}

impl eframe::App for GuiWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.drain();
        match self.app.state().screen() {
            GuiScreen::Main => menu_page(ui, &mut self.app),
            GuiScreen::Setup => setup_page(ui, &mut self.app),
            GuiScreen::Options => options_page(ui, &mut self.app),
            GuiScreen::Working => working_page(ui),
            GuiScreen::Plan => plan_page(ui, &mut self.app),
            GuiScreen::Error => error_page(ui, &mut self.app),
            GuiScreen::Cleanup => placeholder_page(
                ui,
                &mut self.app,
                "Cleanup",
                "The deferred-cleanup screen arrives in a later T6 slice.",
            ),
        }
        if self.app.state().confirm() == Some(GuiConfirm::InstallReplace) {
            install_replace_modal(ui, &mut self.app);
        }
        if self.app.state().screen() == GuiScreen::Working {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.app.quit_requested() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// The main menu: one selectable row per item; clicking activates it.
fn menu_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("GameUP");
    ui.add_space(8.0);
    let selection = app.state().menu_selection();
    for (index, item) in MENU_ITEMS.iter().enumerate() {
        let response = ui.selectable_label(index == selection, item.label());
        if response.clicked() {
            app.state_mut().select(index);
            if let Some(cmd) = app.state_mut().activate() {
                app.execute(cmd);
            }
        }
    }
}

/// Source/target/prefix setup form.
fn setup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let title = match app.state().action() {
        Some(GuiAction::Install) => "Install",
        _ => "Update",
    };
    ui.heading(title);
    ui.add_space(8.0);

    let mode = app.state().source_mode();
    let mut new_mode = mode;
    ui.horizontal(|ui| {
        ui.label("Source type:");
        ui.selectable_value(&mut new_mode, SourceMode::Archive, "Local archive");
        ui.selectable_value(&mut new_mode, SourceMode::Torrent, "Torrent");
    });
    if new_mode != mode {
        app.state_mut().set_source_mode(new_mode);
    }

    ui.label(match app.state().source_mode() {
        SourceMode::Archive => "Archive path (.zip, .7z, .rar)",
        SourceMode::Torrent => "Torrent file or magnet URI",
    });
    let mut source = app.state().source_text().to_owned();
    if ui.text_edit_singleline(&mut source).changed() {
        app.state_mut().set_source_text(source);
    }

    ui.add_space(4.0);
    ui.label("Target directory (to install into or update)");
    let mut target = app.state().target_text().to_owned();
    if ui.text_edit_singleline(&mut target).changed() {
        app.state_mut().set_target_text(target);
    }

    ui.add_space(4.0);
    ui.label("Prefix (optional: keep only entries under this prefix)");
    let mut prefix = app.state().prefix_text().to_owned();
    if ui.text_edit_singleline(&mut prefix).changed() {
        app.state_mut().set_prefix_text(prefix);
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        if ui.button("Next: Options").clicked() {
            app.state_mut().open_options();
        }
    });
}

/// Options page: checkboxes, network options for torrents, and the plan button.
fn options_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Options");
    ui.add_space(8.0);
    let torrent = app.state().source_mode() == SourceMode::Torrent;
    {
        let options = app.state_mut().options_mut();
        ui.checkbox(&mut options.force_reinstall, "Force full reinstall");
        ui.checkbox(&mut options.manifest, "Record .gameup-manifest");
        ui.checkbox(
            &mut options.delete_orphans,
            "Delete local files absent from the new archive",
        );
        ui.checkbox(&mut options.low_space, "Low-space mode (non-atomic)");
        if options.low_space {
            ui.small(
                "Warning: old files are removed before new ones are written; an interruption \
                 can corrupt or lose them.",
            );
        }
        if torrent {
            ui.checkbox(&mut options.dht, "Enable DHT");
            ui.checkbox(&mut options.lsd, "Enable local peer discovery");
        }
    }
    if torrent {
        ui.add_space(4.0);
        ui.label("Extra peer addresses (whitespace-separated HOST:PORT)");
        let mut peers = app.state().options().peers_text.clone();
        if ui.text_edit_singleline(&mut peers).changed() {
            app.state_mut().set_peers_text(peers);
        }
    }

    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.colored_label(egui::Color32::RED, status);
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Check target and plan",
            _ => "Plan",
        };
        if ui.button(label).clicked() {
            let command = app.state_mut().request_plan();
            run_command(app, command);
        }
    });
}

fn working_page(ui: &mut egui::Ui) {
    ui.heading("Working...");
    ui.add_space(8.0);
    ui.spinner();
    ui.label("Planning...");
}

/// Plan review: summary, disk impact, changes, and deletion keep-selection.
fn plan_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(view) = app.state().plan_view().cloned() else {
        ui.label("No plan available.");
        return;
    };
    ui.heading("Plan");
    ui.add_space(8.0);

    match &view.outcome {
        PlanOutcome::TorrentNonZip { message } => {
            ui.label(message);
        }
        PlanOutcome::Reinstall { format, reason, .. } => {
            ui.strong(format!("Full reinstall ({format}): {reason}"));
        }
        PlanOutcome::Selective { .. } => {
            if let Some(plan) = view.outcome.plan() {
                ui.label(format!(
                    "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
                    plan.new_files(),
                    plan.modified_files(),
                    plan.delete_files.len(),
                    plan.unchanged_count,
                    plan.total_archive_entries,
                    human(plan.archive_size)
                ));
            }
        }
    }

    let Some(plan) = view.outcome.plan() else {
        ui.add_space(12.0);
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        return;
    };

    let mut disk = format!(
        "Disk impact: net {} (temporary peak {})",
        human_signed(plan.disk_accounting.net_change_bytes),
        human(plan.disk_accounting.temporary_peak_bytes)
    );
    if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
        disk.push_str(&format!(
            " - {} free of {} on target",
            human(free),
            human(total)
        ));
    }
    ui.label(disk);
    ui.add_space(8.0);

    ui.strong(format!("Changes ({})", plan.changed.len()));
    ui.push_id("plan_changes", |ui| {
        egui::ScrollArea::vertical()
            .id_salt("changes_list")
            .max_height(140.0)
            .show(ui, |ui| {
                for change in &plan.changed {
                    let tag = match change.reason {
                        ChangeReason::Missing => "NEW",
                        _ => "MODIFIED",
                    };
                    ui.label(format!(
                        "{tag} {} ({})",
                        change.path.display(),
                        human(change.uncompressed_size)
                    ));
                }
            });
    });

    ui.add_space(8.0);
    ui.strong(format!(
        "Files to delete - check ones to keep ({})",
        plan.delete_files.len()
    ));
    let mut toggles = Vec::new();
    ui.push_id("plan_deletions", |ui| {
        egui::ScrollArea::vertical()
            .id_salt("deletions_list")
            .max_height(140.0)
            .show(ui, |ui| {
                for (row, path) in plan.delete_files.iter().enumerate() {
                    let mut keep = view.keep.contains(path);
                    if ui.checkbox(&mut keep, path.display().to_string()).changed() {
                        toggles.push(row);
                    }
                }
            });
    });
    for row in toggles {
        app.state_mut().toggle_keep(row);
    }

    ui.add_space(12.0);
    if ui.button("Back").clicked() {
        app.state_mut().back();
    }
}

fn error_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Error");
    ui.add_space(8.0);
    ui.label(app.state().error_text().unwrap_or("Unknown error"));
    ui.add_space(12.0);
    if ui.button("Back").clicked() {
        app.state_mut().back();
    }
}

/// Modal dialog for installing over a non-empty target directory.
fn install_replace_modal(ui: &mut egui::Ui, app: &mut GuiApp) {
    egui::Modal::new(egui::Id::unique("gameup_install_replace")).show(ui.ctx(), |ui| {
        ui.heading("Replace existing directory?");
        ui.label(
            "The target directory is not empty. Continuing will replace its contents with the \
             new install.",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Replace").clicked() {
                let command = app.state_mut().answer_confirm(true);
                run_command(app, command);
            }
            if ui.button("Cancel").clicked() {
                app.state_mut().answer_confirm(false);
            }
        });
    });
}

fn run_command(app: &mut GuiApp, command: Option<GuiCommand>) {
    if let Some(command) = command {
        app.execute(command);
    }
}

/// A screen not implemented yet: says so and offers the way back.
fn placeholder_page(ui: &mut egui::Ui, app: &mut GuiApp, title: &str, note: &str) {
    ui.heading(title);
    ui.add_space(8.0);
    ui.label(note);
    ui.add_space(8.0);
    if ui.button("Back").clicked() {
        app.state_mut().back();
    }
}
