//! `gameup-gui`: native desktop GUI (SPEC C7, T6). One window: screens are
//! pages within it. All flow logic lives in the headless `gameup::gui` state
//! layer; this file only renders state and wires widget input to it.

use eframe::egui;
use gameup::gui::app::GuiApp;
use gameup::gui::state::{GuiScreen, MENU_ITEMS};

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
            app: GuiApp::new(gameup::gui::state::GuiState::new()),
        }
    }
}

impl eframe::App for GuiWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        match self.app.state().screen() {
            GuiScreen::Main => menu_page(ui, &mut self.app),
            GuiScreen::Source => placeholder_page(
                ui,
                &mut self.app,
                "Source",
                "The source/target/prefix forms arrive in the next T6 slice.",
            ),
            GuiScreen::Cleanup => placeholder_page(
                ui,
                &mut self.app,
                "Cleanup",
                "The deferred-cleanup screen arrives in a later T6 slice.",
            ),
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

/// A screen not implemented yet: says so and offers the way back.
fn placeholder_page(ui: &mut egui::Ui, app: &mut GuiApp, title: &str, note: &str) {
    ui.heading(title);
    ui.add_space(8.0);
    ui.label(note);
    ui.add_space(8.0);
    if ui.button("Back").clicked() {
        app.state_mut().back_to_main();
    }
}