//! Screen-level keyboard controls and command dispatch.

use super::*;

pub(super) fn escape_pressed(ui: &mut egui::Ui) -> bool {
    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

/// Enter/Space activate a screen's default action only when no widget has
/// keyboard focus; a focused widget receives the key through egui instead.
pub(super) fn default_activate_pressed(ui: &mut egui::Ui, focused: bool) -> bool {
    !focused
        && ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
        })
}

/// Screen-level keyboard controls that complement egui's built-in Tab focus
/// traversal and Space/Enter activation of focused widgets. Ignored while a
/// confirmation modal is open, so the modal owns Escape/Enter.
pub(super) fn screen_keys(ui: &mut egui::Ui, app: &mut GuiApp) {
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

pub(super) fn run_command(app: &mut GuiApp, command: Option<GuiCommand>) {
    if let Some(command) = command {
        app.execute(command);
    }
}

