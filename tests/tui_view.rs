//! Headless render tests for the TUI view (SPEC C6 / T5 slice 7).
//!
//! The view is drawn into a ratatui `TestBackend` (no real terminal) and the
//! resulting character grid is asserted: every screen the model can reach must
//! render its content, and the interactive rows/buttons must land on the very
//! regions the model hit-tests (`Model::regions`).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use gameup::diff::ChangeReason;
use gameup::disk::DiskAccounting;
use gameup::filter::FilterOptions;
use gameup::tui::model::{Confirm, Model, PlanOutcome, RunOutcome, Screen};
use gameup::tui::view;
use gameup::updater::{PlanSummary, PlannedChange, UpdateEvent, UpdateReport};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Position;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn type_text(model: &mut Model, text: &str) {
    for ch in text.chars() {
        model.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
}

/// Draw `model` into an off-screen terminal and return the character grid
/// plus the cursor position the view requested.
fn render(model: &Model, w: u16, h: u16) -> (Vec<String>, Position) {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("test backend");
    terminal
        .draw(|frame| view::draw(model, frame))
        .expect("draw succeeds");
    let backend = terminal.backend();
    let buf = backend.buffer();
    let area = buf.area();
    let lines = (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| {
                    buf.cell((area.x + x, area.y + y))
                        .expect("cell inside the buffer area")
                        .symbol()
                        .to_string()
                })
                .collect()
        })
        .collect();
    (lines, backend.cursor_position())
}

/// Walk the Update form up to the Options screen.
fn to_options(model: &mut Model, source: &str, target: &str) {
    model.handle_key(key(KeyCode::Enter)); // Main -> Source
    type_text(model, source);
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(model, target);
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
}

/// Walk the form up to the Options screen in torrent mode.
fn to_torrent_options(model: &mut Model, source: &str, target: &str) {
    model.handle_key(key(KeyCode::Enter)); // Main -> Source
    model.handle_key(key(KeyCode::Tab)); // Torrent mode
    type_text(model, source);
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(model, target);
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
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
fn main_screen_shows_menu_selection_and_hints() {
    let mut model = Model::new();
    model.set_size(80, 24);
    let (lines, _) = render(&model, 80, 24);
    assert!(lines[0].contains("GameUP"), "title row: {}", lines[0]);
    for (i, item) in [
        "Update", "Install", "Verify", "Profiles", "Share", "Cleanup", "Help", "Quit",
    ]
    .iter()
    .enumerate()
    {
        assert!(
            lines[3 + i].contains(item),
            "menu row {}: {}",
            3 + i,
            lines[3 + i]
        );
    }
    assert!(lines[3].contains('>'), "selected menu row is marked");
    let selected_at = lines[3].find("> Update").expect("selected row label");
    assert_eq!(selected_at + 4, 40, "main menu selection is centered");
    assert_eq!(
        model.regions().menu[0].x,
        2,
        "hit-test region stays unchanged"
    );
    assert!(
        lines[23].to_lowercase().contains("quit"),
        "bottom hint mentions quit: {}",
        lines[23]
    );
}

#[test]
fn source_form_shows_tabs_label_input_and_cursor() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Enter)); // -> Source
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[1].contains("Archive") && lines[1].contains("Torrent"),
        "tab row: {}",
        lines[1]
    );
    assert!(
        lines[2].to_lowercase().contains("source"),
        "form label: {}",
        lines[2]
    );

    // The typed text shows in the input region and the caret follows it.
    type_text(&mut model, "game.zip");
    let (lines, cursor) = render(&model, 80, 24);
    assert!(lines[3].contains("game.zip"), "input row: {}", lines[3]);
    let regions = model.regions();
    assert_eq!(
        (cursor.x, cursor.y),
        (regions.input.x + 8, regions.input.y),
        "caret sits after the typed text"
    );
}

#[test]
fn target_and_prefix_forms_show_their_labels() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Enter)); // -> Source
    type_text(&mut model, "game.zip");
    model.handle_key(key(KeyCode::Enter)); // -> Target
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[2].to_lowercase().contains("target"),
        "target label: {}",
        lines[2]
    );
    model.handle_key(key(KeyCode::Enter)); // empty target: rejected with a hint
    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[2].to_lowercase().contains("prefix"),
        "prefix label: {}",
        lines[2]
    );
}

#[test]
fn status_hints_render_on_the_bottom_line() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Enter)); // -> Source
    model.handle_key(key(KeyCode::Enter)); // empty -> status hint
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[23].contains("Source path is required"),
        "bottom line: {}",
        lines[23]
    );
}

#[test]
fn options_screen_shows_rows_selection_and_buttons() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    let (lines, _) = render(&model, 80, 24);
    assert!(lines[3].contains("Force full reinstall"), "{}", lines[3]);
    assert!(lines[4].contains("Record manifest"), "{}", lines[4]);
    assert!(lines[5].contains("Keep rollback history"), "{}", lines[5]);
    assert!(
        lines[6].contains("[x] Delete files missing from the archive"),
        "default-on row is checked: {}",
        lines[6]
    );
    assert!(lines[3].contains("[ ]"), "unchecked row shows [ ]");
    assert!(lines[3].contains('>'), "selected row is marked");
    // Buttons sit on the row above the status line.
    assert!(lines[22].contains("Start"), "{}", lines[22]);
    assert!(lines[22].contains("Back"), "{}", lines[22]);
}

#[test]
fn torrent_options_show_dht_lsd_and_peers_rows() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_torrent_options(&mut model, "game.torrent", "/tmp/target");
    let (lines, _) = render(&model, 80, 24);
    assert!(lines[8].contains("Include filters"), "{}", lines[8]);
    assert!(lines[9].contains("Exclude filters"), "{}", lines[9]);
    assert!(lines[10].contains("Enable DHT"), "{}", lines[10]);
    assert!(
        lines[11].contains("Enable local peer discovery"),
        "{}",
        lines[11]
    );
    assert!(lines[12].contains("Peers"), "{}", lines[12]);
    assert!(lines[13].contains("Download limit"), "{}", lines[13]);
    assert!(lines[14].contains("Upload limit"), "{}", lines[14]);
    assert!(lines[15].contains("Max connections"), "{}", lines[15]);
    assert!(lines[16].contains("Listen port"), "{}", lines[16]);
}

#[test]
fn working_screen_shows_progress_and_log() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Plan command, Working screen
    model.apply_event(&UpdateEvent::TorrentMetadata {
        archive_size: 1000,
        piece_length: 256,
        pieces_total: 4,
    });
    model.apply_event(&UpdateEvent::FileStarted {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        compressed_size: 100,
        uncompressed_size: 200,
    });
    model.apply_event(&UpdateEvent::FileFinished {
        index: 0,
        total: 2,
        path: "file0.txt".into(),
        uncompressed_size: 200,
    });
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("file0.txt"), "file name shown: {joined}");
    assert!(joined.contains("ok"), "finished log line: {joined}");
    assert!(joined.contains("Torrent:"), "status line: {joined}");
}

#[test]
fn plan_screen_shows_summary_lists_marks_and_disk_impact() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    let mut plan = plan_summary(2, 2);
    let sha = "a".repeat(64);
    plan.archive_sha256 = Some(sha.clone());
    model.apply_plan_result(Ok(PlanOutcome::Selective { plan }));
    let (lines, _) = render(&model, 80, 24);
    assert!(lines[1].contains("2 new"), "summary counts: {}", lines[1]);
    assert!(lines[1].contains("2 deleted"), "{}", lines[1]);
    assert!(lines[2].contains("Disk impact"), "disk row: {}", lines[2]);
    assert!(
        lines[3].contains("SHA-256 fingerprint:") && lines[3].contains(&sha[..16]),
        "sha row: {}",
        lines[3]
    );
    let joined = lines.join("\n");
    assert!(joined.contains("file0.txt") && joined.contains("file1.txt"));
    assert!(joined.contains("old0.bin") && joined.contains("old1.bin"));
    assert!(
        joined.contains("[ ] old0.bin"),
        "unkept deletion row shows its mark: {joined}"
    );

    // Keeping a deletion row flips its mark.
    model.handle_key(key(KeyCode::Tab)); // -> Deletions section
    model.handle_key(key(KeyCode::Char(' '))); // keep old0.bin
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(
        joined.contains("[x] old0.bin"),
        "kept deletion row shows its mark: {joined}"
    );
    assert!(lines[22].contains("Start") && lines[22].contains("Back"));
}

#[test]
fn filtered_plan_screen_shows_effective_filter_warning_and_lists() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    let mut plan = plan_summary(2, 1);
    plan.filters = FilterOptions {
        include: vec!["**/*.txt".into()],
        exclude: vec!["*.bin".into()],
    };
    model.apply_plan_result(Ok(PlanOutcome::Selective { plan }));
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[2].contains("Filters: include: **/*.txt; exclude: *.bin"),
        "effective filter row: {}",
        lines[2]
    );
    assert!(
        lines[3].contains("partial install can break the program"),
        "partial-install warning row: {}",
        lines[3]
    );
    assert!(
        lines[4].contains("Disk impact"),
        "disk row below filter rows: {}",
        lines[4]
    );
    let joined = lines.join("\n");
    assert!(joined.contains("file0.txt") && joined.contains("file1.txt"));
    assert!(joined.contains("old0.bin"));
    let regions = model.regions();
    assert!(
        lines[regions.plan_changes.y as usize].contains("Changes"),
        "changes header stays on its hit region: {}",
        lines[regions.plan_changes.y as usize]
    );
    assert!(
        lines[regions.plan_deletes.y as usize].contains("Deletions"),
        "deletions header stays on its hit region: {}",
        lines[regions.plan_deletes.y as usize]
    );
    assert!(lines[22].contains("Start") && lines[22].contains("Back"));
}

#[test]
fn options_screen_warns_when_filter_inputs_are_active() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    for _ in 0..5 {
        model.handle_key(key(KeyCode::Down));
    }
    for ch in "**/*.txt".chars() {
        model.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    for ch in "*.bin".chars() {
        model.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines[2].contains("partial install can break the program"),
        "options warning row: {}",
        lines[2]
    );
}

#[test]
fn plan_screen_shows_reinstall_reason_and_nonzip_notice() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.7z", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Reinstall {
        plan: plan_summary(1, 0),
        format: "7z".into(),
        reason: "selective extraction is not possible".into(),
    }));
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(
        joined.contains("7z") && joined.contains("selective extraction is not possible"),
        "reinstall banner: {joined}"
    );

    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.7z", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::TorrentNonZip {
        message: "non-ZIP torrent: full reinstall".into(),
    }));
    let (lines, _) = render(&model, 80, 24);
    assert!(lines.join("\n").contains("non-ZIP torrent: full reinstall"));
}

#[test]
fn confirm_modal_shows_warning_and_clickable_buttons() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // low-space row
    model.handle_key(key(KeyCode::Char(' ')));
    assert_eq!(model.confirm(), Some(&Confirm::LowSpaceRisk));
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("non-atomic"), "risk warning: {joined}");
    assert!(
        joined.contains("Yes") && joined.contains("No"),
        "modal buttons"
    );
    // The buttons sit exactly on the confirm regions the model hit-tests.
    let regions = model.regions();
    assert!(
        lines[regions.confirm_yes.y as usize].contains("Yes"),
        "yes button row: {}",
        lines[regions.confirm_yes.y as usize]
    );
    assert!(
        lines[regions.confirm_no.y as usize].contains("No"),
        "no button row: {}",
        lines[regions.confirm_no.y as usize]
    );

    // A deletion confirmation states the file count.
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 2),
    }));
    model.handle_key(key(KeyCode::Enter)); // -> Deletion confirm
    assert_eq!(model.confirm(), Some(&Confirm::Deletion { count: 2 }));
    let (lines, _) = render(&model, 80, 24);
    assert!(
        lines.join("\n").contains("2 local file(s)"),
        "deletion count: {}",
        lines.join("\n")
    );
}

#[test]
fn result_screen_shows_title_lines_and_ok_button() {
    let mut model = Model::new();
    model.set_size(80, 24);
    to_options(&mut model, "game.zip", "/tmp/target");
    model.handle_key(key(KeyCode::Enter));
    model.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(2, 0),
    }));
    model.handle_key(key(KeyCode::Enter)); // -> Run
    model.apply_run_result(Ok(RunOutcome::Selective(UpdateReport {
        plan: plan_summary(2, 0),
        files_written: 2,
        files_deleted: 0,
        files_kept: vec![],
        bytes_written: 400,
        torrent: None,
    })));
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Update complete"), "result title: {joined}");
    assert!(joined.contains("2 file(s) written"), "{joined}");
    assert!(lines[22].contains("OK"), "ok button: {}", lines[22]);
}

#[test]
fn completion_prompt_shows_clean_and_keep_choices() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.set_completion_prompt(true);
    to_torrent_options(&mut model, "game.torrent", "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Plan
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
    model.handle_key(key(KeyCode::Enter)); // result -> CompletionPrompt
    assert_eq!(model.screen(), Screen::CompletionPrompt);
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n").to_lowercase();
    assert!(joined.contains("clean"), "clean-now choice: {joined}");
    assert!(
        joined.contains("keep") || joined.contains("later"),
        "defer choice"
    );
    assert!(lines[22].contains("Clean now"), "{}", lines[22]);
    assert!(lines[22].contains("Keep"), "{}", lines[22]);
}

#[test]
fn cleanup_screen_lists_deferred_items() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // Cleanup (item 5)
    model.handle_key(key(KeyCode::Enter));
    model.apply_cleanup_list(vec![
        "/tmp/gameup/work-1".into(),
        "/tmp/gameup/work-2".into(),
    ]);
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("/tmp/gameup/work-1"), "{joined}");
    assert!(joined.contains("/tmp/gameup/work-2"), "{joined}");
    assert!(lines[22].contains("Clean") && lines[22].contains("Back"));

    // An empty registry says so instead of listing items.
    let mut empty = Model::new();
    empty.set_size(80, 24);
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Down));
    empty.handle_key(key(KeyCode::Enter));
    let (lines, _) = render(&empty, 80, 24);
    assert!(
        lines.join("\n").contains("No deferred cleanup data"),
        "{}",
        lines.join("\n")
    );
}

#[test]
fn help_screen_documents_keys_mouse_and_confirmations() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down)); // Help (item 6)
    model.handle_key(key(KeyCode::Enter));
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    for needle in [
        "Enter",
        "Esc",
        "Tab",
        "Space",
        "PageUp",
        "Mouse",
        "click",
        "wheel",
        "non-atomic",
        "y / Y",
        "Esc goes back",
    ] {
        assert!(joined.contains(needle), "help documents {needle:?}");
    }
    assert!(lines[22].contains("Back"), "help back button");

    // Scrolling shifts the visible window.
    model.handle_key(key(KeyCode::PageDown));
    let (lines2, _) = render(&model, 80, 24);
    assert_ne!(lines2[1], lines[1], "PageDown scrolls the help window");
}

#[test]
fn error_screen_shows_the_message_and_ok() {
    let mut model = Model::new();
    model.set_size(80, 24);
    model.apply_plan_result(Err("archive not found".into()));
    assert_eq!(model.screen(), Screen::Error);
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Error"), "{joined}");
    assert!(joined.contains("archive not found"), "{joined}");
    assert!(lines[22].contains("OK"), "ok button: {}", lines[22]);
}

#[test]
fn share_screens_render_folder_tree_code_and_fingerprint() {
    use gameup::flow::ShareStatus;
    use gameup::share::{ShareEntry, ShareInfo};

    let mut model = Model::new();
    model.set_size(90, 24);
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Down));
    model.handle_key(key(KeyCode::Enter));
    assert_eq!(model.screen(), Screen::ShareFolder);
    type_text(&mut model, "/tmp/pack");
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Folder to share"), "{joined}");
    assert!(joined.contains("/tmp/pack"), "{joined}");
    assert!(joined.contains("List files"), "{joined}");

    model.handle_key(key(KeyCode::Enter)); // ListShare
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
    ]));
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Everything is selected"), "{joined}");
    assert!(joined.contains("[x] file a.txt"), "{joined}");
    assert!(joined.contains("[x] dir sub"), "{joined}");
    model.handle_key(key(KeyCode::Char(' ')));
    let (lines, _) = render(&model, 90, 24);
    assert!(lines.join("\n").contains("[ ] file a.txt"));

    model.handle_key(key(KeyCode::Enter)); // Start sharing
    assert_eq!(model.screen(), Screen::ShareStatus);
    let (lines, _) = render(&model, 90, 24);
    assert!(lines.join("\n").contains("Preparing share"));

    let info = ShareInfo {
        name: "pack".into(),
        code: "gameup://share/1/one-line-code".into(),
        info_hash: "0123456789abcdef0123456789abcdef01234567".into(),
        sha256: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into(),
        peer: "127.0.0.1:6881".into(),
        files: 1,
        total_size: 5,
        piece_length: 16384,
        num_pieces: 1,
    };
    model.apply_share_ready(info);
    model.apply_share_status(ShareStatus {
        peers: 2,
        uploaded: 1234,
        state: "3".into(),
    });
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(
        joined.contains("gameup://share/1/one-line-code"),
        "{joined}"
    );
    assert!(
        joined.contains("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
        "{joined}"
    );
    assert!(joined.contains("2 peer(s) connected"), "{joined}");
    assert!(joined.contains("Stop"), "{joined}");

    // Long codes wrap instead of being clipped at the terminal width.
    let long_code = format!("gameup://share/1/{}", "A".repeat(200));
    let mut long = Model::new();
    long.set_size(80, 24);
    long.handle_key(key(KeyCode::Down));
    long.handle_key(key(KeyCode::Down));
    long.handle_key(key(KeyCode::Down));
    long.handle_key(key(KeyCode::Down));
    long.handle_key(key(KeyCode::Enter));
    type_text(&mut long, "/tmp/pack");
    long.handle_key(key(KeyCode::Enter));
    long.apply_share_entries(Ok(vec![gameup::share::ShareEntry {
        path: "a.txt".into(),
        is_dir: false,
        size: 5,
    }]));
    long.handle_key(key(KeyCode::Enter));
    long.apply_share_ready(gameup::share::ShareInfo {
        name: "pack".into(),
        code: long_code.clone(),
        info_hash: "0123456789abcdef0123456789abcdef01234567".into(),
        sha256: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into(),
        peer: "127.0.0.1:6881".into(),
        files: 1,
        total_size: 5,
        piece_length: 16384,
        num_pieces: 1,
    });
    let (lines, _) = render(&long, 80, 24);
    let compact: String = lines
        .join("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert!(compact.contains(&long_code), "long code was clipped");
    assert!(compact.contains("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"));

    // The source form exposes the third share-code tab.
    let mut source = Model::new();
    source.set_size(90, 24);
    source.handle_key(key(KeyCode::Enter));
    source.handle_key(key(KeyCode::Tab));
    source.handle_key(key(KeyCode::Tab));
    assert_eq!(source.source_mode(), gameup::flow::SourceMode::ShareCode);
    let (lines, _) = render(&source, 90, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("[Share code]"), "{joined}");
    assert!(joined.contains("share code"), "{joined}");
}

#[test]
fn verify_result_screen_renders_problems_repair_and_clean_summary() {
    use gameup::verify::{VerificationReport, VerifyProblem};

    let mut model = Model::new();
    model.set_size(90, 24);
    model.apply_verify_result(Ok(VerificationReport {
        checked_files: 4,
        problems: vec![
            VerifyProblem::Missing {
                path: "missing.txt".into(),
            },
            VerifyProblem::SizeMismatch {
                path: "size.txt".into(),
                expected_size: 5,
                local_size: 9,
            },
        ],
    }));
    assert_eq!(model.screen(), Screen::VerifyResult);
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Verify result"), "{joined}");
    assert!(joined.contains("2 problem(s)"), "{joined}");
    assert!(
        joined.contains("MISSING") && joined.contains("missing.txt"),
        "{joined}"
    );
    assert!(
        joined.contains("SIZE") && joined.contains("size.txt"),
        "{joined}"
    );
    assert!(lines[22].contains("Repair") && lines[22].contains("Back"));

    model.apply_verify_repair_result(Ok(VerificationReport {
        checked_files: 4,
        problems: vec![],
    }));
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(
        joined.contains("Repaired: 4 file(s) verified, target is clean."),
        "{joined}"
    );
    assert!(lines[22].contains("OK"));
}

#[test]
fn profiles_screen_lists_saved_profiles_and_navigation_hint() {
    use gameup::profile::{Profile, ProfileOptions, SourceDescriptor};

    let mut model = Model::new();
    model.set_size(90, 24);
    model.apply_profiles(Ok(vec![Profile {
        name: "demo".into(),
        target_dir: "/tmp/target".into(),
        source: SourceDescriptor::Archive("/tmp/app.zip".into()),
        prefix: Some("App/".into()),
        options: ProfileOptions::default(),
    }]));
    assert_eq!(model.screen(), Screen::Profiles);
    let (lines, _) = render(&model, 90, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Profiles"), "{joined}");
    assert!(joined.contains("demo"), "{joined}");
    assert!(joined.contains("/tmp/app.zip"), "{joined}");
    assert!(joined.contains("/tmp/target"), "{joined}");
    assert!(lines[1].contains("Enter"), "profiles hint: {}", lines[1]);
    assert!(lines[1].contains('v'), "verify shortcut: {}", lines[1]);

    let mut empty = Model::new();
    empty.set_size(90, 24);
    empty.apply_profiles(Ok(vec![]));
    let (lines, _) = render(&empty, 90, 24);
    assert!(
        lines.join("\n").contains("No saved profiles"),
        "{}",
        lines.join("\n")
    );
}

#[test]
fn picker_overlay_and_browse_button_render_from_model_state() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gameup-tui-view-picker-{nonce}"));
    std::fs::create_dir_all(root.join("mods")).unwrap();
    std::fs::write(root.join("update.zip"), b"zip").unwrap();

    let mut model = Model::new();
    model.set_size(80, 24);
    model.handle_key(key(KeyCode::Enter));
    type_text(&mut model, &root.to_string_lossy());
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Browse"), "{joined}");

    let browse = model.regions().browse;
    model.handle_mouse(&crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: browse.x + 1,
        row: browse.y,
        modifiers: KeyModifiers::NONE,
    });
    let (lines, _) = render(&model, 80, 24);
    let joined = lines.join("\n");
    assert!(joined.contains("Select archive"), "{joined}");
    assert!(joined.contains("update.zip"), "{joined}");
    assert!(joined.contains("mods/"), "{joined}");
    assert!(joined.contains("Filter:"), "{joined}");

    let _ = std::fs::remove_dir_all(&root);
}
