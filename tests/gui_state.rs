//! Headless tests for the GUI state layer (T6): main-menu navigation, the
//! setup form, options, the plan request, the target check, plan review with
//! keep-selection, and the error screen. No eframe runtime, no display
//! (SPEC C7).

use gameup::diff::ChangeReason;
use gameup::disk::DiskAccounting;
use gameup::flow::{Action, PlanOutcome, RunOutcome, SourceMode, TargetState};
use gameup::gui::state::{
    GuiAction, GuiCommand, GuiConfirm, GuiScreen, GuiState, MenuItem, WorkPhase,
};
use gameup::lifecycle::CleanupReport;
use gameup::updater::{PlanSummary, PlannedChange, UpdateEvent, UpdateReport};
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
        history_enabled: false,
        history_bytes: 0,
        free_disk_bytes: Some(1_000_000),
        disk_total_bytes: Some(10_000_000),
        filters: Default::default(),
        archive_sha256: None,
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
    assert_eq!(state.activate(), Some(GuiCommand::LoadCleanup));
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

fn update_state(source: &str, target: &str) -> GuiState {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text(source);
    state.set_target_text(target);
    state.open_options();
    state
}

fn run_report(written: usize, deleted: usize) -> UpdateReport {
    UpdateReport {
        plan: plan_summary(written, 0),
        files_written: written,
        files_deleted: deleted,
        files_kept: vec![],
        bytes_written: (written * 200) as u64,
        torrent: None,
    }
}

#[test]
fn low_space_toggle_requires_risk_confirmation() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.open_options();
    assert!(!state.options().low_space);

    state.request_low_space(true);
    assert_eq!(state.confirm(), Some(GuiConfirm::LowSpaceRisk));
    assert!(!state.options().low_space, "must stay off until confirmed");
    assert_eq!(state.answer_confirm(false), None);
    assert_eq!(state.confirm(), None);
    assert!(!state.options().low_space);

    state.request_low_space(true);
    assert_eq!(state.answer_confirm(true), None);
    assert!(state.options().low_space);

    state.request_low_space(false);
    assert!(!state.options().low_space);
    assert_eq!(state.confirm(), None);
}

#[test]
fn plan_run_asks_for_deletion_confirmation_with_keep_selection() {
    let mut state = update_state("game.zip", "/tmp/target");
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));
    assert_eq!(state.screen(), GuiScreen::Plan);

    state.toggle_keep(0);
    assert_eq!(state.request_run(), None);
    assert_eq!(state.confirm(), Some(GuiConfirm::Deletion { count: 1 }));
    assert_eq!(state.screen(), GuiScreen::Plan);

    // Refusing the dialog stays on the plan without running.
    assert_eq!(state.answer_confirm(false), None);
    assert_eq!(state.confirm(), None);
    assert_eq!(state.screen(), GuiScreen::Plan);

    // Confirming runs with the keep set and delete confirmation.
    state.request_run();
    let Some(GuiCommand::Run(req)) = state.answer_confirm(true) else {
        panic!("confirming deletion must return a Run command");
    };
    assert!(req.confirm_delete);
    assert!(req.keep_files.contains(&PathBuf::from("old0.bin")));
    assert_eq!(state.screen(), GuiScreen::Working);
    assert_eq!(state.working().phase, WorkPhase::Running);
}

#[test]
fn keeping_all_deletions_runs_without_confirmation() {
    let mut state = update_state("game.zip", "/tmp/target");
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));
    state.toggle_keep(0);
    state.toggle_keep(1);

    let Some(GuiCommand::Run(req)) = state.request_run() else {
        panic!("keeping every deletion must start the run directly");
    };
    assert!(!req.confirm_delete);
    assert_eq!(req.keep_files.len(), 2);
    assert_eq!(state.confirm(), None);
    assert_eq!(state.screen(), GuiScreen::Working);
}

#[test]
fn run_progress_events_update_the_working_state_and_show_result() {
    let mut state = update_state("game.zip", "/tmp/target");
    state.request_plan();
    assert_eq!(state.working().phase, WorkPhase::Planning);
    state.apply_event(&UpdateEvent::ParsingArchive);
    assert!(
        state
            .working()
            .log
            .iter()
            .any(|line| line.contains("central directory"))
    );

    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 0),
    }));
    assert!(matches!(state.request_run(), Some(GuiCommand::Run(_))));
    assert_eq!(state.working().phase, WorkPhase::Running);

    state.apply_event(&UpdateEvent::FileStarted {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        compressed_size: 100,
        uncompressed_size: 200,
    });
    assert_eq!(state.working().file_index, 1);
    assert_eq!(state.working().file_total, 2);
    assert_eq!(state.working().current_file.as_deref(), Some("file0.txt"));
    state.apply_event(&UpdateEvent::FileFinished {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        uncompressed_size: 200,
    });
    assert_eq!(state.working().bytes_done, 200);
    assert!(
        state
            .working()
            .log
            .iter()
            .any(|line| line.contains("file0.txt"))
    );

    state.apply_run_result(Ok(RunOutcome::Selective(run_report(2, 1))));
    assert_eq!(state.screen(), GuiScreen::Result);
    let result = state.result().expect("result view");
    assert!(
        result
            .lines
            .iter()
            .any(|line| line.contains("2 file(s) written")),
        "result should summarize written files: {:?}",
        result.lines
    );

    state.dismiss_result();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert!(state.plan_view().is_none());
    assert!(state.result().is_none());
}

#[test]
fn torrent_run_completion_prompt_offers_clean_now_or_defer() {
    let mut state = update_state("game.torrent", "/tmp/target");
    state.set_source_mode(SourceMode::Torrent);
    state.set_completion_prompt(true);
    assert!(matches!(state.request_plan(), Some(GuiCommand::Plan(_))));
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    assert!(matches!(state.request_run(), Some(GuiCommand::Run(_))));
    state.apply_run_result(Ok(RunOutcome::Selective(run_report(1, 0))));
    assert_eq!(state.screen(), GuiScreen::Result);

    // Dismissing the result offers cleanup when the prompt is enabled.
    state.dismiss_result();
    assert_eq!(state.screen(), GuiScreen::CompletionPrompt);
    assert_eq!(state.request_clean_work(), Some(GuiCommand::CleanWorkNow));

    // The deferred choice registers the work data for later cleanup.
    let mut other = update_state("game.torrent", "/tmp/target");
    other.set_source_mode(SourceMode::Torrent);
    other.set_completion_prompt(true);
    other.request_plan();
    other.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    other.request_run();
    other.apply_run_result(Ok(RunOutcome::Selective(run_report(1, 0))));
    other.dismiss_result();
    assert_eq!(other.request_defer_work(), Some(GuiCommand::DeferWork));
    other.apply_work_done("Temporary work data kept for later cleanup.".into());
    assert_eq!(other.screen(), GuiScreen::Main);
    assert!(
        other
            .status()
            .is_some_and(|status| status.contains("kept for later"))
    );

    // Archive runs have no torrent work data, so no prompt is shown even
    // when the setting is enabled.
    let mut archive = update_state("game.zip", "/tmp/target");
    archive.set_completion_prompt(true);
    archive.request_plan();
    archive.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    archive.request_run();
    archive.apply_run_result(Ok(RunOutcome::Selective(run_report(1, 0))));
    archive.dismiss_result();
    assert_eq!(archive.screen(), GuiScreen::Main);
}

#[test]
fn completion_prompt_setting_survives_starting_a_flow() {
    let mut state = GuiState::new();
    // The setting comes from persisted settings before any menu action.
    state.set_completion_prompt(true);
    state.select(0);
    state.activate();
    state.set_source_mode(SourceMode::Torrent);
    state.set_source_text("game.torrent");
    state.set_target_text("/tmp/target");
    state.open_options();
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    state.request_run();
    state.apply_run_result(Ok(RunOutcome::Selective(run_report(1, 0))));
    state.dismiss_result();
    assert_eq!(state.screen(), GuiScreen::CompletionPrompt);
}

#[test]
fn cleanup_screen_lists_items_confirms_and_reports_removal() {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Cleanup)
            .unwrap(),
    );
    assert_eq!(state.activate(), Some(GuiCommand::LoadCleanup));
    assert_eq!(state.screen(), GuiScreen::Cleanup);
    assert!(state.cleanup_items().is_empty());

    // Nothing to clean: a hint, no dialog, no command.
    assert_eq!(state.request_cleanup(), None);
    assert_eq!(state.confirm(), None);
    assert_eq!(state.status(), Some("No deferred cleanup data."));

    state.apply_cleanup_list(vec!["/tmp/gameup/work-1".into()]);
    assert_eq!(state.cleanup_items().len(), 1);
    assert_eq!(state.request_cleanup(), None);
    assert_eq!(state.confirm(), Some(GuiConfirm::Cleanup { count: 1 }));
    assert_eq!(state.answer_confirm(true), Some(GuiCommand::CleanupNow));

    state.apply_cleanup_done(CleanupReport {
        removed_items: vec!["/tmp/gameup/work-1".into()],
        bytes_freed: 42,
    });
    assert_eq!(state.screen(), GuiScreen::Main);
    assert!(state.cleanup_items().is_empty());
    assert!(state.status().is_some_and(|status| status.contains("42")));
}

#[test]
fn run_failure_shows_error_and_back_clears_the_flow() {
    let mut state = update_state("game.zip", "/tmp/target");
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    state.request_run();
    state.apply_run_result(Err("disk full".into()));
    assert_eq!(state.screen(), GuiScreen::Error);
    assert_eq!(state.error_text(), Some("disk full"));
    state.back();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert!(state.plan_view().is_none());
    assert!(state.error_text().is_none());
}

#[test]
fn share_flow_lists_tree_excludes_starts_and_stops() {
    use gameup::flow::{ShareRequest, ShareStatus};
    use gameup::share::{ShareEntry, ShareInfo};

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .expect("the menu has a Share item"),
    );
    assert_eq!(state.activate(), None);
    assert_eq!(state.screen(), GuiScreen::Share);
    assert_eq!(state.request_share_list(), None);
    assert_eq!(state.status(), Some("Folder path is required"));

    state.set_share_folder_text("/tmp/pack");
    assert_eq!(
        state.request_share_list(),
        Some(GuiCommand::ListShareEntries {
            folder: PathBuf::from("/tmp/pack")
        })
    );
    state.apply_share_list(Ok(vec![
        ShareEntry {
            path: "a.txt".into(),
            is_dir: false,
            size: 5,
        },
        ShareEntry {
            path: "sub".into(),
            is_dir: true,
            size: 0,
        },
        ShareEntry {
            path: "sub/b.bin".into(),
            is_dir: false,
            size: 10,
        },
    ]));
    assert_eq!(state.screen(), GuiScreen::ShareTree);
    assert_eq!(state.share_entries().len(), 3);
    assert!(!state.is_share_excluded("a.txt"));
    state.set_share_excluded("sub", true);
    state.set_share_excluded("a.txt", true);
    state.set_share_excluded("sub", false);
    assert!(state.is_share_excluded("a.txt"));
    assert!(!state.is_share_excluded("sub"));

    let Some(GuiCommand::Share(req)) = state.request_share() else {
        panic!("expected a Share command");
    };
    assert_eq!(
        req,
        ShareRequest {
            folder: PathBuf::from("/tmp/pack"),
            excluded: [PathBuf::from("a.txt")].into_iter().collect(),
            piece_size: 0,
            port: 6881,
            dht: false,
            lsd: false,
            download_limit: 0,
            upload_limit: 0,
            max_connections: 0,
            peer_ip: None,
        }
    );
    assert_eq!(state.screen(), GuiScreen::ShareStatus);

    let info = ShareInfo {
        name: "pack".into(),
        code: "gameup://share/1/abc".into(),
        info_hash: "0123456789abcdef0123456789abcdef01234567".into(),
        sha256: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into(),
        peer: "127.0.0.1:6881".into(),
        files: 2,
        total_size: 100,
        piece_length: 16384,
        num_pieces: 1,
    };
    state.apply_share_ready(info.clone());
    assert_eq!(state.share_info().unwrap().code, info.code);
    state.apply_share_status(ShareStatus {
        peers: 1,
        uploaded: 99,
        state: "3".into(),
    });
    assert_eq!(state.share_status().unwrap().uploaded, 99);
    assert_eq!(state.request_stop_share(), Some(GuiCommand::StopShare));
    assert_eq!(state.screen(), GuiScreen::Main);
    assert!(state.share_info().is_none());

    // Scan errors and empty folders fail loudly.
    let mut failing = GuiState::new();
    failing.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .unwrap(),
    );
    failing.activate();
    failing.set_share_folder_text("/missing");
    failing.request_share_list();
    failing.apply_share_list(Err("I/O error: missing".into()));
    assert_eq!(failing.screen(), GuiScreen::Error);
    assert!(failing.error_text().unwrap().contains("missing"));
    let mut empty = GuiState::new();
    empty.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .unwrap(),
    );
    empty.activate();
    empty.set_share_folder_text("/empty");
    empty.request_share_list();
    empty.apply_share_list(Ok(vec![]));
    assert_eq!(empty.screen(), GuiScreen::Error);
}

#[test]
fn share_code_source_mode_feeds_the_plan_request() {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Update)
            .unwrap(),
    );
    state.activate();
    state.set_source_mode(SourceMode::ShareCode);
    state.set_source_text("gameup://share/1/abc");
    state.set_target_text("/tmp/target");
    state.open_options();
    let Some(GuiCommand::Plan(req)) = state.request_plan() else {
        panic!("share-code planning must return a Plan command");
    };
    assert_eq!(req.source_mode, SourceMode::ShareCode);
    assert_eq!(req.source, "gameup://share/1/abc");
    // Share-code sources use torrent work data for the completion prompt.
    assert_eq!(state.screen(), GuiScreen::Working);
}

#[test]
fn verify_flow_requests_check_repairs_and_returns_to_menu() {
    use gameup::verify::{VerificationReport, VerifyProblem};

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Verify)
            .expect("the menu has a Verify item"),
    );
    assert_eq!(state.activate(), None);
    assert_eq!(state.action(), Some(GuiAction::Verify));
    assert_eq!(state.screen(), GuiScreen::Setup);
    assert_eq!(state.request_verify(), None);
    assert_eq!(state.status(), Some("Source path is required"));

    state.set_source_text("/tmp/game.zip");
    assert_eq!(state.request_verify(), None);
    assert_eq!(state.status(), Some("Target directory is required"));

    state.set_target_text("/tmp/target");
    let Some(GuiCommand::Verify(req)) = state.request_verify() else {
        panic!("expected a Verify command");
    };
    assert_eq!(req.action, Action::Verify);
    assert_eq!(req.source, "/tmp/game.zip");
    assert_eq!(req.target, PathBuf::from("/tmp/target"));
    assert_eq!(state.screen(), GuiScreen::Working);

    state.apply_verify_result(Ok(VerificationReport {
        checked_files: 2,
        problems: vec![VerifyProblem::Missing {
            path: PathBuf::from("b.txt"),
        }],
    }));
    assert_eq!(state.screen(), GuiScreen::VerifyResult);
    assert!(state.verify_can_repair());

    let Some(GuiCommand::RepairVerify(req)) = state.request_repair_verify() else {
        panic!("expected a RepairVerify command");
    };
    assert_eq!(req.target, PathBuf::from("/tmp/target"));
    assert_eq!(state.screen(), GuiScreen::Working);
    state.apply_verify_repair_result(Ok(VerificationReport {
        checked_files: 2,
        problems: vec![],
    }));
    assert_eq!(state.screen(), GuiScreen::VerifyResult);
    assert!(state.verify_repaired());
    assert!(!state.verify_can_repair());
    assert_eq!(state.request_repair_verify(), None);
    state.dismiss_verify_result();
    assert_eq!(state.screen(), GuiScreen::Main);

    // Back from a problem report abandons the flow.
    state.apply_verify_result(Ok(VerificationReport {
        checked_files: 1,
        problems: vec![VerifyProblem::Missing {
            path: PathBuf::from("x.txt"),
        }],
    }));
    assert_eq!(state.screen(), GuiScreen::VerifyResult);
    state.back();
    assert_eq!(state.screen(), GuiScreen::Main);
    assert!(state.verify_report().is_none());
}

#[test]
fn network_settings_flow_into_gui_requests_and_survive_form_reset() {
    let mut state = GuiState::new();
    state.set_network_options(64, 32, 40, 6_899);
    state.select(0);
    state.activate();
    state.set_source_mode(SourceMode::Torrent);
    state.set_source_text("game.torrent");
    state.set_target_text("/tmp/target");
    state.open_options();
    let Some(GuiCommand::Plan(req)) = state.request_plan() else {
        panic!("expected a Plan command");
    };
    assert_eq!(req.download_limit_kib, 64);
    assert_eq!(req.upload_limit_kib, 32);
    assert_eq!(req.max_connections, 40);
    assert_eq!(req.listen_port, 6_899);

    // Per-run edits map into the next request.
    let mut edited = GuiState::new();
    edited.set_network_options(0, 0, 0, 0);
    edited.select(0);
    edited.activate();
    edited.set_source_mode(SourceMode::Torrent);
    edited.set_source_text("game.torrent");
    edited.set_target_text("/tmp/target");
    edited.open_options();
    edited.options_mut().download_limit_kib = 128;
    edited.options_mut().upload_limit_kib = 16;
    edited.options_mut().max_connections = 12;
    edited.options_mut().listen_port = 7_001;
    let Some(GuiCommand::Plan(req)) = edited.request_plan() else {
        panic!("expected a Plan command");
    };
    assert_eq!(req.download_limit_kib, 128);
    assert_eq!(req.upload_limit_kib, 16);
    assert_eq!(req.max_connections, 12);
    assert_eq!(req.listen_port, 7_001);
}

#[test]
fn gui_profiles_select_a_saved_profile_and_reach_update_and_verify_flows() {
    use gameup::profile::{Profile, ProfileOptions, SourceDescriptor};

    let profile = Profile {
        name: "demo".into(),
        target_dir: "/tmp/target".into(),
        source: SourceDescriptor::Torrent("game.torrent".into()),
        prefix: Some("Game/".into()),
        options: ProfileOptions {
            force_reinstall: false,
            manifest: true,
            history: true,
            delete_orphans: false,
            low_space: true,
            dht: true,
            lsd: true,
            peers: vec!["127.0.0.1:6881".into(), "10.0.0.2:7000".into()],
            download_limit_kib: 64,
            upload_limit_kib: 32,
            max_connections: 40,
            listen_port: 6_899,
            include_filters: vec![],
            exclude_filters: vec![],
        },
    };

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Profiles)
            .expect("the menu has a Profiles item"),
    );
    assert_eq!(state.activate(), Some(GuiCommand::LoadProfiles));
    assert_eq!(state.screen(), GuiScreen::Profiles);

    state.apply_profiles(Ok(vec![profile.clone()]));
    assert_eq!(state.screen(), GuiScreen::Profiles);
    assert_eq!(state.profiles().len(), 1);
    assert_eq!(state.profile_selection(), 0);

    let cmd = state.activate_profile(Action::Update);
    match cmd {
        Some(GuiCommand::ActivateProfile {
            profile: selected,
            action,
        }) => {
            assert_eq!(selected.as_ref(), &profile);
            assert_eq!(action, Action::Update);
        }
        other => panic!("expected an ActivateProfile command, got {other:?}"),
    }
    state.apply_profile_loaded(&profile, Action::Update);
    assert_eq!(state.screen(), GuiScreen::Options);
    assert_eq!(state.action(), Some(GuiAction::Update));
    assert_eq!(state.source_mode(), SourceMode::Torrent);
    assert_eq!(state.source_text(), "game.torrent");
    assert_eq!(state.target_text(), "/tmp/target");
    assert_eq!(state.prefix_text(), "Game/");
    let Some(GuiCommand::Plan(req)) = state.request_plan() else {
        panic!("expected a Plan command from the loaded profile");
    };
    assert_eq!(req.action, Action::Update);
    assert_eq!(req.source_mode, SourceMode::Torrent);
    assert_eq!(req.source, "game.torrent");
    assert_eq!(req.target, PathBuf::from("/tmp/target"));
    assert_eq!(req.prefix.as_deref(), Some("Game/"));
    assert!(req.manifest);
    assert!(!req.delete_orphans);
    assert!(req.low_space);
    assert!(req.dht);
    assert!(req.lsd);
    assert_eq!(req.peers, vec!["127.0.0.1:6881", "10.0.0.2:7000"]);
    assert_eq!(req.download_limit_kib, 64);
    assert_eq!(req.upload_limit_kib, 32);
    assert_eq!(req.max_connections, 40);
    assert_eq!(req.listen_port, 6_899);

    // Loading for verify keeps the verify action through the options page.
    state.apply_profiles(Ok(vec![profile.clone()]));
    let cmd = state.activate_profile(Action::Verify);
    assert!(matches!(
        cmd,
        Some(GuiCommand::ActivateProfile {
            action: Action::Verify,
            ..
        })
    ));
    state.apply_profile_loaded(&profile, Action::Verify);
    assert_eq!(state.screen(), GuiScreen::Options);
    assert_eq!(state.action(), Some(GuiAction::Verify));
    let Some(GuiCommand::Verify(req)) = state.request_verify() else {
        panic!("expected a Verify command from the loaded profile");
    };
    assert_eq!(req.action, Action::Verify);
    assert_eq!(req.source, "game.torrent");
    assert_eq!(req.peers, vec!["127.0.0.1:6881", "10.0.0.2:7000"]);

    // Missing/corrupt storage is reported through the error page, and Back
    // returns to the main menu.
    let mut broken = GuiState::new();
    broken.apply_profiles(Err("cannot load profiles: JSON error".into()));
    assert_eq!(broken.screen(), GuiScreen::Error);
    assert!(
        broken
            .error_text()
            .unwrap_or_default()
            .contains("cannot load profiles")
    );
    broken.back();
    assert_eq!(broken.screen(), GuiScreen::Main);
}
