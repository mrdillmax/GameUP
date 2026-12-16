//! Headless tests for the GUI state layer (T6 slice 1): main-menu navigation
//! and activation transitions. No eframe runtime, no display (SPEC C7).

use gameup::gui::state::{GuiAction, GuiCommand, GuiScreen, GuiState, MenuItem};

#[test]
fn menu_starts_on_the_first_item() {
    let state = GuiState::new();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert_eq!(state.menu_selection(), 0);
    assert_eq!(state.action(), None);
}

#[test]
fn selection_moves_and_wraps() {
    let mut state = GuiState::new();
    // Up from the first item wraps to the last.
    state.move_selection(-1);
    assert_eq!(state.menu_selection(), MenuItem::ALL.len() - 1);
    // Down from the last item wraps to the first.
    state.move_selection(1);
    assert_eq!(state.menu_selection(), 0);
    // Direct selection.
    state.select(2);
    assert_eq!(state.menu_selection(), 2);
    // Out-of-range selection is ignored.
    state.select(MenuItem::ALL.len());
    assert_eq!(state.menu_selection(), 2);
}

#[test]
fn update_and_install_pick_the_action_and_open_the_source_screen() {
    let mut state = GuiState::new();
    state.select(0);
    assert_eq!(state.activate(), None);
    assert_eq!(state.action(), Some(GuiAction::Update));
    assert_eq!(state.screen(), GuiScreen::Source);

    let mut state = GuiState::new();
    state.select(1);
    assert_eq!(state.activate(), None);
    assert_eq!(state.action(), Some(GuiAction::Install));
    assert_eq!(state.screen(), GuiScreen::Source);
}

#[test]
fn cleanup_opens_the_cleanup_screen() {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Cleanup)
            .expect("the menu has a Cleanup item"),
    );
    assert_eq!(state.activate(), None);
    assert_eq!(state.screen(), GuiScreen::Cleanup);
    assert_eq!(state.action(), None);
}

#[test]
fn quit_returns_the_quit_command() {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Quit)
            .expect("the menu has a Quit item"),
    );
    assert_eq!(state.activate(), Some(GuiCommand::Quit));
}

#[test]
fn sub_screens_go_back_to_the_main_menu() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    assert_eq!(state.screen(), GuiScreen::Source);
    state.back_to_main();
    assert_eq!(state.screen(), GuiScreen::Main);
    // The chosen action no longer applies once the flow is abandoned.
    assert_eq!(state.action(), None);
}