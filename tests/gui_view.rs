//! Headless egui tests for the GUI rendering layer (T6 slice 4): the real
//! `GuiWindow::ui` runs inside an `egui::Context` with no display, driven by
//! synthetic keyboard and mouse events. Covers keyboard and mouse
//! reachability of every screen and confirmation modal.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use gameup::diff::ChangeReason;
use gameup::disk::DiskAccounting;
use gameup::filter::FilterOptions;
use gameup::flow::{PlanOutcome, RunOutcome, SourceMode};
use gameup::gui::state::{GuiAction, GuiConfirm, GuiScreen, GuiState, MenuItem};
use gameup::gui::view::GuiWindow;
use gameup::updater::{PlanSummary, PlannedChange, UpdateEvent, UpdateReport};
use std::path::PathBuf;

const SCREEN: Vec2 = Vec2::new(640.0, 480.0);

struct Harness {
    ctx: egui::Context,
    window: GuiWindow,
    time: f64,
    screen: Vec2,
    texts: Vec<(String, Pos2)>,
}

impl Harness {
    fn new(state: GuiState) -> Self {
        Self::new_at(state, SCREEN)
    }

    fn new_at(state: GuiState, screen: Vec2) -> Self {
        let mut harness = Self {
            ctx: egui::Context::default(),
            window: GuiWindow::with_state(state),
            time: 0.0,
            screen,
            texts: Vec::new(),
        };
        harness.frame(vec![]);
        harness
    }

    fn state(&self) -> &GuiState {
        self.window.app().state()
    }

    fn state_mut(&mut self) -> &mut GuiState {
        self.window.app_mut().state_mut()
    }

    /// Run one frame, remember where every text label was drawn, and return
    /// the raw input events that were delivered.
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let window = &mut self.window;
        let mut output = self.ctx.run_ui(input, |ui| {
            window.ui(ui);
        });
        // Headless tests do not own a renderer; acknowledge the font texture
        // delta so epaint does not complain when the output is dropped.
        output.textures_delta.clear();
        self.texts.clear();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut self.texts);
        }
    }

    fn find_text(&self, text: &str) -> Pos2 {
        if let Some((_, pos)) = self.texts.iter().find(|(label, _)| label == text) {
            return *pos;
        }
        if let Some((_, pos)) = self.texts.iter().find(|(label, _)| label.contains(text)) {
            return *pos;
        }
        panic!(
            "no rendered text matching {text:?}; rendered texts: {:?}",
            self.texts
                .iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        );
    }

    fn click_label(&mut self, text: &str) {
        let pos = self.find_text(text);
        self.click_at(pos);
    }

    fn click_at(&mut self, pos: Pos2) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]);
        self.frame(vec![]);
    }

    fn key(&mut self, key: Key) {
        self.key_with_modifiers(key, Modifiers::NONE);
    }

    fn key_with_modifiers(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        }]);
    }

    fn tab(&mut self) {
        self.key(Key::Tab);
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_string())]);
    }
}

fn collect_text(shape: &Shape, out: &mut Vec<(String, Pos2)>) {
    match shape {
        Shape::Text(text) => {
            let center = text.pos + text.galley.rect.center().to_vec2();
            out.push((text.galley.text().to_string(), center));
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, out);
            }
        }
        _ => {}
    }
}

#[test]
fn desktop_main_overview_uses_the_available_vertical_space() {
    let harness = Harness::new_at(GuiState::new(), Vec2::new(960.0, 640.0));
    harness.find_text("Selective ZIP updates");
    harness.find_text("Clean reinstall & direct P2P");
    harness.find_text("Selective ZIP updates");
    harness.find_text("Clean reinstall & direct P2P");
    let top = harness.find_text("Install, update, and share folders").y;
    let bottom = harness.find_text("↑↓ move selection").y;
    let content_center = (top + bottom) / 2.0;
    assert!(
        (content_center - 320.0).abs() < 80.0,
        "main overview center should use the desktop workspace height: {content_center}"
    );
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

fn update_state() -> GuiState {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text("/tmp/target");
    state.open_options();
    state
}

#[test]
fn mouse_reaches_menu_setup_options_and_low_space_confirmation() {
    let mut harness = Harness::new(GuiState::new());
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    harness.click_label("Update");
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    assert_eq!(harness.state().action(), Some(GuiAction::Update));

    // Torrent mode tab.
    harness.click_label("Torrent");
    assert_eq!(harness.state().source_mode(), SourceMode::Torrent);

    // Type into the source and target fields by clicking their boxes.
    let source_label = harness.find_text("Torrent file or magnet URI");
    harness.click_at(source_label + Vec2::new(40.0, 16.0));
    harness.type_text("game.torrent");
    assert_eq!(harness.state().source_text(), "game.torrent");
    let target_label = harness.find_text("Target directory (to install into or update)");
    harness.click_at(target_label + Vec2::new(40.0, 16.0));
    harness.type_text("/tmp/target");
    assert_eq!(harness.state().target_text(), "/tmp/target");

    harness.click_label("Next: Options");
    assert_eq!(harness.state().screen(), GuiScreen::Options);

    harness.click_label("Force full reinstall");
    assert!(harness.state().options().force_reinstall);

    harness.click_label("Low-space mode (non-atomic)");
    assert_eq!(harness.state().confirm(), Some(GuiConfirm::LowSpaceRisk));
    assert!(!harness.state().options().low_space);

    // Cancel by clicking the modal button.
    harness.click_label("Cancel");
    assert_eq!(harness.state().confirm(), None);
    assert!(!harness.state().options().low_space);

    // Enable through the confirmation.
    harness.click_label("Low-space mode (non-atomic)");
    harness.click_label("Enable");
    assert_eq!(harness.state().confirm(), None);
    assert!(harness.state().options().low_space);

    // Back returns to Setup and then Main.
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);
}

#[test]
fn keyboard_arrows_select_menu_items_and_enter_activates() {
    let mut harness = Harness::new(GuiState::new());
    assert_eq!(harness.state().menu_selection(), 0);

    harness.key(Key::ArrowDown);
    assert_eq!(harness.state().menu_selection(), 1);
    harness.key(Key::ArrowDown);
    assert_eq!(harness.state().menu_selection(), 2);
    harness.key(Key::ArrowUp);
    assert_eq!(harness.state().menu_selection(), 1);

    harness.key(Key::Enter);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    assert_eq!(harness.state().action(), Some(GuiAction::Install));

    // Escape returns to the menu, then Enter opens the selected item again.
    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Main);
    harness.key(Key::Enter);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
}

#[test]
fn keyboard_tab_focus_activates_buttons_and_checkboxes() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text("/tmp/target");
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);

    // Tab through the source tabs, edits, Browse buttons, Back, and Next.
    for _ in 0..10 {
        harness.tab();
    }
    harness.key(Key::Space);
    assert_eq!(harness.state().screen(), GuiScreen::Options);

    // Esc goes back to Setup.
    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
}

#[test]
fn modal_escape_cancels_and_enter_confirms() {
    let mut state = update_state();
    state.request_low_space(true);
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().confirm(), Some(GuiConfirm::LowSpaceRisk));

    harness.key(Key::Escape);
    assert_eq!(harness.state().confirm(), None);
    assert!(!harness.state().options().low_space);

    harness.state_mut().request_low_space(true);
    harness.frame(vec![]);
    harness.key(Key::Enter);
    assert_eq!(harness.state().confirm(), None);
    assert!(harness.state().options().low_space);
}

#[test]
fn plan_screen_keep_selection_and_deletion_modal_work_by_mouse() {
    let mut state = update_state();
    state.request_plan();
    let mut plan = plan_summary(1, 2);
    let sha = "b".repeat(64);
    plan.archive_sha256 = Some(sha.clone());
    state.apply_plan_result(Ok(PlanOutcome::Selective { plan }));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Plan);
    harness.find_text("SHA-256 fingerprint");
    harness.find_text(&sha);

    harness.click_label("old0.bin");
    assert!(
        harness
            .state()
            .plan_view()
            .unwrap()
            .keep
            .contains(&PathBuf::from("old0.bin"))
    );

    harness.click_label("Run update");
    assert_eq!(
        harness.state().confirm(),
        Some(GuiConfirm::Deletion { count: 1 })
    );
    harness.click_label("Cancel");
    assert_eq!(harness.state().confirm(), None);
    assert_eq!(harness.state().screen(), GuiScreen::Plan);

    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Options);
}

#[test]
fn plan_screen_shows_effective_filters_and_warning() {
    let mut state = update_state();
    state.request_plan();
    let mut plan = plan_summary(1, 0);
    plan.filters = FilterOptions {
        include: vec!["**/*.txt".into()],
        exclude: vec!["*.bin".into()],
    };
    state.apply_plan_result(Ok(PlanOutcome::Selective { plan }));
    let harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Plan);
    harness.find_text("Effective filter: include: **/*.txt; exclude: *.bin");
    harness.find_text("partial install can break the program");
}

#[test]
fn result_and_error_screens_are_keyboard_reachable() {
    let mut state = update_state();
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    state.request_run();
    state.apply_run_result(Ok(RunOutcome::Selective(UpdateReport {
        plan: plan_summary(1, 0),
        files_written: 1,
        files_deleted: 0,
        files_kept: vec![],
        bytes_written: 200,
        torrent: None,
    })));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Result);
    harness.key(Key::Enter);
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    let mut state = update_state();
    state.request_plan();
    state.apply_plan_result(Err("boom".into()));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Error);
    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    // The Back button works by mouse as well.
    let mut state = update_state();
    state.request_plan();
    state.apply_plan_result(Err("boom".into()));
    let mut harness = Harness::new(state);
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);
}

fn working_state_with_long_log() -> GuiState {
    let mut state = update_state();
    state.request_plan();
    for index in 0..40 {
        state.apply_event(&UpdateEvent::FileFinished {
            index,
            total: 40,
            path: format!("file{index:02}.txt").into(),
            uncompressed_size: 200,
        });
    }
    state
}

fn cleanup_state_with_many_items() -> GuiState {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Cleanup)
            .unwrap(),
    );
    state.activate();
    state.apply_cleanup_list(
        (0..40)
            .map(|i| PathBuf::from(format!("/tmp/gameup/work-{i:02}")))
            .collect(),
    );
    state
}

/// Smallest number following `marker` among the visible rendered labels, so a
/// scroll test can tell that the first visible row moved forward even though
/// egui culls shapes outside the clip rectangle.
fn first_number(harness: &Harness, marker: &str) -> usize {
    harness
        .texts
        .iter()
        .filter_map(|(label, _)| {
            let rest = label.split_once(marker)?.1;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .min()
        .unwrap_or_else(|| {
            panic!(
                "no visible label contains {marker:?}: {:?}",
                harness
                    .texts
                    .iter()
                    .map(|(label, _)| label)
                    .collect::<Vec<_>>()
            )
        })
}

#[test]
fn keyboard_scrolls_working_log_plan_changes_and_cleanup_list() {
    // Working log: PageDown moves the first visible row forward, End jumps
    // to the last rows, Home returns to the top.
    let mut harness = Harness::new(working_state_with_long_log());
    assert_eq!(harness.state().screen(), GuiScreen::Working);
    let before = first_number(&harness, "ok file");
    harness.tab();
    harness.key(Key::PageDown);
    harness.frame(vec![]);
    let after = first_number(&harness, "ok file");
    assert!(
        after > before,
        "PageDown should scroll the focused working log down: {before} -> {after}"
    );
    harness.key(Key::End);
    harness.frame(vec![]);
    let at_end = first_number(&harness, "ok file");
    assert!(at_end > after, "End should jump to the end of the log");
    harness.key(Key::Home);
    harness.frame(vec![]);
    assert_eq!(first_number(&harness, "ok file"), 0);

    // Plan changes list.
    let mut state = update_state();
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(40, 0),
    }));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Plan);
    let before = first_number(&harness, "NEW file");
    harness.tab();
    harness.key(Key::PageDown);
    harness.frame(vec![]);
    let after = first_number(&harness, "NEW file");
    assert!(
        after > before,
        "the first focusable list on Plan is the changes list: {before} -> {after}"
    );

    // Cleanup items list.
    let mut harness = Harness::new(cleanup_state_with_many_items());
    assert_eq!(harness.state().screen(), GuiScreen::Cleanup);
    let before = first_number(&harness, "work-");
    harness.tab();
    harness.key(Key::PageDown);
    harness.frame(vec![]);
    let after = first_number(&harness, "work-");
    assert!(
        after > before,
        "PageDown should scroll the focused cleanup list down: {before} -> {after}"
    );
}

#[test]
fn cleanup_screen_lists_items_and_cancel_confirmation_by_keyboard() {
    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Cleanup)
            .unwrap(),
    );
    state.activate();
    state.apply_cleanup_list(vec!["/tmp/gameup/work-1".into()]);
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Cleanup);
    assert!(!harness.state().cleanup_items().is_empty());

    harness.click_label("Clean now");
    assert_eq!(
        harness.state().confirm(),
        Some(GuiConfirm::Cleanup { count: 1 })
    );
    harness.key(Key::Escape);
    assert_eq!(harness.state().confirm(), None);
    assert_eq!(harness.state().screen(), GuiScreen::Cleanup);
    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Main);
}

#[test]
fn keyboard_tab_and_space_fill_the_setup_form() {
    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);

    // Focus order: Local archive, Torrent, Share code, source edit, target
    // edit, prefix edit, Back, Next: Options.
    harness.tab();
    harness.tab();
    harness.tab();
    harness.tab();
    harness.type_text("game.zip");
    assert_eq!(harness.state().source_text(), "game.zip");
    harness.tab(); // Browse source
    harness.tab(); // target
    harness.type_text("/tmp/target");
    assert_eq!(harness.state().target_text(), "/tmp/target");
    harness.tab(); // Browse target
    harness.tab(); // prefix
    harness.tab(); // Back
    harness.tab(); // Next: Options
    harness.key(Key::Space);
    assert_eq!(harness.state().screen(), GuiScreen::Options);
}

#[test]
fn keyboard_tab_and_space_toggle_options_and_confirm_low_space_risk() {
    let mut harness = Harness::new(update_state());
    assert_eq!(harness.state().screen(), GuiScreen::Options);

    // Focus order: five checkboxes (force reinstall, manifest, history,
    // orphan deletion, low-space), then Back and Plan.
    harness.tab();
    harness.key(Key::Space);
    assert!(harness.state().options().force_reinstall);
    harness.tab();
    harness.key(Key::Space);
    assert!(harness.state().options().manifest);
    harness.tab();
    harness.key(Key::Space);
    assert!(harness.state().options().history);
    harness.tab();
    harness.key(Key::Space);
    assert!(!harness.state().options().delete_orphans);
    harness.tab();
    harness.key(Key::Space);
    assert_eq!(harness.state().confirm(), Some(GuiConfirm::LowSpaceRisk));
    // The confirmation's confirm button has keyboard focus, so Enter
    // accepts it.
    harness.key(Key::Enter);
    assert_eq!(harness.state().confirm(), None);
    assert!(harness.state().options().low_space);
}

fn completion_prompt_state() -> GuiState {
    let mut state = update_state();
    state.set_source_mode(SourceMode::Torrent);
    state.set_completion_prompt(true);
    state.request_plan();
    state.apply_plan_result(Ok(PlanOutcome::Selective {
        plan: plan_summary(1, 0),
    }));
    state.request_run();
    state.apply_run_result(Ok(RunOutcome::Selective(UpdateReport {
        plan: plan_summary(1, 0),
        files_written: 1,
        files_deleted: 0,
        files_kept: vec![],
        bytes_written: 200,
        torrent: None,
    })));
    state.dismiss_result();
    state
}

#[test]
fn completion_prompt_buttons_are_wired() {
    // Both choices are rendered; clicking "Keep for later" asks the glue to
    // defer the work data (which reports an error here because this headless
    // state has no real work directory).
    let mut harness = Harness::new(completion_prompt_state());
    assert_eq!(harness.state().screen(), GuiScreen::CompletionPrompt);
    assert!(harness.texts.iter().any(|(label, _)| label == "Clean now"));
    assert!(
        harness
            .texts
            .iter()
            .any(|(label, _)| label == "Keep for later")
    );
    harness.click_label("Keep for later");
    assert_eq!(harness.state().screen(), GuiScreen::Error);
    assert!(
        harness
            .state()
            .error_text()
            .unwrap()
            .contains("no temporary work data to defer")
    );

    // "Clean now" is also wired and keyboard-focused first.
    let mut harness = Harness::new(completion_prompt_state());
    harness.tab();
    harness.key(Key::Enter);
    assert_eq!(harness.state().screen(), GuiScreen::Error);
    assert!(
        harness
            .state()
            .error_text()
            .unwrap()
            .contains("no temporary work data to clean")
    );
}

#[test]
fn setup_form_accepts_install_flow_and_shows_mode_dependent_fields() {
    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().action(), Some(GuiAction::Install));
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    // Torrent options appear only after switching to torrent mode.
    harness.click_label("Torrent");
    harness.click_label("Next: Options");
    assert_eq!(harness.state().screen(), GuiScreen::Options);
    assert!(harness.texts.iter().any(|(label, _)| label == "Enable DHT"));
    assert!(
        harness
            .texts
            .iter()
            .any(|(label, _)| label == "Enable local peer discovery")
    );
    assert!(
        harness
            .texts
            .iter()
            .any(|(label, _)| label.contains("Extra peer addresses"))
    );
    for label in [
        "Download limit (KiB/s, 0 = unlimited)",
        "Upload limit (KiB/s, 0 = unlimited)",
        "Max connections (0 = default)",
        "Listen port (0 = auto)",
    ] {
        assert!(
            harness.texts.iter().any(|(text, _)| text == label),
            "torrent options must expose {label}: {:?}",
            harness.texts
        );
    }
}

#[test]
fn share_pages_render_folder_tree_code_fingerprint_and_copy_controls() {
    use gameup::share::{ShareEntry, ShareInfo};

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .unwrap(),
    );
    state.activate();
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Share);
    harness.find_text("Share folder");
    harness.find_text("List files");

    harness.state_mut().set_share_folder_text("/tmp/pack");
    harness.state_mut().apply_share_list(Ok(vec![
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
    harness.frame(vec![]);
    assert_eq!(harness.state().screen(), GuiScreen::ShareTree);
    harness.find_text("Select files to share");
    harness.find_text("Start sharing");
    harness.click_label("file a.txt (5 B)");
    assert!(harness.state().is_share_excluded("a.txt"));

    let _ = harness.state_mut().request_share();
    let info = ShareInfo {
        name: "pack".into(),
        code: "gameup://share/1/one-line-code".into(),
        info_hash: "0123456789abcdef0123456789abcdef01234567".into(),
        sha256: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into(),
        peer: "127.0.0.1:6881".into(),
        files: 2,
        total_size: 5,
        piece_length: 16384,
        num_pieces: 1,
    };
    harness.state_mut().apply_share_ready(info);
    harness
        .state_mut()
        .apply_share_status(gameup::flow::ShareStatus {
            peers: 2,
            uploaded: 1234,
            state: "3".into(),
        });
    harness.frame(vec![]);
    assert_eq!(harness.state().screen(), GuiScreen::ShareStatus);
    harness.find_text("gameup://share/1/one-line-code");
    harness.find_text("SHA-256 fingerprint");
    harness.find_text("2 peer(s) connected");
    harness.find_text("Stop sharing");
    harness.click_label("Stop sharing");
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    // Setup source selector offers the share-code mode and label.
    let mut setup = GuiState::new();
    setup.select(0);
    setup.activate();
    setup.set_source_mode(SourceMode::ShareCode);
    let harness = Harness::new(setup);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    harness.find_text("Share code");
    harness.find_text("Copyable share code");
}

#[test]
fn verify_pages_show_problems_repair_and_ok_controls() {
    use gameup::verify::{VerificationReport, VerifyProblem};

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Verify)
            .unwrap(),
    );
    state.activate();
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().action(), Some(GuiAction::Verify));
    harness.find_text("Next: Options");
    harness.click_label("Next: Options");
    assert_eq!(harness.state().screen(), GuiScreen::Options);
    harness.find_text("Verify target");
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Verify)
            .unwrap(),
    );
    state.activate();
    state.set_source_text("/tmp/game.zip");
    state.set_target_text("/tmp/target");
    state.request_verify();
    state.apply_verify_result(Ok(VerificationReport {
        checked_files: 3,
        problems: vec![VerifyProblem::Missing {
            path: PathBuf::from("b.txt"),
        }],
    }));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::VerifyResult);
    harness.find_text("Verification found 1 problem(s)");
    harness.find_text("MISSING b.txt");
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Verify)
            .unwrap(),
    );
    state.activate();
    state.set_source_text("/tmp/game.zip");
    state.set_target_text("/tmp/target");
    state.request_verify();
    state.apply_verify_repair_result(Ok(VerificationReport {
        checked_files: 3,
        problems: vec![],
    }));
    let mut harness = Harness::new(state);
    harness.find_text("Repaired: 3 file(s) verified, target is clean.");
    harness.click_label("OK");
    assert_eq!(harness.state().screen(), GuiScreen::Main);
}

#[test]
fn profiles_page_lists_saved_entries_and_opens_update_flow() {
    use gameup::profile::{Profile, ProfileOptions, SourceDescriptor};

    let dir = std::env::temp_dir().join(format!("gameup-gui-view-profiles-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let profile = Profile {
        name: "demo".into(),
        target_dir: dir.clone(),
        source: SourceDescriptor::Torrent("magnet:?xt=urn:btih:abc".into()),
        prefix: Some("Game/".into()),
        options: ProfileOptions::default(),
    };

    let mut state = GuiState::new();
    state.apply_profiles(Ok(vec![profile.clone()]));
    let mut harness = Harness::new(state);
    assert_eq!(harness.state().screen(), GuiScreen::Profiles);
    harness.find_text("demo");
    harness.find_text("Open for update");
    harness.find_text("Verify");

    // Keyboard Enter opens the selected profile into the options page.
    harness.key(Key::Enter);
    assert_eq!(harness.state().screen(), GuiScreen::Options);
    assert_eq!(harness.state().source_text(), "magnet:?xt=urn:btih:abc");
    harness.find_text("Plan");
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    // Empty state and mouse Back.
    let mut empty = GuiState::new();
    empty.apply_profiles(Ok(vec![]));
    let mut harness = Harness::new(empty);
    harness.find_text("No saved profiles");
    harness.click_label("Back");
    assert_eq!(harness.state().screen(), GuiScreen::Main);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn picker_browse_filters_selects_and_cancels_from_setup_and_share() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gameup-gui-picker-{nonce}"));
    std::fs::create_dir_all(root.join("patches")).unwrap();
    std::fs::write(root.join("update.zip"), b"zip").unwrap();
    std::fs::write(root.join("notes.txt"), b"ignore").unwrap();
    std::fs::write(root.join("seed.torrent"), b"torrent").unwrap();

    let mut setup = GuiState::new();
    setup.select(0);
    setup.activate();
    setup.set_source_text(root.to_string_lossy());
    let mut harness = Harness::new(setup);
    harness.click_label("Browse source");
    harness.find_text("Select archive");

    let filter_label = harness.find_text("Filter");
    harness.click_at(filter_label + Vec2::new(55.0, 0.0));
    harness.type_text("update");
    assert_eq!(harness.window.app().picker().unwrap().filter(), "update");
    assert_eq!(
        harness
            .window
            .app()
            .picker()
            .unwrap()
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["..", "update.zip"]
    );
    harness.frame(vec![]);
    let file_row = harness.find_text("update.zip");
    harness.click_at(file_row - Vec2::new(0.0, 4.0));
    assert_eq!(harness.window.app().picker().unwrap().selected(), 1);
    harness.click_label("Choose");
    assert_eq!(
        harness.state().source_text(),
        root.join("update.zip").to_string_lossy()
    );

    harness.click_label("Browse target");
    harness.find_text("Select folder");
    harness.key(Key::Escape);
    assert_eq!(harness.state().screen(), GuiScreen::Setup);
    assert_eq!(harness.state().target_text(), "");
    harness
        .state_mut()
        .set_target_text(root.to_string_lossy().into_owned());
    harness.click_label("Browse target");
    harness.click_label("Choose this folder");
    assert_eq!(
        harness.state().target_text(),
        root.to_string_lossy().into_owned()
    );

    harness.state_mut().set_source_mode(SourceMode::Torrent);
    harness
        .state_mut()
        .set_source_text(root.to_string_lossy().into_owned());
    harness.frame(vec![]);
    harness.click_label("Browse source");
    let filter_label = harness.find_text("Filter");
    harness.click_at(filter_label + Vec2::new(55.0, 0.0));
    harness.type_text("seed");
    harness.find_text("seed.torrent");
    assert_eq!(harness.window.app().picker().unwrap().filter(), "seed");
    assert_eq!(harness.window.app().picker().unwrap().entries().len(), 2);
    harness.key(Key::ArrowDown);
    harness.key(Key::Enter);
    assert_eq!(
        harness.state().source_text(),
        root.join("seed.torrent").to_string_lossy()
    );

    let mut share = GuiState::new();
    share.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .unwrap(),
    );
    share.activate();
    share.set_share_folder_text(root.to_string_lossy());
    let mut harness = Harness::new(share);
    harness.click_label("Browse folder");
    harness.find_text("Select folder");
    harness.click_label("Choose this folder");
    assert_eq!(harness.state().share_folder_text(), root.to_string_lossy());

    let _ = std::fs::remove_dir_all(&root);
}
