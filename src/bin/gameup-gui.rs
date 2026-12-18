//! `gameup-gui`: native desktop GUI (SPEC C7, T6). One window: screens are
//! pages within it. All flow logic lives in the headless `gameup::gui` state
//! layer; this file only renders state and wires widget input to it.

use eframe::egui;
use gameup::diff::ChangeReason;
use gameup::flow::{PlanOutcome, SourceMode};
use gameup::format::{human, human_signed};
use gameup::gui::app::GuiApp;
use gameup::gui::state::{
    GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MENU_ITEMS, WorkPhase,
};
use gameup::settings::AppSettings;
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
        let mut state = GuiState::new();
        // Settings: the post-run completion prompt is opt-in.
        if let Ok(settings) = AppSettings::load_optional(&AppSettings::default_path()) {
            state.set_completion_prompt(settings.completion_prompt);
        }
        Self {
            app: GuiApp::new(state),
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
            GuiScreen::Working => working_page(ui, self.app.state()),
            GuiScreen::Plan => plan_page(ui, &mut self.app),
            GuiScreen::Result => result_page(ui, &mut self.app),
            GuiScreen::CompletionPrompt => completion_prompt_page(ui, &mut self.app),
            GuiScreen::Error => error_page(ui, &mut self.app),
            GuiScreen::Cleanup => cleanup_page(ui, &mut self.app),
        }
        if let Some(confirm) = self.app.state().confirm() {
            confirm_modal(ui, &mut self.app, confirm);
        }
        if self.app.is_busy() || self.app.state().screen() == GuiScreen::Working {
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
    if let Some(status) = app.state().status() {
        ui.add_space(12.0);
        ui.label(status);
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
    }
    let mut low_space = app.state().options().low_space;
    if ui
        .checkbox(&mut low_space, "Low-space mode (non-atomic)")
        .changed()
    {
        app.state_mut().request_low_space(low_space);
    }
    if app.state().options().low_space {
        ui.small(
            "Warning: old files are removed before new ones are written; an interruption \
             can corrupt or lose them.",
        );
    }
    {
        let options = app.state_mut().options_mut();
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

fn working_page(ui: &mut egui::Ui, state: &GuiState) {
    let working = state.working();
    let phase = match working.phase {
        WorkPhase::Planning => "Planning...",
        WorkPhase::Running => "Running...",
    };
    ui.heading("Working...");
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spinner();
        let status = match &working.status_line {
            Some(line) => format!("{phase} - {line}"),
            None => phase.to_string(),
        };
        ui.label(status);
    });
    ui.add_space(8.0);
    ui.label(working.progress_label());
    ui.add(egui::ProgressBar::new(working.ratio() as f32).show_percentage());
    if let Some(current) = &working.current_file {
        ui.label(format!("current: {current}"));
    }
    if let Some(status) = state.status() {
        ui.label(status);
    }
    ui.add_space(8.0);
    egui::ScrollArea::vertical()
        .id_salt("working_log")
        .max_height(260.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for line in &working.log {
                ui.small(line);
            }
        });
}

/// Plan review: summary, disk impact, changes, deletion keep-selection, and
/// the run button.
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

    if let Some(plan) = view.outcome.plan() {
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
        ui.add_space(4.0);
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
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Run install",
            _ => "Run update",
        };
        if ui.button(label).clicked() {
            let command = app.state_mut().request_run();
            run_command(app, command);
        }
    });
}

fn result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(result) = app.state().result().cloned() else {
        ui.label("No result available.");
        return;
    };
    ui.heading(&result.title);
    ui.add_space(8.0);
    for line in &result.lines {
        ui.label(line);
    }
    ui.add_space(12.0);
    if ui.button("OK").clicked() {
        app.state_mut().dismiss_result();
    }
}

fn completion_prompt_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Work data");
    ui.add_space(8.0);
    ui.label("Temporary work data from this run:");
    ui.label("Clean it now, or keep it for later cleanup?");
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new("Clean now"))
            .clicked()
        {
            let command = app.state_mut().request_clean_work();
            run_command(app, command);
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Keep for later"))
            .clicked()
        {
            let command = app.state_mut().request_defer_work();
            run_command(app, command);
        }
    });
}

fn cleanup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Cleanup");
    ui.add_space(8.0);
    ui.strong("Deferred cleanup items:");
    let items = app.state().cleanup_items().to_vec();
    if items.is_empty() {
        ui.label("No deferred cleanup data.");
    } else {
        egui::ScrollArea::vertical()
            .id_salt("cleanup_items")
            .max_height(260.0)
            .show(ui, |ui| {
                for item in &items {
                    ui.label(item.display().to_string());
                }
            });
    }
    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.label(status);
    }
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Clean now"))
            .clicked()
        {
            app.state_mut().request_cleanup();
        }
    });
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

/// Modal dialog for every confirmation (low-space risk, install replace,
/// deletion, deferred cleanup).
fn confirm_modal(ui: &mut egui::Ui, app: &mut GuiApp, confirm: GuiConfirm) {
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
    egui::Modal::new(egui::Id::unique(id)).show(ui.ctx(), |ui| {
        ui.heading(title);
        ui.label(body);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(yes_label).clicked() {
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
