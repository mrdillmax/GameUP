//! egui rendering for the native desktop GUI (SPEC C7, T6).
//!
//! One window: screens are pages within it and confirmations are modal
//! dialogs. All flow logic lives in the headless [`super::state`] layer; this
//! module only renders state and wires widget input to it. It is kept in the
//! library so the same rendering code can be exercised headlessly in tests
//! with an `egui::Context` and no display.

use super::app::GuiApp;
use super::state::{GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MENU_ITEMS, WorkPhase};
use crate::diff::ChangeReason;
use crate::flow::{Action, PlanOutcome, SourceMode};
use crate::format::{human, human_signed};
use crate::settings::AppSettings;
use crate::share::ShareChangeReason;
use eframe::egui;
use std::time::Duration;

/// The window: owns the GUI app (state + glue) and renders its current screen.
pub struct GuiWindow {
    app: GuiApp,
}

impl Default for GuiWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiWindow {
    /// Build the window and load the persisted settings (currently the opt-in
    /// post-run completion prompt).
    pub fn new() -> Self {
        let mut state = GuiState::new();
        if let Ok(settings) = AppSettings::load_optional(&AppSettings::default_path()) {
            state.set_completion_prompt(settings.completion_prompt);
            state.set_network_options(
                settings.download_limit_kib,
                settings.upload_limit_kib,
                settings.max_connections,
                settings.listen_port,
            );
        }
        Self {
            app: GuiApp::new(state),
        }
    }

    /// Build the window around an explicit state, without touching settings
    /// on disk. Used by headless tests.
    pub fn with_state(state: GuiState) -> Self {
        Self {
            app: GuiApp::new(state),
        }
    }

    pub fn app(&self) -> &GuiApp {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut GuiApp {
        &mut self.app
    }

    /// Render and drive one frame.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.app.drain();
        screen_keys(ui, &mut self.app);
        match self.app.state().screen() {
            GuiScreen::Main => menu_page(ui, &mut self.app),
            GuiScreen::Setup => setup_page(ui, &mut self.app),
            GuiScreen::Profiles => profiles_page(ui, &mut self.app),
            GuiScreen::Options => options_page(ui, &mut self.app),
            GuiScreen::Working => working_page(ui, self.app.state()),
            GuiScreen::Plan => plan_page(ui, &mut self.app),
            GuiScreen::Result => result_page(ui, &mut self.app),
            GuiScreen::CompletionPrompt => completion_prompt_page(ui, &mut self.app),
            GuiScreen::Error => error_page(ui, &mut self.app),
            GuiScreen::Cleanup => cleanup_page(ui, &mut self.app),
            GuiScreen::Share => share_page(ui, &mut self.app),
            GuiScreen::ShareTree => share_tree_page(ui, &mut self.app),
            GuiScreen::ShareStatus => share_status_page(ui, &mut self.app),
            GuiScreen::VerifyResult => verify_result_page(ui, &mut self.app),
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

fn escape_pressed(ui: &mut egui::Ui) -> bool {
    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

/// Enter/Space activate a screen's default action only when no widget has
/// keyboard focus; a focused widget receives the key through egui instead.
fn default_activate_pressed(ui: &mut egui::Ui, focused: bool) -> bool {
    !focused
        && ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
        })
}

/// Screen-level keyboard controls that complement egui's built-in Tab focus
/// traversal and Space/Enter activation of focused widgets. Ignored while a
/// confirmation modal is open, so the modal owns Escape/Enter.
fn screen_keys(ui: &mut egui::Ui, app: &mut GuiApp) {
    if app.state().confirm().is_some() {
        return;
    }
    let focused = ui.memory(|m| m.focused().is_some());
    match app.state().screen() {
        GuiScreen::Main => {
            let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
            let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
            if down || up {
                app.state_mut().move_selection(if down { 1 } else { -1 });
                // Arrow navigation moves the menu selection, so drop any
                // row focus left over from a click or Tab; Enter then
                // activates the newly selected row.
                if let Some(id) = ui.memory(|m| m.focused()) {
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
            } else if default_activate_pressed(ui, focused)
                && let Some(command) = app.state_mut().activate()
            {
                app.execute(command);
            }
        }
        GuiScreen::Profiles => {
            let escape = escape_pressed(ui);
            let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
            let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
            let verify_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::V));
            let enter = !focused
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if escape {
                app.state_mut().back();
            } else if down {
                app.state_mut().move_profile_selection(1);
                if let Some(id) = ui.memory(|m| m.focused()) {
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
            } else if up {
                app.state_mut().move_profile_selection(-1);
                if let Some(id) = ui.memory(|m| m.focused()) {
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
            } else if verify_key || enter {
                let action = if verify_key {
                    Action::Verify
                } else {
                    Action::Update
                };
                let command = app.state_mut().activate_profile(action);
                run_command(app, command);
            }
        }
        GuiScreen::Setup
        | GuiScreen::Options
        | GuiScreen::Plan
        | GuiScreen::Cleanup
        | GuiScreen::Share
        | GuiScreen::ShareTree
        | GuiScreen::Error => {
            let escape = escape_pressed(ui);
            let enter =
                app.state().screen() == GuiScreen::Error && default_activate_pressed(ui, focused);
            if escape || enter {
                app.state_mut().back();
            }
        }
        GuiScreen::ShareStatus => {
            if escape_pressed(ui) {
                let command = app.state_mut().request_stop_share();
                run_command(app, command);
            }
        }
        GuiScreen::VerifyResult => {
            if escape_pressed(ui) {
                app.state_mut().dismiss_verify_result();
            } else if default_activate_pressed(ui, focused) {
                let command = if app.state().verify_can_repair() {
                    app.state_mut().request_repair_verify()
                } else {
                    app.state_mut().dismiss_verify_result();
                    None
                };
                run_command(app, command);
            }
        }
        GuiScreen::Result => {
            if default_activate_pressed(ui, focused) {
                app.state_mut().dismiss_result();
            }
        }
        GuiScreen::CompletionPrompt => {
            let escape = escape_pressed(ui);
            let enter = default_activate_pressed(ui, focused);
            if escape || enter {
                // The safe choice, matching the TUI: keep for later cleanup.
                let command = app.state_mut().request_defer_work();
                run_command(app, command);
            }
        }
        GuiScreen::Working => {}
    }
}

/// A vertical scroll area that is also keyboard-scrollable: Tab focuses it
/// (drawing a focus outline), and ArrowUp/Down, PageUp/Down, Home, End move
/// the view. The mouse wheel and drag keep working as usual.
fn scrollable(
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
            2.0,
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
        Some(GuiAction::Verify) => "Verify",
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
        ui.selectable_value(&mut new_mode, SourceMode::ShareCode, "Share code");
    });
    if new_mode != mode {
        app.state_mut().set_source_mode(new_mode);
    }

    ui.label(match app.state().source_mode() {
        SourceMode::Archive => "Archive path (.zip, .7z, .rar)",
        SourceMode::Torrent => "Torrent file or magnet URI",
        SourceMode::ShareCode => "Copyable share code (gameup://share/1/...)",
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
/// Saved profiles page: list rows, open the selected profile for update or
/// verify, and go back.
fn profiles_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Profiles");
    ui.add_space(8.0);
    let profiles = app.state().profiles().to_vec();
    let selected = app.state().profile_selection();
    if profiles.is_empty() {
        ui.label("No saved profiles. Save one with `gameup profile save ...`.");
    } else {
        scrollable(ui, "profiles_list", 260.0, |ui| {
            for (index, profile) in profiles.iter().enumerate() {
                let text = format!(
                    "{}  -  {} -> {}",
                    profile.name,
                    profile.source.text(),
                    profile.target_dir.display()
                );
                if ui.selectable_label(index == selected, text).clicked() {
                    app.state_mut().select_profile(index);
                }
            }
        });
    }
    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.label(status);
    }
    ui.add_space(12.0);
    let has_profiles = !profiles.is_empty();
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(has_profiles, egui::Button::new("Open for update"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Update);
            run_command(app, command);
        }
        if ui
            .add_enabled(has_profiles, egui::Button::new("Verify"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Verify);
            run_command(app, command);
        }
    });
}

fn options_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Options");
    ui.add_space(8.0);
    let torrent = matches!(
        app.state().source_mode(),
        SourceMode::Torrent | SourceMode::ShareCode
    );
    let share_code = app.state().source_mode() == SourceMode::ShareCode;
    let verify = app.state().action() == Some(GuiAction::Verify);
    if !verify {
        {
            let options = app.state_mut().options_mut();
            if !share_code {
                ui.checkbox(&mut options.force_reinstall, "Force full reinstall");
            }
            ui.checkbox(&mut options.manifest, "Record .gameup-manifest");
            ui.checkbox(
                &mut options.history,
                "Keep rollback history (opt-in, stores old files)",
            );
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
    }
    if !share_code {
        let options = app.state_mut().options_mut();
        ui.label("Include filters (whitespace-separated globs, opt-in)");
        ui.text_edit_singleline(&mut options.include_filters_text);
        ui.label("Exclude filters (whitespace-separated globs, opt-in)");
        ui.text_edit_singleline(&mut options.exclude_filters_text);
        if !options.include_filters_text.trim().is_empty()
            || !options.exclude_filters_text.trim().is_empty()
        {
            ui.small(format!("Warning: {}", crate::filter::PARTIAL_WARNING));
        }
    }
    {
        let options = app.state_mut().options_mut();
        if torrent {
            ui.checkbox(&mut options.dht, "Enable DHT");
            ui.checkbox(&mut options.lsd, "Enable local peer discovery");
            ui.horizontal(|ui| {
                ui.label("Download limit (KiB/s, 0 = unlimited)");
                ui.add(egui::DragValue::new(&mut options.download_limit_kib));
            });
            ui.horizontal(|ui| {
                ui.label("Upload limit (KiB/s, 0 = unlimited)");
                ui.add(egui::DragValue::new(&mut options.upload_limit_kib));
            });
            ui.horizontal(|ui| {
                ui.label("Max connections (0 = default)");
                ui.add(egui::DragValue::new(&mut options.max_connections));
            });
            ui.horizontal(|ui| {
                ui.label("Listen port (0 = auto)");
                ui.add(egui::DragValue::new(&mut options.listen_port).range(0..=65535));
            });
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
        let verify = app.state().action() == Some(GuiAction::Verify);
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Check target and plan",
            Some(GuiAction::Verify) => "Verify target",
            _ => "Plan",
        };
        if ui.button(label).clicked() {
            let command = if verify {
                app.state_mut().request_verify()
            } else {
                app.state_mut().request_plan()
            };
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
    scrollable(ui, "working_log", 260.0, |ui| {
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
    if let Some(sha256) = view.outcome.sha256() {
        ui.add_space(4.0);
        copyable_field(ui, "SHA-256 fingerprint", sha256);
    }
    ui.add_space(8.0);

    match &view.outcome {
        PlanOutcome::TorrentNonZip { message } => {
            ui.label(message);
        }
        PlanOutcome::Reinstall { plan, format, reason } => {
            ui.strong(format!("Full reinstall ({format}): {reason}"));
            if plan.filters.is_active() {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    format!(
                        "Effective filter: {} | Warning: {}",
                        plan.filters.describe(),
                        crate::filter::PARTIAL_WARNING
                    ),
                );
            }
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
                if plan.filters.is_active() {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!(
                            "Effective filter: {} | Warning: {}",
                            plan.filters.describe(),
                            crate::filter::PARTIAL_WARNING
                        ),
                    );
                }
            }
        }
        PlanOutcome::Share(share) => {
            ui.label(format!(
                "Share {}: {} file(s) to write, {} deleted, {} unchanged ({} file(s), {})",
                share.meta.name,
                share.changed.len(),
                share.delete_list.files.len(),
                share.unchanged_count,
                share.meta.files.len(),
                human(share.meta.total_size)
            ));
            let mut disk = format!(
                "Disk impact: net {} (temporary peak {}) - {} piece(s) to download ({}), {} reused",
                human_signed(share.disk_accounting.net_change_bytes),
                human(share.disk_accounting.temporary_peak_bytes),
                share.pieces_needed.len(),
                human(share.bytes_to_download),
                share.pieces_reused
            );
            if share.history_enabled {
                disk.push_str(&format!(" - history {}", human(share.history_bytes)));
            }
            if let (Some(free), Some(total)) = (share.free_disk_bytes, share.disk_total_bytes) {
                disk.push_str(&format!(
                    " - {} free of {} on target",
                    human(free),
                    human(total)
                ));
            }
            ui.add_space(4.0);
            ui.label(disk);
            ui.add_space(8.0);

            ui.strong(format!("Changes ({})", share.changed.len()));
            ui.push_id("plan_changes", |ui| {
                scrollable(ui, "changes_list", 140.0, |ui| {
                    for change in &share.changed {
                        let tag = match change.reason {
                            ShareChangeReason::Missing => "NEW",
                            _ => "MODIFIED",
                        };
                        ui.label(format!(
                            "{tag} {} ({})",
                            change.path.display(),
                            human(change.size)
                        ));
                    }
                });
            });

            ui.add_space(8.0);
            ui.strong(format!(
                "Files to delete - check ones to keep ({})",
                share.delete_list.files.len()
            ));
            let mut toggles = Vec::new();
            ui.push_id("plan_deletions", |ui| {
                scrollable(ui, "deletions_list", 140.0, |ui| {
                    for (row, path) in share.delete_list.files.iter().enumerate() {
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
    }

    if let Some(plan) = view.outcome.plan() {
        let mut disk = format!(
            "Disk impact: net {} (temporary peak {})",
            human_signed(plan.disk_accounting.net_change_bytes),
            human(plan.disk_accounting.temporary_peak_bytes)
        );
        if plan.history_enabled {
            disk.push_str(&format!(" - history {}", human(plan.history_bytes)));
        }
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
            scrollable(ui, "changes_list", 140.0, |ui| {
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
            scrollable(ui, "deletions_list", 140.0, |ui| {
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

fn copyable_field(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(value.to_string());
        }
    });
    ui.add(egui::Label::new(egui::RichText::new(value).monospace()).wrap());
}

fn share_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Share folder");
    ui.add_space(8.0);
    ui.label("Folder to share directly (no temporary copy is made)");
    let mut folder = app.state().share_folder_text().to_owned();
    if ui.text_edit_singleline(&mut folder).changed() {
        app.state_mut().set_share_folder_text(folder);
    }
    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.label(status);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        if ui.button("List files").clicked() {
            let command = app.state_mut().request_share_list();
            run_command(app, command);
        }
    });
}

fn share_tree_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Select files to share");
    ui.add_space(8.0);
    ui.label("Everything is selected by default. Uncheck entries to exclude them from the share.");
    let entries = app.state().share_entries().to_vec();
    let mut changes = Vec::new();
    scrollable(ui, "share_entries", 260.0, |ui| {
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
    for (path, excluded) in changes {
        app.state_mut().set_share_excluded(&path, excluded);
    }
    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.label(status);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Back").clicked() {
            app.state_mut().back();
        }
        if ui.button("Start sharing").clicked() {
            let command = app.state_mut().request_share();
            run_command(app, command);
        }
    });
}

fn share_status_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    ui.heading("Sharing");
    ui.add_space(8.0);
    let Some(info) = app.state().share_info().cloned() else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Preparing share...");
        });
        if let Some(status) = app.state().status() {
            ui.add_space(4.0);
            ui.label(status);
        }
        ui.add_space(12.0);
        if ui.button("Stop sharing").clicked() {
            let command = app.state_mut().request_stop_share();
            run_command(app, command);
        }
        return;
    };
    ui.label("Give the other person the one-line share code:");
    copyable_field(ui, "Share code", &info.code);
    copyable_field(ui, "Share name", &info.name);
    copyable_field(ui, "Info-hash", &info.info_hash);
    copyable_field(ui, "Peer address", &info.peer);
    copyable_field(ui, "SHA-256 fingerprint", &info.sha256);
    ui.label(format!(
        "Content: {} file(s), {} ({} pieces x {})",
        info.files,
        human(info.total_size),
        info.num_pieces,
        human(info.piece_length)
    ));
    ui.add_space(8.0);
    if let Some(status) = app.state().share_status() {
        ui.label(format!(
            "Seeding: {} peer(s) connected | uploaded {} | state {}",
            status.peers,
            human(status.uploaded),
            status.state
        ));
    } else {
        ui.label("Seeding: waiting for status...");
    }
    if let Some(status) = app.state().status() {
        ui.add_space(4.0);
        ui.label(status);
    }
    ui.add_space(12.0);
    if ui.button("Stop sharing").clicked() {
        let command = app.state_mut().request_stop_share();
        run_command(app, command);
    }
}

fn verify_result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(report) = app.state().verify_report().cloned() else {
        ui.label("No verification report available.");
        return;
    };
    ui.heading("Verification");
    ui.add_space(8.0);
    if report.is_clean() {
        let prefix = if app.state().verify_repaired() {
            "Repaired"
        } else {
            "OK"
        };
        ui.strong(format!(
            "{prefix}: {} file(s) verified, target is clean.",
            report.checked_files
        ));
    } else {
        let prefix = if app.state().verify_repaired() {
            "Repair left"
        } else {
            "Verification found"
        };
        ui.strong(format!(
            "{prefix} {} problem(s) in {} checked file(s):",
            report.problem_count(),
            report.checked_files
        ));
        ui.add_space(4.0);
        let problems: Vec<String> = report
            .problems
            .iter()
            .map(|problem| {
                format!(
                    "{:<7} {} ({})",
                    problem.label(),
                    problem.path().display(),
                    problem.detail()
                )
            })
            .collect();
        scrollable(ui, "verify_problems", 240.0, |ui| {
            for line in &problems {
                ui.label(line);
            }
        });
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if app.state().verify_can_repair() {
            if ui.button("Back").clicked() {
                app.state_mut().dismiss_verify_result();
            }
            if ui.button("Repair").clicked() {
                let command = app.state_mut().request_repair_verify();
                run_command(app, command);
            }
        } else if ui.button("OK").clicked() {
            app.state_mut().dismiss_verify_result();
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
        scrollable(ui, "cleanup_items", 260.0, |ui| {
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
    let modal = egui::Modal::new(egui::Id::unique(id)).show(ui.ctx(), |ui| {
        ui.heading(title);
        ui.label(body);
        ui.add_space(8.0);
        let mut clicked = None;
        ui.horizontal(|ui| {
            let yes = ui.button(yes_label);
            let cancel = ui.button("Cancel");
            // Give the dialog keyboard focus on its confirm button, but never
            // steal it back once the user has tabbed to another modal button.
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

fn run_command(app: &mut GuiApp, command: Option<GuiCommand>) {
    if let Some(command) = command {
        app.execute(command);
    }
}
