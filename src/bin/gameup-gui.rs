//! `gameup-gui`: native desktop GUI (SPEC C7, T6). One window: screens are
//! pages within it. All flow logic lives in the headless `gameup::gui` state
//! layer and all rendering in `gameup::gui::view`; this file only starts the
//! eframe window.

use eframe::egui;
use gameup::gui::view::GuiWindow;

struct GameupApp(GuiWindow);

impl Default for GameupApp {
    fn default() -> Self {
        Self(GuiWindow::new())
    }
}

impl eframe::App for GameupApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("GameUP"),
        ..Default::default()
    };
    eframe::run_native(
        "GameUP",
        options,
        Box::new(|_cc| Ok(Box::new(GameupApp::default()))),
    )
}
