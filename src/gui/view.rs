//! egui rendering for the native desktop GUI (SPEC C7, T6).
//!
//! One window: screens are pages within it and confirmations are modal
//! dialogs. All flow logic lives in the headless [`super::state`] layer; this
//! module only renders state and wires widget input to it. It is kept in the
//! library so the same rendering code can be exercised headlessly in tests
//! with an `egui::Context` and no display.

use super::app::{GuiApp, PickerDestination};
use super::state::{GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MENU_ITEMS, WorkPhase};
use super::theme;
use crate::diff::ChangeReason;
use crate::flow::{Action, PlanOutcome, SourceMode};
use crate::format::{human, human_signed};
use crate::picker::PickerMode;
use crate::settings::AppSettings;
use crate::share::ShareChangeReason;
use eframe::egui::{self, CornerRadius, Margin, RichText, Stroke};
use std::time::Duration;

/// The window: owns the GUI app (state + glue) and renders its current screen.
pub struct GuiWindow {
    app: GuiApp,
    themed: bool,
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
            themed: false,
        }
    }

    /// Build the window around an explicit state, without touching settings
    /// on disk. Used by headless tests.
    pub fn with_state(state: GuiState) -> Self {
        Self {
            app: GuiApp::new(state),
            themed: false,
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
        if !self.themed {
            theme::apply(ui.ctx());
            self.themed = true;
        }
        self.app.drain();
        screen_keys(ui, &mut self.app);

        egui::Frame::new()
            .fill(theme::BG)
            .inner_margin(Margin::same(0))
            .show(ui, |ui| {
                if self.app.state().screen() == GuiScreen::Main {
                    menu_page(ui, &mut self.app);
                } else {
                    egui::Frame::new()
                        .fill(theme::BG)
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("page_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| match self.app.state().screen() {
                                    GuiScreen::Main => unreachable!(),
                                    GuiScreen::Setup => setup_page(ui, &mut self.app),
                                    GuiScreen::Profiles => profiles_page(ui, &mut self.app),
                                    GuiScreen::Options => options_page(ui, &mut self.app),
                                    GuiScreen::Working => working_page(ui, self.app.state()),
                                    GuiScreen::Plan => plan_page(ui, &mut self.app),
                                    GuiScreen::Result => result_page(ui, &mut self.app),
                                    GuiScreen::CompletionPrompt => {
                                        completion_prompt_page(ui, &mut self.app)
                                    }
                                    GuiScreen::Error => error_page(ui, &mut self.app),
                                    GuiScreen::Cleanup => cleanup_page(ui, &mut self.app),
                                    GuiScreen::Share => share_page(ui, &mut self.app),
                                    GuiScreen::ShareTree => share_tree_page(ui, &mut self.app),
                                    GuiScreen::ShareStatus => share_status_page(ui, &mut self.app),
                                    GuiScreen::VerifyResult => {
                                        verify_result_page(ui, &mut self.app)
                                    }
                                });
                        });
                }
            });

        if self.app.picker().is_some() {
            picker_modal(ui, &mut self.app);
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
    if app.picker().is_some() {
        if escape_pressed(ui) {
            app.cancel_picker();
            return;
        }
        let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
        let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
        let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if down || up {
            app.move_picker_selection(if down { 1 } else { -1 });
        } else if enter {
            app.activate_picker_selection();
        }
        return;
    }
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

/// The main shell: quiet left sidebar navigation + calm overview panel.
fn menu_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let available = ui.available_size();
    let sidebar_w = if available.x < 720.0 { 172.0 } else { 208.0 };
    let selection = app.state().menu_selection();

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        // Left sidebar
        egui::Frame::new()
            .fill(theme::SURFACE)
            .inner_margin(Margin::symmetric(12, 16))
            .show(ui, |ui| {
                ui.set_min_width(sidebar_w - 24.0);
                ui.set_max_width(sidebar_w - 24.0);
                ui.set_min_height((available.y - 32.0).max(200.0));

                ui.vertical(|ui| {
                    // Brand wordmark
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("▌").size(18.0).strong().color(theme::ACCENT));
                        ui.label(
                            RichText::new("GameUP")
                                .size(18.0)
                                .strong()
                                .color(theme::TEXT),
                        );
                    });
                    ui.label(
                        RichText::new("Selective updater")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(16.0);

                    ui.label(RichText::new("Actions").size(11.0).color(theme::TEXT_MUTED));
                    ui.add_space(4.0);

                    for (index, item) in MENU_ITEMS.iter().enumerate() {
                        let selected = index == selection;
                        let fill = if selected {
                            theme::ACCENT_BG
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        let text_color = if selected {
                            theme::ACCENT
                        } else {
                            theme::TEXT_SECONDARY
                        };
                        let frame = egui::Frame::new()
                            .fill(fill)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 7));

                        let resp = frame
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let rect = ui.available_rect_before_wrap();
                                if selected {
                                    let rail = egui::Rect::from_min_size(
                                        egui::pos2(rect.left() - 10.0, rect.top() + 1.0),
                                        egui::vec2(3.0, (rect.height() - 2.0).max(14.0)),
                                    );
                                    ui.painter().rect_filled(rail, 2.0, theme::ACCENT);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(item.label())
                                            .size(13.0)
                                            .strong()
                                            .color(text_color),
                                    )
                                    .selectable(false)
                                    .sense(egui::Sense::click()),
                                )
                            })
                            .inner;
                        if resp.clicked() {
                            app.state_mut().select(index);
                            if let Some(cmd) = app.state_mut().activate() {
                                app.execute(cmd);
                            }
                        }
                        ui.add_space(2.0);
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });

        // Vertical hairline divider
        let (sep_rect, _) = ui.allocate_exact_size(
            egui::vec2(1.0, available.y.max(200.0)),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(sep_rect, 0.0, theme::BORDER);

        // Right workspace overview
        egui::Frame::new()
            .fill(theme::BG)
            .inner_margin(Margin::symmetric(24, 24))
            .show(ui, |ui| {
                ui.set_width((available.x - sidebar_w - 49.0).max(200.0));
                ui.set_height((available.y - 48.0).max(200.0));

                ui.vertical(|ui| {
                    ui.add_space((ui.available_height() - 260.0).max(0.0) / 2.0);
                    theme::page_title(
                        ui,
                        "Install, update, and share folders",
                        Some(
                            "Download only changed files from archives, torrents, or direct peers.",
                        ),
                    );
                    ui.add_space(12.0);

                    theme::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::section_title(ui, "Selective ZIP updates");
                        ui.label(
                            RichText::new(
                                "Reads the archive directory, hashes local files, and fetches only \
                             the pieces that actually changed.",
                            )
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                    });
                    ui.add_space(8.0);

                    theme::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::section_title(ui, "Clean reinstall & direct P2P");
                        ui.label(
                        RichText::new(
                            "Uses staging swaps for 7z/RAR archives and shares folders directly \
                             over BitTorrent with a copyable share code.",
                        )
                        .size(12.5)
                        .color(theme::TEXT_SECONDARY),
                    );
                    });

                    if let Some(status) = app.state().status() {
                        ui.add_space(12.0);
                        theme::tile().show(ui, |ui| {
                            ui.label(RichText::new(status).size(12.5).color(theme::ACCENT));
                        });
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("↑↓ move selection · Enter open · Tab focus · Esc back")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });
    });
}

/// Source/target/prefix setup form.
fn setup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let (title, subtitle) = match app.state().action() {
        Some(GuiAction::Install) => (
            "Install",
            "Choose a source archive, torrent, or share code and an empty target directory.",
        ),
        Some(GuiAction::Verify) => (
            "Verify",
            "Compare an installed folder against its source and repair only mismatches.",
        ),
        _ => (
            "Update",
            "Select the new source and the existing folder you want to update.",
        ),
    };
    theme::page_title(ui, title, Some(subtitle));

    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mode = app.state().source_mode();
        let mut new_mode = mode;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Source type").color(theme::TEXT_SECONDARY));
            ui.selectable_value(&mut new_mode, SourceMode::Archive, "Local archive");
            ui.selectable_value(&mut new_mode, SourceMode::Torrent, "Torrent");
            ui.selectable_value(&mut new_mode, SourceMode::ShareCode, "Share code");
        });
        if new_mode != mode {
            app.state_mut().set_source_mode(new_mode);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new(match app.state().source_mode() {
                SourceMode::Archive => "Archive path (.zip, .7z, .rar)",
                SourceMode::Torrent => "Torrent file or magnet URI",
                SourceMode::ShareCode => "Copyable share code (gameup://share/1/...)",
            })
            .size(12.5)
            .color(theme::TEXT_SECONDARY),
        );
        let source_mode = app.state().source_mode();
        let mut source = app.state().source_text().to_owned();
        let mut browse_source = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 92.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut source).desired_width(width));
            if source_mode != SourceMode::ShareCode
                && ui.add(theme::secondary_button("Browse source")).clicked()
            {
                browse_source = true;
            }
        });
        if app.state().source_text() != source {
            app.state_mut().set_source_text(source);
        }
        if browse_source {
            let mode = if source_mode == SourceMode::Torrent {
                PickerMode::Torrent
            } else {
                PickerMode::Archive
            };
            let hint = app.state().source_text().to_owned();
            app.open_picker(mode, &hint, PickerDestination::Source);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Target directory (to install into or update)")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        let mut target = app.state().target_text().to_owned();
        let mut browse_target = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 92.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut target).desired_width(width));
            browse_target = ui.add(theme::secondary_button("Browse target")).clicked();
        });
        if app.state().target_text() != target {
            app.state_mut().set_target_text(target);
        }
        if browse_target {
            let hint = app.state().target_text().to_owned();
            app.open_picker(PickerMode::Directory, &hint, PickerDestination::Target);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Prefix (optional: keep only entries under this prefix)")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        let mut prefix = app.state().prefix_text().to_owned();
        if ui
            .add(egui::TextEdit::singleline(&mut prefix).desired_width(f32::INFINITY))
            .changed()
        {
            app.state_mut().set_prefix_text(prefix);
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui.add(theme::primary_button("Next: Options")).clicked() {
            app.state_mut().open_options();
        }
    });
}

/// Saved profiles page: list rows, open the selected profile for update or
/// verify, and go back.
fn profiles_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Profiles",
        Some("Saved targets, sources, and preferred options."),
    );
    let profiles = app.state().profiles().to_vec();
    let selected = app.state().profile_selection();
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if profiles.is_empty() {
            ui.label(
                RichText::new("No saved profiles. Save one with `gameup profile save ...`.")
                    .color(theme::TEXT_MUTED),
            );
        } else {
            scrollable(ui, "profiles_list", 280.0, |ui| {
                for (index, profile) in profiles.iter().enumerate() {
                    let text = format!(
                        "{}  ·  {} → {}",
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
    });
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::WARN, status);
    }
    ui.add_space(12.0);
    let has_profiles = !profiles.is_empty();
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(has_profiles, theme::primary_button("Open for update"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Update);
            run_command(app, command);
        }
        if ui
            .add_enabled(has_profiles, theme::secondary_button("Verify"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Verify);
            run_command(app, command);
        }
    });
}

fn options_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Options",
        Some("Configure update behavior, optional filters, and transfer limits."),
    );
    let torrent = matches!(
        app.state().source_mode(),
        SourceMode::Torrent | SourceMode::ShareCode
    );
    let share_code = app.state().source_mode() == SourceMode::ShareCode;
    let verify = app.state().action() == Some(GuiAction::Verify);

    let render_behavior = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Update behavior");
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
                ui.label(
                    RichText::new(
                        "Warning: old files are removed before new ones are written; an \
                         interruption can corrupt or lose them.",
                    )
                    .size(11.5)
                    .color(theme::WARN),
                );
            }
        });
    };

    let render_filters = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Filters (opt-in)");
            let options = app.state_mut().options_mut();
            ui.label(
                RichText::new("Include filters (whitespace-separated globs, opt-in)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut options.include_filters_text)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Exclude filters (whitespace-separated globs, opt-in)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut options.exclude_filters_text)
                    .desired_width(f32::INFINITY),
            );
            if !options.include_filters_text.trim().is_empty()
                || !options.exclude_filters_text.trim().is_empty()
            {
                ui.label(
                    RichText::new(format!("Warning: {}", crate::filter::PARTIAL_WARNING))
                        .size(11.5)
                        .color(theme::WARN),
                );
            }
        });
    };

    let render_network = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Network & BitTorrent");
            {
                let options = app.state_mut().options_mut();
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
            ui.add_space(2.0);
            ui.label(
                RichText::new("Extra peer addresses (whitespace-separated HOST:PORT)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            let mut peers = app.state().options().peers_text.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut peers).desired_width(f32::INFINITY))
                .changed()
            {
                app.state_mut().set_peers_text(peers);
            }
        });
    };

    if torrent {
        ui.columns(2, |cols| {
            if !verify {
                render_behavior(&mut cols[0], app);
                cols[0].add_space(6.0);
            }
            if !share_code {
                render_filters(&mut cols[0], app);
            }
            render_network(&mut cols[1], app);
        });
    } else {
        if !verify {
            render_behavior(ui, app);
            ui.add_space(6.0);
        }
        if !share_code {
            render_filters(ui, app);
        }
    }

    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::ERR, status);
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Check target and plan",
            Some(GuiAction::Verify) => "Verify target",
            _ => "Plan",
        };
        if ui.add(theme::primary_button(label)).clicked() {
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
    theme::page_title(ui, "Working...", None);

    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spinner();
            let status = match &working.status_line {
                Some(line) => format!("{phase} - {line}"),
                None => phase.to_string(),
            };
            ui.label(RichText::new(status).strong().color(theme::TEXT));
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new(working.progress_label())
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add(
            egui::ProgressBar::new(working.ratio() as f32)
                .fill(theme::ACCENT)
                .corner_radius(CornerRadius::same(4))
                .show_percentage(),
        );
        if let Some(current) = &working.current_file {
            ui.label(
                RichText::new(format!("current: {current}"))
                    .size(11.5)
                    .monospace()
                    .color(theme::TEXT_MUTED),
            );
        }
        if let Some(status) = state.status() {
            ui.label(RichText::new(status).color(theme::ACCENT));
        }
    });

    ui.add_space(8.0);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_title(ui, "Activity");
        scrollable(ui, "working_log", 260.0, |ui| {
            for line in &working.log {
                ui.label(
                    RichText::new(line)
                        .size(11.5)
                        .monospace()
                        .color(theme::TEXT_SECONDARY),
                );
            }
        });
    });
}

fn disk_impact_card(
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

/// Plan review: summary, disk impact, changes, deletion keep-selection, and
/// the run button.
fn plan_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(view) = app.state().plan_view().cloned() else {
        ui.label("No plan available.");
        return;
    };
    theme::page_title(
        ui,
        "Plan",
        Some("Review changes and disk impact before writing."),
    );

    if let Some(sha256) = view.outcome.sha256() {
        theme::tile().show(ui, |ui| {
            ui.set_width(ui.available_width());
            copyable_field(ui, "SHA-256 fingerprint", sha256);
        });
        ui.add_space(8.0);
    }

    match &view.outcome {
        PlanOutcome::TorrentNonZip { message } => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(message).color(theme::TEXT_SECONDARY));
            });
        }
        PlanOutcome::Reinstall {
            plan,
            format,
            reason,
        } => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::badge(ui, "REINSTALL", theme::WARN);
                    ui.strong(format!("Full reinstall ({format}): {reason}"));
                });
                if plan.filters.is_active() {
                    ui.label(
                        RichText::new(format!(
                            "Effective filter: {} | Warning: {}",
                            plan.filters.describe(),
                            crate::filter::PARTIAL_WARNING
                        ))
                        .size(12.0)
                        .color(theme::WARN),
                    );
                }
            });
            ui.add_space(8.0);
        }
        PlanOutcome::Selective { .. } => {
            if let Some(plan) = view.outcome.plan() {
                theme::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!(
                            "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
                            plan.new_files(),
                            plan.modified_files(),
                            plan.delete_files.len(),
                            plan.unchanged_count,
                            plan.total_archive_entries,
                            human(plan.archive_size)
                        ))
                        .strong()
                        .color(theme::TEXT),
                    );
                    if plan.filters.is_active() {
                        ui.label(
                            RichText::new(format!(
                                "Effective filter: {} | Warning: {}",
                                plan.filters.describe(),
                                crate::filter::PARTIAL_WARNING
                            ))
                            .size(12.0)
                            .color(theme::WARN),
                        );
                    }
                });
                ui.add_space(8.0);
            }
        }
        PlanOutcome::Share(share) => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "Share {}: {} file(s) to write, {} deleted, {} unchanged ({} file(s), {})",
                        share.meta.name,
                        share.changed.len(),
                        share.delete_list.files.len(),
                        share.unchanged_count,
                        share.meta.files.len(),
                        human(share.meta.total_size)
                    ))
                    .strong()
                    .color(theme::TEXT),
                );
            });
            ui.add_space(8.0);
            disk_impact_card(
                ui,
                share.disk_accounting.net_change_bytes,
                share.disk_accounting.temporary_peak_bytes,
                share.history_enabled.then_some(share.history_bytes),
                share.free_disk_bytes,
                share.disk_total_bytes,
                Some(format!(
                    "{} piece(s) to download ({}), {} reused",
                    share.pieces_needed.len(),
                    human(share.bytes_to_download),
                    share.pieces_reused
                )),
            );
            ui.add_space(8.0);

            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_title(ui, &format!("Changes ({})", share.changed.len()));
                ui.push_id("plan_changes", |ui| {
                    scrollable(ui, "changes_list", 100.0, |ui| {
                        for change in &share.changed {
                            let (tag, color) = match change.reason {
                                ShareChangeReason::Missing => ("NEW", theme::OK),
                                _ => ("MODIFIED", theme::WARN),
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{tag} {} ({})",
                                    change.path.display(),
                                    human(change.size)
                                ))
                                .color(color),
                            );
                        }
                    });
                });
            });

            ui.add_space(8.0);
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_title(
                    ui,
                    &format!(
                        "Files to delete - check ones to keep ({})",
                        share.delete_list.files.len()
                    ),
                );
                let mut toggles = Vec::new();
                ui.push_id("plan_deletions", |ui| {
                    scrollable(ui, "deletions_list", 88.0, |ui| {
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
            });
        }
    }

    if let Some(plan) = view.outcome.plan() {
        disk_impact_card(
            ui,
            plan.disk_accounting.net_change_bytes,
            plan.disk_accounting.temporary_peak_bytes,
            plan.history_enabled.then_some(plan.history_bytes),
            plan.free_disk_bytes,
            plan.disk_total_bytes,
            None,
        );
        ui.add_space(8.0);

        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, &format!("Changes ({})", plan.changed.len()));
            ui.push_id("plan_changes", |ui| {
                scrollable(ui, "changes_list", 100.0, |ui| {
                    for change in &plan.changed {
                        let (tag, color) = match change.reason {
                            ChangeReason::Missing => ("NEW", theme::OK),
                            _ => ("MODIFIED", theme::WARN),
                        };
                        ui.label(
                            RichText::new(format!(
                                "{tag} {} ({})",
                                change.path.display(),
                                human(change.uncompressed_size)
                            ))
                            .color(color),
                        );
                    }
                });
            });
        });

        ui.add_space(8.0);
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(
                ui,
                &format!(
                    "Files to delete - check ones to keep ({})",
                    plan.delete_files.len()
                ),
            );
            let mut toggles = Vec::new();
            ui.push_id("plan_deletions", |ui| {
                scrollable(ui, "deletions_list", 88.0, |ui| {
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
        });
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Run install",
            _ => "Run update",
        };
        if ui.add(theme::primary_button(label)).clicked() {
            let command = app.state_mut().request_run();
            run_command(app, command);
        }
    });
}

fn copyable_field(ui: &mut egui::Ui, label: &str, value: &str) {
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

fn share_page(ui: &mut egui::Ui, app: &mut GuiApp) {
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

fn share_tree_page(ui: &mut egui::Ui, app: &mut GuiApp) {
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

fn share_status_page(ui: &mut egui::Ui, app: &mut GuiApp) {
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

fn verify_result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(report) = app.state().verify_report().cloned() else {
        ui.label("No verification report available.");
        return;
    };
    theme::page_title(ui, "Verification", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if report.is_clean() {
            let prefix = if app.state().verify_repaired() {
                "Repaired"
            } else {
                "OK"
            };
            ui.horizontal(|ui| {
                theme::badge(ui, "CLEAN", theme::OK);
                ui.strong(format!(
                    "{prefix}: {} file(s) verified, target is clean.",
                    report.checked_files
                ));
            });
        } else {
            let prefix = if app.state().verify_repaired() {
                "Repair left"
            } else {
                "Verification found"
            };
            ui.horizontal(|ui| {
                theme::badge(ui, "MISMATCH", theme::WARN);
                ui.strong(format!(
                    "{prefix} {} problem(s) in {} checked file(s):",
                    report.problem_count(),
                    report.checked_files
                ));
            });
            ui.add_space(6.0);
            scrollable(ui, "verify_problems", 240.0, |ui| {
                for problem in &report.problems {
                    ui.label(
                        RichText::new(format!(
                            "{:<7} {} ({})",
                            problem.label(),
                            problem.path().display(),
                            problem.detail()
                        ))
                        .color(theme::ERR),
                    );
                }
            });
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if app.state().verify_can_repair() {
            if ui.add(theme::secondary_button("Back")).clicked() {
                app.state_mut().dismiss_verify_result();
            }
            if ui.add(theme::primary_button("Repair")).clicked() {
                let command = app.state_mut().request_repair_verify();
                run_command(app, command);
            }
        } else if ui.add(theme::primary_button("OK")).clicked() {
            app.state_mut().dismiss_verify_result();
        }
    });
}

fn result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(result) = app.state().result().cloned() else {
        ui.label("No result available.");
        return;
    };
    theme::page_title(ui, &result.title, None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for line in &result.lines {
            ui.label(RichText::new(line).color(theme::TEXT_SECONDARY));
        }
    });
    ui.add_space(12.0);
    if ui.add(theme::primary_button("OK")).clicked() {
        app.state_mut().dismiss_result();
    }
}

fn completion_prompt_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(ui, "Work data", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Temporary work data from this run:").strong());
        ui.label(
            RichText::new("Clean it now, or keep it for later cleanup?")
                .color(theme::TEXT_SECONDARY),
        );
    });
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, theme::primary_button("Clean now"))
            .clicked()
        {
            let command = app.state_mut().request_clean_work();
            run_command(app, command);
        }
        if ui
            .add_enabled(!busy, theme::secondary_button("Keep for later"))
            .clicked()
        {
            let command = app.state_mut().request_defer_work();
            run_command(app, command);
        }
    });
}

fn cleanup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Cleanup",
        Some("Remove temporary work directories kept for later."),
    );
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_title(ui, "Deferred cleanup items:");
        let items = app.state().cleanup_items().to_vec();
        if items.is_empty() {
            ui.label(RichText::new("No deferred cleanup data.").color(theme::TEXT_MUTED));
        } else {
            scrollable(ui, "cleanup_items", 260.0, |ui| {
                for item in &items {
                    ui.label(
                        RichText::new(item.display().to_string())
                            .monospace()
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                }
            });
        }
    });
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::ACCENT, status);
    }
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(!busy, theme::primary_button("Clean now"))
            .clicked()
        {
            app.state_mut().request_cleanup();
        }
    });
}

fn error_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(ui, "Error", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::badge(ui, "ERROR", theme::ERR);
            ui.label(
                RichText::new(app.state().error_text().unwrap_or("Unknown error"))
                    .color(theme::TEXT),
            );
        });
    });
    ui.add_space(12.0);
    if ui.add(theme::secondary_button("Back")).clicked() {
        app.state_mut().back();
    }
}

/// Browse local paths in a modal overlay; the filesystem-backed state lives in
/// `GuiApp`, while the window only renders rows and forwards user actions.
fn picker_modal(ui: &mut egui::Ui, app: &mut GuiApp) {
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

fn run_command(app: &mut GuiApp, command: Option<GuiCommand>) {
    if let Some(command) = command {
        app.execute(command);
    }
}
