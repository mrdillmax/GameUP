//! Headless state-transition tests for the TUI state model (SPEC C6 / T5).
//!
//! The model is fed crossterm events and core `UpdateEvent`s without a real
//! terminal; these tests assert screen transitions, selections, and the
//! commands the model asks the front-end to execute.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use gameup::diff::ChangeReason;
use gameup::disk::DiskAccounting;
use gameup::lifecycle::CleanupReport;
use gameup::reinstall::{ArchiveFormat, ReinstallPlan, ReinstallReport};
use gameup::tui::model::{
    Action, Command, Confirm, Model, OptionRow, PlanOutcome, PlanSection, RunOutcome, Screen,
    SourceMode, TargetState, WorkPhase, peers_text_column,
};
use gameup::updater::{PlanSummary, PlannedChange, UpdateEvent, UpdateReport};
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn mouse(kind: MouseEventKind) -> MouseEvent {
    MouseEvent {
        kind,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }
}

/// Left click at the center of a layout region.
fn click(rect: Rect) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + rect.width / 2,
        row: rect.y + rect.height / 2,
        modifiers: KeyModifiers::NONE,
    }
}

/// Left click at an explicit position.
fn click_at(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn type_text(model: &mut Model, text: &str) {
    for ch in text.chars() {
        model.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
}

#[test]
fn main_menu_moves_selection_and_quit_key_exits() {
    let mut model = Model::new();
    assert_eq!(model.screen(), Screen::Main);
    assert_eq!(model.main_selection(), 0);

    assert_eq!(model.handle_key(key(KeyCode::Down)), None);
    assert_eq!(model.main_selection(), 1);
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.main_selection(), 2);
    model.handle_key(key(KeyCode::Up));
    assert_eq!(model.main_selection(), 1);

    // j/k are keyboard equivalents of Down/Up.
    model.handle_key(key(KeyCode::Char('j')));
    assert_eq!(model.main_selection(), 2);
    model.handle_key(key(KeyCode::Char('k')));
    assert_eq!(model.main_selection(), 1);

    // On Main, 'q' quits.
    model.handle_key(key(KeyCode::Up));
    assert_eq!(model.main_selection(), 0);
    assert_eq!(
        model.handle_key(key(KeyCode::Char('q'))),
        Some(Command::Quit)
    );
}

#[test]
fn menu_items_open_their_screens() {
    let mut model = Model::new();

    // Update (item 0) opens the source form with action Update.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Source);
    assert_eq!(model.action(), Some(Action::Update));
    // Esc returns to Main keeping the menu selection.
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);
    assert_eq!(model.main_selection(), 0);

    // Install (item 1) opens the source form with action Install.
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Source);
    assert_eq!(model.action(), Some(Action::Install));
    model.handle_key(key(KeyCode::Esc));

    // Verify (item 2) opens the source form with action Verify.
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Source);
    assert_eq!(model.action(), Some(Action::Verify));
    model.handle_key(key(KeyCode::Esc));

    // Profiles (item 3) opens the saved-profile list and asks the front-end
    // to load profiles.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(
        model.handle_key(key(KeyCode::Enter)),
        Some(Command::LoadProfiles)
    );
    assert_eq!(model.screen(), Screen::Profiles);
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);

    // Share (item 4) opens the folder-share form.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::ShareFolder);
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);

    // Cleanup (item 5) opens the cleanup screen and asks the front-end to
    // load the deferred-cleanup registry.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(
        model.handle_key(key(KeyCode::Enter)),
        Some(Command::LoadCleanup)
    );
    assert_eq!(model.screen(), Screen::Cleanup);
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);

    // Help (item 6) opens the help screen.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::Help);
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);

    // Quit (item 7) emits the Quit command.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.handle_key(key(KeyCode::Enter)), Some(Command::Quit));
}

#[test]
fn source_screen_switches_mode_and_types_path() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // Update -> Source
    assert_eq!(model.screen(), Screen::Source);
    assert_eq!(model.source_mode(), SourceMode::Archive);

    // Tab cycles between local archive, torrent, and share-code sources.
    model.handle_key(key(KeyCode::Tab));
    assert_eq!(model.source_mode(), SourceMode::Torrent);
    model.handle_key(key(KeyCode::Tab));
    assert_eq!(model.source_mode(), SourceMode::ShareCode);
    model.handle_key(key(KeyCode::Tab));
    assert_eq!(model.source_mode(), SourceMode::Archive);

    // Typing fills the input; Backspace deletes the previous character.
    type_text(&mut model, "game.zi");
    assert_eq!(model.source_text(), "game.zi");
    model.handle_key(key(KeyCode::Backspace));
    assert_eq!(model.source_text(), "game.z");
    type_text(&mut model, "p");
    assert_eq!(model.source_text(), "game.zp");

    // Left/Right/Home/End move the cursor inside the input.
    model.handle_key(key(KeyCode::Left));
    type_text(&mut model, "i");
    assert_eq!(model.source_text(), "game.zip");
    model.handle_key(key(KeyCode::Home));
    model.handle_key(key(KeyCode::Right));
    type_text(&mut model, "X");
    assert_eq!(model.source_text(), "gXame.zip");
    model.handle_key(key(KeyCode::End));
    model.handle_key(key(KeyCode::Backspace));
    assert_eq!(model.source_text(), "gXame.zi");

    // Enter on a non-empty source advances to the target form.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Target);
    assert_eq!(model.target_text(), "");
}

#[test]
fn empty_source_is_rejected_with_a_status_hint() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // -> Source
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(
        model.screen(),
        Screen::Source,
        "empty path must not advance"
    );
    assert!(model.status().is_some());

    // Typing clears the hint; Esc returns to Main.
    type_text(&mut model, "x");
    assert!(model.status().is_none());
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);
}

#[test]
fn target_and_prefix_forms_advance_and_go_back() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // -> Source
    type_text(&mut model, "/tmp/game.zip");
    model.handle_key(key(KeyCode::Enter)); // -> Target
    assert_eq!(model.screen(), Screen::Target);

    // Empty target is rejected like the empty source.
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::Target);
    assert!(model.status().is_some());

    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    assert_eq!(model.screen(), Screen::Prefix);

    // Esc goes back one step, keeping typed text.
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Target);
    assert_eq!(model.target_text(), "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix again
    assert_eq!(model.screen(), Screen::Prefix);

    // Prefix is optional: Enter with an empty prefix reaches Options.
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
    model.handle_key(key(KeyCode::Esc)); // -> Prefix
    assert_eq!(model.screen(), Screen::Prefix);

    // A typed prefix is kept.
    type_text(&mut model, "Game/");
    assert_eq!(model.prefix_text(), "Game/");
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
    model.handle_key(key(KeyCode::Esc)); // -> Prefix
    assert_eq!(model.prefix_text(), "Game/");

    // Full Esc chain back to Main.
    model.handle_key(key(KeyCode::Esc)); // -> Target
    model.handle_key(key(KeyCode::Esc)); // -> Source
    assert_eq!(model.screen(), Screen::Source);
    model.handle_key(key(KeyCode::Esc)); // -> Main
    assert_eq!(model.screen(), Screen::Main);
}

/// Walk the Update form up to the Options screen.
#[test]
fn mouse_click_on_the_peers_row_places_the_cursor_in_the_text() {
    let mut model = Model::new();
    to_torrent_options(&mut model, "game.torrent", "/tmp/target", "");

    // Move to the peers row (the torrent options include filters now).
    for _ in 0..9 {
        model.handle_key(key(KeyCode::Down));
    }
    assert_eq!(model.options_selection(), 9);
    type_text(&mut model, "127.0.0.1:6881");

    // The row renders the selection prefix and the peers label before the
    // text; a click on the 4th character of the text must place the cursor
    // there, not somewhere inside the label.
    let r = model.regions();
    let row = r.option_rows[9];
    let column = row.x + peers_text_column() as u16 + 3;
    model.handle_mouse(&click_at(column, row.y));
    assert_eq!(model.text_cursor(), 3);
}

#[test]
fn mouse_clicks_on_form_and_options_buttons_match_their_keys() {
    let mut model = Model::new();
    let r = model.regions();

    // Main -> Source via a menu-row click.
    model.handle_mouse(&click(r.menu[0]));
    assert_eq!(model.screen(), Screen::Source);
    let r = model.regions();

    // Back on the source form returns to the menu (Esc equivalent).
    model.handle_mouse(&click(r.secondary));
    assert_eq!(model.screen(), Screen::Main);

    // Continue with an empty input only sets a hint (Enter equivalent).
    model.handle_mouse(&click(r.menu[0]));
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Source);

    // Typing and Continue advance to the Target form.
    type_text(&mut model, "game.zip");
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Target);
    let r = model.regions();

    // Back from Target returns to Source.
    model.handle_mouse(&click(r.secondary));
    assert_eq!(model.screen(), Screen::Source);

    // Continue with the source filled advances to Target; Continue with an
    // empty target only hints; after typing, Continue reaches Prefix.
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Target);
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Target);
    type_text(&mut model, "/tmp/target");
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Prefix);

    // Continue on the (optional) prefix reaches Options.
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Options);
    let r = model.regions();

    // Back on Options returns to the Prefix form.
    model.handle_mouse(&click(r.secondary));
    assert_eq!(model.screen(), Screen::Prefix);
}

fn to_options(model: &mut Model, source: &str, target: &str) {
    model.handle_key(key(KeyCode::Enter)); // Main -> Source
    type_text(model, source);
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(model, target);
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
}

/// Walk the form up to the Options screen in torrent mode, optionally with a
/// prefix.
fn to_torrent_options(model: &mut Model, source: &str, target: &str, prefix: &str) {
    model.handle_key(key(KeyCode::Enter)); // Main -> Source
    model.handle_key(key(KeyCode::Tab)); // Torrent mode
    type_text(model, source);
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(model, target);
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    type_text(model, prefix);
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
}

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
fn plan_phase_streams_events_and_reaches_plan_screen() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");

    let cmd = model.handle_key(key(KeyCode::Enter));
    assert!(matches!(cmd, Some(Command::Plan(_))));
    assert_eq!(model.screen(), Screen::Working);
    assert_eq!(model.working().phase, WorkPhase::Planning);

    model.apply_event(&UpdateEvent::ParsingArchive);
    assert!(
        model
            .working()
            .log
            .iter()
            .any(|l| l.contains("central directory")),
        "planning log should mention the archive parse phase"
    );

    model.apply_event(&UpdateEvent::TorrentMetadata {
        archive_size: 1000,
        piece_length: 256,
        pieces_total: 4,
    });
    assert!(model.working().status_line.is_some());

    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 1),
    }));
    assert_eq!(model.screen(), Screen::Plan);
    let view = model.plan_view().expect("plan view");
    assert_eq!(view.outcome.change_count(), 2);
    assert_eq!(view.outcome.delete_count(), 1);
}

#[test]
fn run_phase_tracks_progress_and_shows_result() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Plan command + Working
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 0),
    }));
    assert_eq!(model.screen(), Screen::Plan);

    // No deletions: Enter starts the run directly.
    let cmd = model.handle_key(key(KeyCode::Enter));
    assert!(matches!(cmd, Some(Command::Run(_))));
    assert_eq!(model.screen(), Screen::Working);
    assert_eq!(model.working().phase, WorkPhase::Running);

    model.apply_event(&UpdateEvent::FileStarted {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        compressed_size: 100,
        uncompressed_size: 200,
    });
    assert_eq!(model.working().file_index, 1);
    assert_eq!(model.working().file_total, 2);
    assert_eq!(model.working().current_file.as_deref(), Some("file0.txt"));

    model.apply_event(&UpdateEvent::FileFinished {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        uncompressed_size: 200,
    });
    assert_eq!(model.working().bytes_done, 200);
    assert!(model.working().log.iter().any(|l| l.contains("file0.txt")));

    let report = UpdateReport {
        plan: plan_summary(2, 0),
        files_written: 2,
        files_deleted: 0,
        files_kept: vec![],
        bytes_written: 400,
        torrent: None,
    };
    model.apply_run_result(Ok(RunOutcome::Selective(report)));
    assert_eq!(model.screen(), Screen::Result);
    let result = model.result().expect("result view");
    assert!(
        result.lines.iter().any(|l| l.contains("2 file(s) written")),
        "result should summarize written files: {:?}",
        result.lines
    );

    // Dismissing the result returns to Main and clears the flow state.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Main);
    assert!(model.plan_view().is_none());
    assert!(model.result().is_none());
}

#[test]
fn plan_failure_shows_the_error_screen() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Err("archive not found".into()));
    assert_eq!(model.screen(), Screen::Error);
    assert_eq!(model.error_text(), Some("archive not found"));
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Main);
    assert_eq!(model.error_text(), None);
}

/// Run a torrent update through plan+run to the result screen.
fn to_torrent_result(model: &mut Model) {
    to_torrent_options(model, "game.torrent", "/tmp/target", "");
    let cmd = model.handle_key(key(KeyCode::Enter)); // -> Plan
    assert!(matches!(cmd, Some(Command::Plan(_))));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    model.handle_key(key(KeyCode::Enter)); // -> Run
    model.apply_run_result(Ok(RunOutcome::Selective(UpdateReport {
        plan: plan_summary(1, 0),
        files_written: 1,
        files_deleted: 0,
        files_kept: vec![],
        bytes_written: 200,
        torrent: None,
    })));
    assert_eq!(model.screen(), Screen::Result);
}

#[test]
fn torrent_run_completion_prompt_offers_clean_now_or_defer() {
    let mut model = Model::new();
    model.set_completion_prompt(true);
    to_torrent_result(&mut model);

    // With the completion prompt enabled and torrent work data present,
    // dismissing the result offers cleanup choices.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::CompletionPrompt);
    assert_eq!(
        model.handle_key(key(KeyCode::Char('y'))),
        Some(Command::CleanWorkNow)
    );

    // A deferred choice registers the work data for later cleanup.
    let mut model2 = Model::new();
    model2.set_completion_prompt(true);
    to_torrent_result(&mut model2);
    model2.handle_key(key(KeyCode::Enter)); // result -> prompt
    assert_eq!(model2.screen(), Screen::CompletionPrompt);
    assert_eq!(
        model2.handle_key(key(KeyCode::Char('n'))),
        Some(Command::DeferWork)
    );
    // The front-end reports the outcome; the model returns to Main.
    model2.apply_work_done("Temporary work data kept for later cleanup.".into());
    assert_eq!(model2.screen(), Screen::Main);

    // Enter is the safe "no" here too, like in the confirmation dialogs.
    let mut model3 = Model::new();
    model3.set_completion_prompt(true);
    to_torrent_result(&mut model3);
    model3.handle_key(key(KeyCode::Enter)); // result -> prompt
    assert_eq!(model3.screen(), Screen::CompletionPrompt);
    assert_eq!(
        model3.handle_key(key(KeyCode::Enter)),
        Some(Command::DeferWork)
    );
}

#[test]
fn plan_screen_navigates_sections_and_toggles_keep() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // plan command
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 2),
    }));
    assert_eq!(model.screen(), Screen::Plan);
    assert_eq!(model.plan_view().unwrap().section, PlanSection::Changes);
    assert_eq!(model.plan_view().unwrap().selection, 0);

    // Down moves within the changes section and clamps at the end.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.plan_view().unwrap().selection, 1);
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.plan_view().unwrap().selection, 1);

    // Tab switches to the deletions section.
    model.handle_key(key(KeyCode::Tab));
    assert_eq!(model.plan_view().unwrap().section, PlanSection::Deletions);
    assert_eq!(model.plan_view().unwrap().selection, 0);

    // Space toggles keep on the selected deletion row.
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.keep_selection().contains(Path::new("old0.bin")));
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.keep_selection().is_empty());

    // Down moves within the deletions section.
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.plan_view().unwrap().selection, 1);

    // Mouse wheel scrolls the plan list.
    model.handle_mouse(&mouse(MouseEventKind::ScrollDown));
    assert!(model.plan_view().unwrap().scroll > 0);
    model.handle_mouse(&mouse(MouseEventKind::ScrollUp));
    assert_eq!(model.plan_view().unwrap().scroll, 0);

    // PageUp/PageDown are the keyboard equivalents of the wheel.
    model.handle_key(key(KeyCode::PageDown));
    assert_eq!(model.plan_view().unwrap().scroll, 1);
    model.handle_key(key(KeyCode::PageUp));
    assert_eq!(model.plan_view().unwrap().scroll, 0);
    model.handle_key(key(KeyCode::PageUp));
    assert_eq!(model.plan_view().unwrap().scroll, 0, "PageUp clamps at 0");

    // Esc returns to Options keeping the plan.
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Options);
}

#[test]
fn deletion_confirmation_counts_only_unkept_files() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));

    // Keep one of the two deletions.
    model.handle_key(key(KeyCode::Tab)); // -> Deletions
    model.handle_key(key(KeyCode::Char(' '))); // keep old0.bin
    assert!(model.keep_selection().contains(Path::new("old0.bin")));

    // Enter confirms only the remaining deletion.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.confirm(), Some(&Confirm::Deletion { count: 1 }));

    // Confirming runs with confirm_delete and the keep set.
    let cmd = model.handle_key(key(KeyCode::Char('y')));
    let req = match cmd {
        Some(Command::Run(req)) => req,
        other => panic!("expected a Run command, got {other:?}"),
    };
    assert!(req.confirm_delete);
    assert!(req.keep_files.contains(Path::new("old0.bin")));
    assert_eq!(model.screen(), Screen::Working);
}

#[test]
fn keeping_all_deletions_runs_without_confirmation() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));
    model.handle_key(key(KeyCode::Tab));
    model.handle_key(key(KeyCode::Char(' '))); // keep old0.bin
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Char(' '))); // keep old1.bin

    // Nothing is left to delete: run directly, no confirmation needed.
    let cmd = model.handle_key(key(KeyCode::Enter));
    let req = match cmd {
        Some(Command::Run(req)) => req,
        other => panic!("expected a Run command, got {other:?}"),
    };
    assert!(!req.confirm_delete);
    assert_eq!(req.keep_files.len(), 2);
}

#[test]
fn cleanup_screen_lists_items_and_confirms_removal() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // Cleanup (item 5)
    model.handle_key(key(KeyCode::Enter)); // -> Cleanup + LoadCleanup
    assert_eq!(model.screen(), Screen::Cleanup);
    assert!(model.cleanup_items().is_empty());

    model.apply_cleanup_list(vec!["/tmp/gameup/work-1".into()]);
    assert_eq!(model.cleanup_items().len(), 1);

    // Enter asks for confirmation; 'y' removes the items now.
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.confirm(), Some(&Confirm::Cleanup { count: 1 }));
    assert_eq!(
        model.handle_key(key(KeyCode::Char('y'))),
        Some(Command::CleanupNow)
    );

    model.apply_cleanup_done(CleanupReport {
        removed_items: vec!["/tmp/gameup/work-1".into()],
        bytes_freed: 42,
    });
    assert_eq!(model.screen(), Screen::Main);
    assert!(model.cleanup_items().is_empty());
    assert!(model.status().unwrap().contains("42"));
}

#[test]
fn mouse_clicks_map_to_menu_tabs_rows_and_buttons() {
    let mut model = Model::new();
    model.set_size(80, 24);

    // Clicking the Cleanup menu row selects and activates it.
    let r = model.regions();
    let cmd = model.handle_mouse(&click(r.menu[5]));
    assert_eq!(cmd, Some(Command::LoadCleanup));
    assert_eq!(model.screen(), Screen::Cleanup);
    assert_eq!(model.main_selection(), 5);
    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);

    // Source screen: clicking a tab switches the mode; clicking the input
    // places the cursor. (The menu selection stayed on Cleanup, so click
    // row 0 to reach Source.)
    let r = model.regions();
    model.handle_mouse(&click(r.menu[0])); // -> Source
    let r = model.regions();
    model.handle_mouse(&click(r.source_tabs[1]));
    assert_eq!(model.source_mode(), SourceMode::Torrent);
    model.handle_mouse(&click(r.source_tabs[0]));
    assert_eq!(model.source_mode(), SourceMode::Archive);

    type_text(&mut model, "ab");
    model.handle_mouse(&click_at(r.input.x + 1, r.input.y));
    type_text(&mut model, "X");
    assert_eq!(model.source_text(), "aXb");
}

#[test]
fn mouse_click_toggles_option_rows_and_starts_plan() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");

    let r = model.regions();
    assert_eq!(r.option_rows.len(), 7);

    // Clicking a checkbox row selects and toggles it.
    model.handle_mouse(&click(r.option_rows[1])); // manifest
    assert_eq!(model.options_selection(), 1);
    assert!(model.options().manifest);

    // Clicking Start (primary button) plans.
    let cmd = model.handle_mouse(&click(r.primary));
    assert!(matches!(cmd, Some(Command::Plan(_))));
    assert_eq!(model.screen(), Screen::Working);
}

#[test]
fn mouse_clicks_scroll_select_and_toggle_on_plan_screen() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));
    let r = model.regions();

    // Clicking a changes data row selects it; the first row of the region
    // is the section header, data starts one row below it.
    model.handle_mouse(&click_at(r.plan_changes.x + 2, r.plan_changes.y + 1));
    assert_eq!(model.plan_view().unwrap().section, PlanSection::Changes);
    assert_eq!(model.plan_view().unwrap().selection, 0);

    // Clicking the header row itself is a no-op.
    model.handle_mouse(&click_at(r.plan_changes.x + 2, r.plan_changes.y));
    assert_eq!(model.plan_view().unwrap().selection, 0);

    // Clicking a deletion data row selects and toggles keep.
    model.handle_mouse(&click_at(r.plan_deletes.x + 2, r.plan_deletes.y + 1));
    assert_eq!(model.plan_view().unwrap().section, PlanSection::Deletions);
    assert_eq!(model.plan_view().unwrap().selection, 0);
    assert!(model.keep_selection().contains(Path::new("old0.bin")));

    // Start with one pending deletion asks for confirmation.
    let cmd = model.handle_mouse(&click(r.primary));
    assert_eq!(cmd, None);
    assert_eq!(model.confirm(), Some(&Confirm::Deletion { count: 1 }));
    model.handle_key(key(KeyCode::Char('n')));

    // The deletions header click is a no-op: selection and keep set are
    // unchanged.
    model.handle_mouse(&click_at(r.plan_deletes.x + 2, r.plan_deletes.y));
    assert_eq!(model.plan_view().unwrap().selection, 0);
    assert!(!model.keep_selection().contains(Path::new("old1.bin")));

    // After scrolling, the data row under the click maps through the offset.
    model.handle_mouse(&mouse(MouseEventKind::ScrollDown));
    model.handle_mouse(&click_at(r.plan_deletes.x + 2, r.plan_deletes.y + 1));
    assert!(model.keep_selection().contains(Path::new("old1.bin")));

    // With nothing left to delete, Start runs directly.
    let cmd = model.handle_mouse(&click(r.primary));
    let req = match cmd {
        Some(Command::Run(req)) => req,
        other => panic!("expected a Run command, got {other:?}"),
    };
    assert_eq!(req.keep_files.len(), 2);
}

#[test]
fn mouse_clicks_resolve_confirmation_and_result_screens() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.set_completion_prompt(true);

    // Low-space risk dialog: the Yes button confirms.
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // low-space row
    model.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(model.confirm(), Some(&Confirm::LowSpaceRisk));
    let r = model.regions();
    model.handle_mouse(&click(r.confirm_yes));
    assert_eq!(model.confirm(), None);
    assert!(model.options().low_space);

    // Result screen: clicking OK leads to the completion prompt; its
    // buttons choose clean-now or defer. (Fresh model: the low-space
    // scenario above ends on the Options screen.)
    let mut model = Model::new();
    model.set_size(80, 24);
    model.set_completion_prompt(true);
    to_torrent_result(&mut model);
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::CompletionPrompt);
    let r = model.regions();
    let cmd = model.handle_mouse(&click(r.secondary));
    assert_eq!(cmd, Some(Command::DeferWork));
    model.apply_work_done("kept for later".into());
    assert_eq!(model.screen(), Screen::Main);
}

#[test]
fn mouse_clicks_drive_cleanup_and_error_screens() {
    let mut model = Model::new();
    model.set_size(80, 24);

    // Cleanup screen: primary opens the confirmation, Yes removes now.
    let r = model.regions();
    let cmd = model.handle_mouse(&click(r.menu[5]));
    assert_eq!(cmd, Some(Command::LoadCleanup));
    model.apply_cleanup_list(vec!["/tmp/gameup/work-1".into()]);
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.confirm(), Some(&Confirm::Cleanup { count: 1 }));
    let r = model.regions();
    let cmd = model.handle_mouse(&click(r.confirm_yes));
    assert_eq!(cmd, Some(Command::CleanupNow));

    // Error screen: clicking OK dismisses back to Main.
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Err("boom".into()));
    assert_eq!(model.screen(), Screen::Error);
    let r = model.regions();
    model.handle_mouse(&click(r.primary));
    assert_eq!(model.screen(), Screen::Main);
}

#[test]
fn reinstall_result_summarizes_extraction() {
    let mut model = Model::new();
    to_options(&mut model, "game.7z", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Reinstall {
        plan: plan_summary(3, 0),
        format: "7z".into(),
        reason: "selective extraction is not possible".into(),
    }));
    assert_eq!(model.screen(), Screen::Plan);
    let view = model.plan_view().expect("plan view");
    assert!(view.outcome.is_reinstall());

    model.handle_key(key(KeyCode::Enter)); // -> Run
    let report = ReinstallReport {
        plan: ReinstallPlan {
            format: ArchiveFormat::SevenZip,
            plan: plan_summary(3, 0),
            total_entries: 8,
            total_uncompressed: 800,
            archive_size: 400,
            reason: "selective extraction is not possible".into(),
            filtered_preserved: vec![],
            filtered_out_paths: vec![],
        },
        extracted_entries: 8,
        extracted_bytes: 800,
        files_kept: vec![],
    };
    model.apply_run_result(Ok(RunOutcome::Reinstall(report)));
    assert_eq!(model.screen(), Screen::Result);
    let result = model.result().expect("result view");
    assert!(
        result.lines.iter().any(|l| l.contains("8 entries")),
        "result should summarize extracted entries: {:?}",
        result.lines
    );
}

#[test]
fn options_defaults_and_toggles() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");

    let opts = model.options();
    assert!(!opts.force_reinstall);
    assert!(!opts.manifest);
    assert!(!opts.history);
    assert!(opts.delete_orphans, "orphan deletion is on by default");
    assert!(!opts.low_space);
    assert_eq!(model.options_selection(), 0);

    // Space toggles the selected checkbox row.
    model.handle_key(key(KeyCode::Down)); // manifest
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.options().manifest);

    model.handle_key(key(KeyCode::Down)); // history
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.options().history);

    model.handle_key(key(KeyCode::Down)); // delete orphans
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(!model.options().delete_orphans);

    // Selection clamps at the last row (no low-space confirm yet).
    model.handle_key(key(KeyCode::Down)); // low-space row index 4
    assert_eq!(model.options_selection(), 4);
    model.handle_key(key(KeyCode::Down)); // include filters
    model.handle_key(key(KeyCode::Down)); // exclude filters, last row
    assert_eq!(model.options_selection(), 6);
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.options_selection(), 6);
}

#[test]
fn low_space_toggle_requires_risk_confirmation() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");

    // Move to the low-space row and toggle it on: a risk dialog appears and
    // the option stays off until confirmed.
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    assert_eq!(model.options_selection(), 4);
    model.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(model.confirm(), Some(&Confirm::LowSpaceRisk));
    assert!(!model.options().low_space);

    // 'n' cancels: option stays off, dialog closes.
    model.handle_key(key(KeyCode::Char('n')));
    assert_eq!(model.confirm(), None);
    assert!(!model.options().low_space);

    // Toggling again and confirming with 'y' enables the mode.
    model.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(model.confirm(), Some(&Confirm::LowSpaceRisk));
    model.handle_key(key(KeyCode::Char('y')));
    assert_eq!(model.confirm(), None);
    assert!(model.options().low_space);

    // Toggling off needs no confirmation.
    model.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(model.confirm(), None);
    assert!(!model.options().low_space);
}

#[test]
fn options_enter_emits_plan_request_with_form_snapshot() {
    let mut model = Model::new();
    to_options(&mut model, "game.zip", "/tmp/target");

    // Turn manifest and low-space (confirmed) on.
    model.handle_key(key(KeyCode::Down)); // manifest (row 1)
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Down)); // history (row 2)
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Down)); // orphans (row 3)
    model.handle_key(key(KeyCode::Down)); // low-space (row 4)
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Char('y')));

    let cmd = model.handle_key(key(KeyCode::Enter));
    let req = match cmd {
        Some(Command::Plan(req)) => req,
        other => panic!("expected a Plan command, got {other:?}"),
    };
    assert_eq!(req.action, Action::Update);
    assert_eq!(req.source_mode, SourceMode::Archive);
    assert_eq!(req.source, "game.zip");
    assert_eq!(req.target, std::path::Path::new("/tmp/target"));
    assert_eq!(req.prefix, None);
    assert!(req.manifest);
    assert!(req.history);
    assert!(req.delete_orphans);
    assert!(req.low_space);
    assert!(!req.force_reinstall);
    assert!(!req.confirm_delete);
    assert!(req.keep_files.is_empty());
}

#[test]
fn torrent_options_expose_peers_dht_and_lsd() {
    let mut model = Model::new();
    to_torrent_options(&mut model, "game.torrent", "/tmp/target", "Game/");

    // Torrent mode has DHT, LSD, and peers rows after the common + filter ones.
    for _ in 0..7 {
        model.handle_key(key(KeyCode::Down));
    }
    model.handle_key(key(KeyCode::Char(' '))); // DHT (row 7)
    model.handle_key(key(KeyCode::Down)); // LSD (row 8)
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Down)); // peers (row 9)
    assert_eq!(model.options_selection(), 9);

    // Printable keys type into the peers input.
    type_text(&mut model, "127.0.0.1:6881 10.0.0.2:51413");
    assert_eq!(model.peers_text(), "127.0.0.1:6881 10.0.0.2:51413");

    // Ctrl/Alt-modified characters never leak into text inputs.
    model.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(model.peers_text(), "127.0.0.1:6881 10.0.0.2:51413");

    let cmd = model.handle_key(key(KeyCode::Enter));
    let req = match cmd {
        Some(Command::Plan(req)) => req,
        other => panic!("expected a Plan command, got {other:?}"),
    };
    assert_eq!(req.source_mode, SourceMode::Torrent);
    assert_eq!(req.source, "game.torrent");
    assert_eq!(req.prefix.as_deref(), Some("Game/"));
    assert!(req.dht);
    assert!(req.lsd);
    assert_eq!(req.peers, vec!["127.0.0.1:6881", "10.0.0.2:51413"]);
}

#[test]
fn install_options_start_a_target_check_before_planning() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Down)); // Install
    model.handle_key(key(KeyCode::Enter)); // -> Source
    type_text(&mut model, "game.zip");
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(&mut model, "/tmp/new-game");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    model.handle_key(key(KeyCode::Enter)); // -> Options

    // Install checks the target directory before planning.
    let cmd = model.handle_key(key(KeyCode::Enter));
    assert_eq!(
        cmd,
        Some(Command::TargetCheck {
            target: "/tmp/new-game".into()
        })
    );

    // A non-empty target asks for replacement confirmation; confirming
    // proceeds to planning on the Working screen (progress must be shown).
    model.apply_target_check(TargetState::NonEmpty);
    assert_eq!(model.confirm(), Some(&Confirm::InstallReplace));
    let cmd = model.handle_key(key(KeyCode::Char('y')));
    let req = match cmd {
        Some(Command::Plan(req)) => req,
        other => panic!("expected a Plan command after replacement confirmation, got {other:?}"),
    };
    assert_eq!(req.action, Action::Install);
    assert_eq!(req.target, std::path::Path::new("/tmp/new-game"));
    assert_eq!(model.screen(), Screen::Working);
    assert_eq!(model.working().phase, WorkPhase::Planning);

    // An empty/missing target plans directly from the check itself.
    let mut model2 = Model::new();
    model2.handle_key(key(KeyCode::Down));
    model2.handle_key(key(KeyCode::Enter));
    type_text(&mut model2, "g");
    model2.handle_key(key(KeyCode::Enter));
    type_text(&mut model2, "t");
    model2.handle_key(key(KeyCode::Enter));
    model2.handle_key(key(KeyCode::Enter));
    let cmd = model2.handle_key(key(KeyCode::Enter)); // Options -> TargetCheck
    assert!(matches!(cmd, Some(Command::TargetCheck { .. })));
    let cmd = model2.apply_target_check(TargetState::Empty);
    assert!(matches!(cmd, Some(Command::Plan(_))));
}
#[test]
fn help_screen_scrolls_with_page_keys_and_wheel() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // Help (item 6)
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Help);

    // PageUp/PageDown are the keyboard equivalents of the mouse wheel.
    model.handle_key(key(KeyCode::PageDown));
    assert_eq!(model.help_scroll(), 1);
    model.handle_key(key(KeyCode::PageDown));
    assert_eq!(model.help_scroll(), 2);
    model.handle_key(key(KeyCode::PageUp));
    assert_eq!(model.help_scroll(), 1);
    model.handle_key(key(KeyCode::PageUp));
    assert_eq!(model.help_scroll(), 0);
    model.handle_key(key(KeyCode::PageUp));
    assert_eq!(model.help_scroll(), 0, "PageUp clamps at 0");

    // The wheel keeps the same scroll offset.
    model.handle_mouse(&mouse(MouseEventKind::ScrollDown));
    assert_eq!(model.help_scroll(), 1);
    model.handle_mouse(&mouse(MouseEventKind::ScrollUp));
    assert_eq!(model.help_scroll(), 0);

    model.handle_key(key(KeyCode::Esc));
    assert_eq!(model.screen(), Screen::Main);
}

#[test]
fn text_cursor_follows_the_active_form_input() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // -> Source
    type_text(&mut model, "game.zip");
    model.handle_key(key(KeyCode::Home));
    assert_eq!(model.text_cursor(), 0);
    model.handle_key(key(KeyCode::Right));
    model.handle_key(key(KeyCode::Right));
    assert_eq!(model.text_cursor(), 2);

    // Each form screen reports its own input cursor.
    model.handle_key(key(KeyCode::Enter)); // -> Target
    assert_eq!(model.text_cursor(), 0);
    type_text(&mut model, "/tmp/target");
    assert_eq!(model.text_cursor(), 11);
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    assert_eq!(model.text_cursor(), 0);

    // Options in archive mode has no text row: the caret rests at 0.
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.text_cursor(), 0);

    // In torrent mode the peers row reports the peers-input cursor.
    let mut torrent = Model::new();
    to_torrent_options(&mut torrent, "game.torrent", "/tmp/target", "");
    for _ in 0..9 {
        torrent.handle_key(key(KeyCode::Down)); // peers row
    }
    type_text(&mut torrent, "1.2.3.4:1");
    assert_eq!(torrent.text_cursor(), 9);
    torrent.handle_key(key(KeyCode::Up));
    assert_eq!(torrent.text_cursor(), 0, "off the peers row: no caret");
}

#[test]
fn async_errors_reach_the_error_screen() {
    let mut model = Model::new();
    // Front-end failures that do not come from plan/run (e.g. a corrupt
    // cleanup registry) reach the model as plain display strings.
    model.apply_error("registry is corrupted".into());
    assert_eq!(model.screen(), Screen::Error);
    assert_eq!(model.error_text(), Some("registry is corrupted"));
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Main);
    assert!(model.error_text().is_none());
}

#[test]
fn tui_share_flow_lists_tree_excludes_and_reports_share_code() {
    use gameup::flow::{ShareRequest, ShareStatus};
    use gameup::share::{ShareEntry, ShareInfo};

    let mut model = Model::new();
    model.handle_key(key(KeyCode::Down)); // Install
    model.handle_key(key(KeyCode::Down)); // Verify
    model.handle_key(key(KeyCode::Down)); // Profiles
    model.handle_key(key(KeyCode::Down)); // Share (item 4)
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::ShareFolder);

    // An empty folder is rejected before scanning.
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.status(), Some("Folder path is required"));

    type_text(&mut model, "/tmp/pack");
    let cmd = model.handle_key(key(KeyCode::Enter));
    assert_eq!(cmd, Some(Command::ListShare("/tmp/pack".into())));
    model.apply_share_entries(Ok(vec![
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
    assert_eq!(model.screen(), Screen::ShareTree);
    assert_eq!(model.share_entries().len(), 3);
    assert!(model.share_excluded().is_empty());

    // Space excludes the selected entry; moving and toggling excludes a folder.
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.share_excluded().contains(&PathBuf::from("a.txt")));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.share_excluded().contains(&PathBuf::from("sub")));
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(!model.share_excluded().contains(&PathBuf::from("sub")));
    model.handle_key(key(KeyCode::Char(' ')));
    assert!(model.share_excluded().contains(&PathBuf::from("sub")));

    let cmd = model.handle_key(key(KeyCode::Enter));
    let Some(Command::Share(req)) = cmd else {
        panic!("expected a Share command");
    };
    assert_eq!(
        req,
        ShareRequest {
            folder: "/tmp/pack".into(),
            excluded: [PathBuf::from("a.txt"), PathBuf::from("sub")]
                .into_iter()
                .collect(),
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
    assert_eq!(model.screen(), Screen::ShareStatus);
    assert!(model.share_info().is_none());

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
    model.apply_share_ready(info.clone());
    assert_eq!(model.share_info().unwrap().code, info.code);
    model.apply_share_status(ShareStatus {
        peers: 1,
        uploaded: 42,
        state: "3".into(),
    });
    assert_eq!(model.share_status().unwrap().peers, 1);

    assert_eq!(
        model.handle_key(key(KeyCode::Char('c'))),
        Some(Command::CopyShareCode(info.code.clone()))
    );
    assert_eq!(
        model.handle_key(key(KeyCode::Esc)),
        Some(Command::StopShare)
    );
    assert_eq!(model.screen(), Screen::Main);

    // Folder scan errors go to the error screen.
    let mut failing = Model::new();
    failing.handle_key(key(KeyCode::Down));
    failing.handle_key(key(KeyCode::Down));
    failing.handle_key(key(KeyCode::Down));
    failing.handle_key(key(KeyCode::Down));
    failing.handle_key(key(KeyCode::Enter));
    type_text(&mut failing, "/missing");
    failing.handle_key(key(KeyCode::Enter));
    failing.apply_share_entries(Err("I/O error: missing".into()));
    assert_eq!(failing.screen(), Screen::Error);
    assert!(failing.error_text().unwrap().contains("missing"));
    // Empty folders are rejected explicitly.
    let mut empty = Model::new();
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Enter));
    type_text(&mut empty, "/empty");
    empty.handle_key(key(KeyCode::Enter));
    empty.apply_share_entries(Ok(vec![]));
    assert_eq!(empty.screen(), Screen::Error);
}

#[test]
fn tui_share_code_receiver_exposes_dht_lsd_and_peers() {
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // Update -> Source
    model.handle_key(key(KeyCode::Tab)); // Torrent
    model.handle_key(key(KeyCode::Tab)); // Share code
    assert_eq!(model.source_mode(), SourceMode::ShareCode);
    type_text(&mut model, "gameup://share/1/abc");
    model.handle_key(key(KeyCode::Enter)); // Target
    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // Prefix
    model.handle_key(key(KeyCode::Enter)); // Options
    assert_eq!(model.screen(), Screen::Options);
    let rows = model.option_rows();
    assert!(rows.contains(&gameup::tui::model::OptionRow::Dht));
    assert!(rows.contains(&gameup::tui::model::OptionRow::Lsd));
    assert!(rows.contains(&gameup::tui::model::OptionRow::Peers));

    // History, DeleteOrphans, LowSpace, Dht, Lsd, Peers.
    for _ in 0..4 {
        model.handle_key(key(KeyCode::Down));
    }
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Char(' ')));
    model.handle_key(key(KeyCode::Down));
    type_text(&mut model, "10.0.0.2:6881");
    let Some(Command::Plan(req)) = model.handle_key(key(KeyCode::Enter)) else {
        panic!("expected a Plan command");
    };
    assert!(req.dht);
    assert!(req.lsd);
    assert_eq!(req.peers, vec!["10.0.0.2:6881".to_string()]);
}

#[test]
fn tui_share_tree_scrolls_and_mouse_clicks_visible_entries() {
    use gameup::share::ShareEntry;

    let mut model = Model::new();
    model.set_size(80, 10); // 4 visible share-tree rows (height - 6).
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // Share (item 4)
    model.handle_key(key(KeyCode::Enter));
    type_text(&mut model, "/tmp/pack");
    model.handle_key(key(KeyCode::Enter));
    let entries = (0..8)
        .map(|i| ShareEntry {
            path: format!("f{i}.txt"),
            is_dir: false,
            size: 1,
        })
        .collect();
    model.apply_share_entries(Ok(entries));
    assert_eq!(model.screen(), Screen::ShareTree);

    // Scroll down twice; clicking the first visible row toggles entry 2.
    model.handle_mouse(&mouse(MouseEventKind::ScrollDown));
    model.handle_mouse(&mouse(MouseEventKind::ScrollDown));
    assert_eq!(model.share_scroll(), 2);
    let regions = model.regions();
    assert_eq!(regions.share_rows.len(), 4);
    let ev = click(regions.share_rows[0]);
    model.handle_mouse(&ev);
    assert!(model.share_excluded().contains(&PathBuf::from("f2.txt")));
    assert!(!model.share_excluded().contains(&PathBuf::from("f0.txt")));

    // Keyboard selection scrolls the view to keep the cursor visible.
    model.handle_key(key(KeyCode::Char(' '))); // keep selection on entry 2
    for _ in 0..3 {
        model.handle_key(key(KeyCode::Down));
    }
    assert_eq!(model.share_selection(), 5);
    assert!(model.share_scroll() >= 2);
    for _ in 0..7 {
        model.handle_key(key(KeyCode::Up));
    }
    assert_eq!(model.share_selection(), 0);
    assert_eq!(model.share_scroll(), 0);
}

#[test]
fn verify_flow_checks_reports_and_repairs_through_keyboard_and_mouse() {
    use gameup::verify::{VerificationReport, VerifyProblem};

    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Down)); // Install
    model.handle_key(key(KeyCode::Down)); // Verify (item 2)
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::Source);
    assert_eq!(model.action(), Some(Action::Verify));
    type_text(&mut model, "/tmp/game.zip");
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
    let cmd = model.handle_key(key(KeyCode::Enter)); // -> Verify worker
    let req = match cmd {
        Some(Command::Verify(req)) => req,
        other => panic!("expected a Verify command, got {other:?}"),
    };
    assert_eq!(req.action, Action::Verify);
    assert_eq!(req.target, PathBuf::from("/tmp/target"));
    assert_eq!(model.screen(), Screen::Working);
    assert_eq!(model.working().phase, WorkPhase::Planning);

    let report = VerificationReport {
        checked_files: 3,
        problems: vec![VerifyProblem::Missing {
            path: PathBuf::from("b.txt"),
        }],
    };
    model.apply_verify_result(Ok(report));
    assert_eq!(model.screen(), Screen::VerifyResult);
    assert!(model.verify_can_repair());

    // Enter starts repair; the post-repair report is clean and dismisses with
    // Enter back to the main menu.
    let cmd = model.handle_key(key(KeyCode::Enter));
    assert!(matches!(cmd, Some(Command::RepairVerify(_))));
    assert_eq!(model.screen(), Screen::Working);
    assert_eq!(model.working().phase, WorkPhase::Running);
    model.apply_verify_repair_result(Ok(VerificationReport {
        checked_files: 3,
        problems: vec![],
    }));
    assert_eq!(model.screen(), Screen::VerifyResult);
    assert!(model.verify_repaired());
    assert!(!model.verify_can_repair());
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::Main);

    // Mouse: primary repairs, secondary backs out without repairing.
    let mut mouse_model = Model::new();
    mouse_model.set_size(80, 24);
    mouse_model.apply_verify_result(Ok(VerificationReport {
        checked_files: 1,
        problems: vec![VerifyProblem::CrcMismatch {
            path: PathBuf::from("c.txt"),
            expected_crc32: 1,
            local_crc32: 2,
        }],
    }));
    let r = mouse_model.regions();
    let cmd = mouse_model.handle_mouse(&click(r.primary));
    assert!(matches!(cmd, Some(Command::RepairVerify(_))));
    assert_eq!(mouse_model.screen(), Screen::Working);

    let mut back_model = Model::new();
    back_model.set_size(80, 24);
    back_model.apply_verify_result(Ok(VerificationReport {
        checked_files: 1,
        problems: vec![VerifyProblem::Missing {
            path: PathBuf::from("b.txt"),
        }],
    }));
    let r = back_model.regions();
    assert_eq!(back_model.handle_mouse(&click(r.secondary)), None);
    assert_eq!(back_model.screen(), Screen::Main);
}

#[test]
fn torrent_options_expose_network_settings_and_validate_them() {
    let mut model = Model::new();
    model.set_network_options(64, 32, 40, 6_899);
    to_torrent_options(&mut model, "game.torrent", "/tmp/target", "");
    assert_eq!(model.option_text(OptionRow::DownloadLimit), "64");
    assert_eq!(model.option_text(OptionRow::UploadLimit), "32");
    assert_eq!(model.option_text(OptionRow::MaxConnections), "40");
    assert_eq!(model.option_text(OptionRow::ListenPort), "6899");

    let cmd = model.handle_key(key(KeyCode::Enter));
    let req = match cmd {
        Some(Command::Plan(req)) => req,
        other => panic!("expected a Plan command, got {other:?}"),
    };
    assert_eq!(req.download_limit_kib, 64);
    assert_eq!(req.upload_limit_kib, 32);
    assert_eq!(req.max_connections, 40);
    assert_eq!(req.listen_port, 6_899);

    // An out-of-range port is rejected on the options screen.
    let mut model = Model::new();
    to_torrent_options(&mut model, "game.torrent", "/tmp/target", "");
    for _ in 0..13 {
        model.handle_key(key(KeyCode::Down));
    }
    assert_eq!(model.options_selection(), 13);
    model.handle_key(key(KeyCode::Backspace));
    type_text(&mut model, "70000");
    assert_eq!(model.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(model.screen(), Screen::Options);
    assert!(
        model
            .status()
            .unwrap_or_default()
            .contains("listen port must be an integer from 0 to 65535")
    );
}

#[test]
fn tui_profiles_select_a_saved_profile_and_reach_update_and_verify_flows() {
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

    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Down)); // Install
    model.handle_key(key(KeyCode::Down)); // Verify
    model.handle_key(key(KeyCode::Down)); // Profiles (item 3)
    assert_eq!(
        model.handle_key(key(KeyCode::Enter)),
        Some(Command::LoadProfiles)
    );
    assert_eq!(model.screen(), Screen::Profiles);

    model.apply_profiles(Ok(vec![profile.clone()]));
    assert_eq!(model.screen(), Screen::Profiles);
    assert_eq!(model.profiles().len(), 1);
    assert_eq!(model.profiles()[0].name, "demo");

    let cmd = model.handle_key(key(KeyCode::Enter));
    match cmd {
        Some(Command::ActivateProfile {
            profile: selected,
            action,
        }) => {
            assert_eq!(selected.as_ref(), &profile);
            assert_eq!(action, Action::Update);
        }
        other => panic!("expected an ActivateProfile command, got {other:?}"),
    }
    model.apply_profile_loaded(&profile, Action::Update);
    assert_eq!(model.screen(), Screen::Options);
    assert_eq!(model.action(), Some(Action::Update));
    assert_eq!(model.source_mode(), SourceMode::Torrent);
    assert_eq!(model.source_text(), "game.torrent");
    assert_eq!(model.target_text(), "/tmp/target");
    assert_eq!(model.prefix_text(), "Game/");
    let Some(Command::Plan(req)) = model.handle_key(key(KeyCode::Enter)) else {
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

    // 'v' opens the same profile for verification.
    model.apply_profiles(Ok(vec![profile.clone()]));
    let cmd = model.handle_key(key(KeyCode::Char('v')));
    assert!(matches!(
        cmd,
        Some(Command::ActivateProfile {
            action: Action::Verify,
            ..
        })
    ));
    model.apply_profile_loaded(&profile, Action::Verify);
    assert_eq!(model.screen(), Screen::Options);
    assert_eq!(model.action(), Some(Action::Verify));
    let Some(Command::Verify(req)) = model.handle_key(key(KeyCode::Enter)) else {
        panic!("expected a Verify command from the loaded profile");
    };
    assert_eq!(req.action, Action::Verify);
    assert_eq!(req.source, "game.torrent");
    assert_eq!(req.prefix.as_deref(), Some("Game/"));
    assert!(req.manifest);
    assert!(req.dht);
    assert!(req.lsd);
    assert_eq!(req.peers, vec!["127.0.0.1:6881", "10.0.0.2:7000"]);
    assert_eq!(req.download_limit_kib, 64);
    assert_eq!(req.listen_port, 6_899);

    // Missing/corrupt storage is reported through the error screen.
    let mut broken = Model::new();
    broken.apply_profiles(Err("cannot load profiles: JSON error".into()));
    assert_eq!(broken.screen(), Screen::Error);
    assert!(
        broken
            .error_text()
            .unwrap_or_default()
            .contains("cannot load profiles")
    );
}

#[test]
fn tui_browse_button_filters_and_selects_an_archive() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gameup-tui-picker-{nonce}"));
    std::fs::create_dir_all(root.join("patches")).unwrap();
    std::fs::write(root.join("update.zip"), b"zip").unwrap();
    std::fs::write(root.join("notes.txt"), b"ignore").unwrap();

    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Enter));
    type_text(&mut model, &root.to_string_lossy());

    let browse = model.regions().browse;
    model.handle_mouse(&click(browse));
    assert!(model.picker().is_some());
    assert_eq!(model.picker().unwrap().dir(), root);

    type_text(&mut model, "upd");
    assert_eq!(model.picker().unwrap().entries().len(), 2);
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Enter));
    assert!(model.picker().is_none());
    assert_eq!(
        model.source_text(),
        root.join("update.zip").to_string_lossy().into_owned()
    );

    let _ = std::fs::remove_dir_all(&root);
}
