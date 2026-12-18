//! Headless tests for the GUI state layer (T6): main-menu navigation, the
//! setup form, options, the plan request, the target check, plan review with
//! keep-selection, and the error screen. No eframe runtime, no display
//! (SPEC C7).

use gameup::diff::ChangeReason;
use gameup::disk::DiskAccounting;
use gameup::flow::{Action, PlanOutcome, SourceMode, TargetState};
use gameup::gui::state::{GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MenuItem};
use gameup::updater::{PlanSummary, PlannedChange};
use std::path::PathBuf;

fn plan_summary(changed: usize, deletes: usize) -> PlanSummary {
    PlanSummary {
        archive_size: 1000,
        total_archive_entries: changed + 5,
        changed: (0..changed)
            .map(|i| PlannedChange {
                path: format!("file{i}.txt").into(),
                archive_name: format!("file{i}.txt"),
                reason: ChangeReason::Missing,
                compressed_size: 100,
                uncompressed_size: 200,
                old_size: 0,
                crc32: 0,
            })
            .collect(),
        unchanged_count: 5,
        skipped_count: 0,
        delete_files: (0..deletes).map(|i| format!("old{i}.bin").into()).collect(),
        kept_files: vec![],
        detected_prefix: None,
        changed_compressed_bytes: (changed * 100) as u64,
        changed_uncompressed_bytes: (changed * 200) as u64,
        required_disk_bytes: (changed * 200) as u64,
        disk_accounting: DiskAccounting {
            net_change_bytes: (changed * 200) as i64,
            temporary_peak_bytes: (changed * 200) as u64,
            low_space_peak_bytes: 0,
        },
        work_disk_bytes: 0,
        free_disk_bytes: Some(1_000_000),
        disk_total_bytes: Some(10_000_000),
    }
}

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
fn update_and_install_pick_the_action_and_open_the_setup_screen() {
    let mut state = GuiState::new();
    state.select(0);
    assert_eq!(state.activate(), None);
    assert_eq!(state.action(), Some(GuiAction::Update));
    assert_eq!(state.screen(), GuiScreen::Setup);

    let mut state = GuiState::new();
    state.select(1);
    assert_eq!(state.activate(), None);
    assert_eq!(state.action(), Some(GuiAction::Install));
    assert_eq!(state.screen(), GuiScreen::Setup);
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
fn sub_screens_go_back_toward_the_main_menu() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    assert_eq!(state.screen(), GuiScreen::Setup);
    state.open_options();
    assert_eq!(state.screen(), GuiScreen::Options);
    // Options back to Setup, Setup back to Main; the action is abandoned.
    state.back();
    assert_eq!(state.screen(), GuiScreen::Setup);
    state.back();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert_eq!(state.action(), None);
}

#[test]
fn setup_form_fields_feed_the_plan_request() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_mode(SourceMode::Torrent);
    state.set_source_text("game.torrent");
    state.set_target_text("/tmp/target");
    state.set_prefix_text("Game/");
    state.options_mut().manifest = true;
    state.options_mut().low_space = true;
    state.options_mut().dht = true;
    state.set_peers_text("1.2.3.4:5678  9.10.11.12:1");
    state.open_options();

    let Some(GuiCommand::Plan(req)) = state.request_plan() else {
        panic!("planning from the options screen must return a Plan command");
    };
    assert_eq!(req.action, Action::Update);
    assert_eq!(req.source_mode, SourceMode::Torrent);
    assert_eq!(req.source, "game.torrent");
    assert_eq!(req.target, PathBuf::from("/tmp/target"));
    assert_eq!(req.prefix.as_deref(), Some("Game/"));
    assert!(req.manifest);
    assert!(req.low_space);
    assert!(req.dht);
    assert!(req.delete_orphans);
    assert!(!req.confirm_delete);
    assert!(req.keep_files.is_empty());
    assert_eq!(
        req.peers,
        vec!["1.2.3.4:5678".to_string(), "9.10.11.12:1".to_string()]
    );
    // Planning starts the working screen.
    assert_eq!(state.screen(), GuiScreen::Working);
}

#[test]
fn required_fields_are_validated_before_planning() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.open_options();
    assert_eq!(state.request_plan(), None);
    assert_eq!(state.status(), Some("Source path is required"));
    assert_eq!(state.screen(), GuiScreen::Options);

    state.set_source_text("game.zip");
    assert_eq!(state.status(), None);
    assert_eq!(state.request_plan(), None);
    assert_eq!(state.status(), Some("Target directory is required"));
    assert_eq!(state.screen(), GuiScreen::Options);
}

#[test]
fn empty_prefix_maps_to_none() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text("/tmp/target");
    state.open_options();
    let Some(GuiCommand::Plan(req)) = state.request_plan() else {
        panic!("planning from the options screen must return a Plan command");
    };
    assert_eq!(req.prefix, None);
}

#[test]
fn install_planning_goes_through_the_target_check() {
    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text("/tmp/target");
    state.open_options();

    let Some(GuiCommand::TargetCheck { target }) = state.request_plan() else {
        panic!("install must check the target directory first");
    };
    assert_eq!(target, PathBuf::from("/tmp/target"));

    // A missing or empty target plans right away.
    assert!(matches!(
        state.apply_target_check(TargetState::Missing),
        Some(GuiCommand::Plan(_))
    ));
    assert_eq!(state.screen(), GuiScreen::Working);

    // A non-empty target asks for the replace confirmation first.
    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    state.set_target_text("/tmp/target");
    assert_eq!(state.apply_target_check(TargetState::NonEmpty), None);
    assert_eq!(state.confirm(), Some(GuiConfirm::InstallReplace));
    assert!(matches!(
        state.answer_confirm(true),
        Some(GuiCommand::Plan(_))
    ));
    assert_eq!(state.confirm(), None);

    // Refusing the confirmation stays on the options screen.
    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    state.set_target_text("/tmp/target");
    state.apply_target_check(TargetState::NonEmpty);
    assert_eq!(state.answer_confirm(false), None);
    assert_eq!(state.confirm(), None);
    assert_eq!(state.screen(), GuiScreen::Options);

    // A path that is not a directory fails loudly.
    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    assert_eq!(state.apply_target_check(TargetState::NotADirectory), None);
    assert_eq!(state.screen(), GuiScreen::Error);
    assert_eq!(
        state.error_text(),
        Some("Target path exists but is not a directory")
    );
}

#[test]
fn plan_result_ok_shows_the_plan_screen_with_keep_toggles() {
    let mut state = GuiState::new();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 2),
    }));
    assert_eq!(state.screen(), GuiScreen::Plan);
    let view = state.plan_view().expect("a plan view");
    assert_eq!(view.outcome.change_count(), 2);
    assert_eq!(view.outcome.delete_count(), 2);
    assert!(view.keep.is_empty());

    // Toggling a deletion row keeps it; toggling again deletes it.
    state.toggle_keep(0);
    assert!(
        state
            .plan_view()
            .unwrap()
            .keep
            .contains(&PathBuf::from("old0.bin"))
    );
    state.toggle_keep(0);
    assert!(state.plan_view().unwrap().keep.is_empty());
    // Out-of-range rows are ignored.
    state.toggle_keep(99);
    assert!(state.plan_view().unwrap().keep.is_empty());
}

#[test]
fn plan_result_error_shows_the_error_screen() {
    let mut state = GuiState::new();
    state.apply_plan_result(Err("boom".to_string()));
    assert_eq!(state.screen(), GuiScreen::Error);
    assert_eq!(state.error_text(), Some("boom"));
    state.back();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert_eq!(state.error_text(), None);
}
