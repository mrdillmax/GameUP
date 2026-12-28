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


mod keys;
mod menu;
mod modals;
mod plan;
mod share;
mod widgets;

use self::keys::*;
use self::menu::*;
use self::modals::*;
use self::plan::*;
use self::share::*;
use self::widgets::*;
