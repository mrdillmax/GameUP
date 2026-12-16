//! GUI-owned headless state layer.
//!
//! The state owns all screen state and transitions and performs no I/O, so
//! every flow is testable headlessly (SPEC C7). The front-end feeds it user
//! actions and executes the [`GuiCommand`]s the state returns.

/// Main-menu entry. The GUI has no in-app help screen (SPEC C7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
    /// Deferred-cleanup screen.
    Cleanup,
    /// Leave the GUI.
    Quit,
}

impl MenuItem {
    /// Menu rows in display order.
    pub const ALL: [MenuItem; 4] = [
        MenuItem::Update,
        MenuItem::Install,
        MenuItem::Cleanup,
        MenuItem::Quit,
    ];

    /// The row label shown in the window.
    pub fn label(self) -> &'static str {
        match self {
            MenuItem::Update => "Update",
            MenuItem::Install => "Install",
            MenuItem::Cleanup => "Cleanup",
            MenuItem::Quit => "Quit",
        }
    }
}

/// Main-menu rows in display order.
pub const MENU_ITEMS: [MenuItem; 4] = MenuItem::ALL;

/// Screens of the GUI flow. One window: screens are pages within it and
/// confirmations are modal dialogs over the same window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiScreen {
    /// Main menu.
    Main,
    /// Source selection: local archive path or torrent file/magnet.
    Source,
    /// Deferred-cleanup screen.
    Cleanup,
}

/// Action chosen from the main menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiAction {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
}

/// Work the state asks the front-end to perform. The state itself never does
/// I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiCommand {
    /// Leave the GUI.
    Quit,
}

/// State of the GUI flow.
#[derive(Debug, Clone)]
pub struct GuiState {
    screen: GuiScreen,
    action: Option<GuiAction>,
    menu_selection: usize,
}

impl GuiState {
    pub fn new() -> Self {
        Self {
            screen: GuiScreen::Main,
            action: None,
            menu_selection: 0,
        }
    }

    pub fn screen(&self) -> GuiScreen {
        self.screen
    }

    /// The action chosen from the main menu, if any.
    pub fn action(&self) -> Option<GuiAction> {
        self.action
    }

    pub fn menu_selection(&self) -> usize {
        self.menu_selection
    }

    /// Move the menu selection, wrapping at both ends.
    pub fn move_selection(&mut self, delta: isize) {
        let len = MENU_ITEMS.len() as isize;
        self.menu_selection = (self.menu_selection as isize + delta).rem_euclid(len) as usize;
    }

    /// Select a menu item by index; out-of-range indices are ignored.
    pub fn select(&mut self, index: usize) {
        if index < MENU_ITEMS.len() {
            self.menu_selection = index;
        }
    }

    /// Activate the selected menu item; returns the command to execute, if
    /// any.
    pub fn activate(&mut self) -> Option<GuiCommand> {
        match MENU_ITEMS[self.menu_selection] {
            MenuItem::Update => {
                self.action = Some(GuiAction::Update);
                self.screen = GuiScreen::Source;
                None
            }
            MenuItem::Install => {
                self.action = Some(GuiAction::Install);
                self.screen = GuiScreen::Source;
                None
            }
            MenuItem::Cleanup => {
                self.screen = GuiScreen::Cleanup;
                None
            }
            MenuItem::Quit => Some(GuiCommand::Quit),
        }
    }

    /// Leave a sub-screen for the main menu, abandoning any chosen action.
    pub fn back_to_main(&mut self) {
        self.screen = GuiScreen::Main;
        self.action = None;
    }
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}