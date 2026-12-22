//! Headless tests for the GUI front-end glue (T6 slice 1): worker spawning
//! delivers results through the handler and turns panics into error results,
//! so a panicking worker can never freeze the window. No eframe runtime.

use gameup::flow::{PlanOutcome, SourceMode};
use gameup::gui::app::{GuiApp, spawn_worker};
use gameup::gui::state::{GuiCommand, GuiConfirm, GuiScreen, GuiState};
use gameup::torrent::{self, Seeder};
use std::io::Write;
use std::time::{Duration, Instant};

#[test]
fn worker_results_reach_the_handler() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_worker(
        || Ok::<_, String>(42),
        move |result| {
            let _ = tx.send(result);
        },
    );
    assert_eq!(rx.recv().unwrap(), Ok(42));
}

#[test]
fn worker_errors_reach_the_handler() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_worker(
        || Err::<(), String>("boom".into()),
        move |result| {
            let _ = tx.send(result);
        },
    );
    assert_eq!(rx.recv().unwrap(), Err("boom".to_string()));
}

#[test]
fn worker_panics_become_error_results() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_worker(
        || -> Result<(), String> {
            panic!("worker exploded");
        },
        move |result| {
            let _ = tx.send(result);
        },
    );
    let Err(message) = rx.recv().unwrap() else {
        panic!("a panicking worker must not report success");
    };
    assert!(
        message.contains("worker exploded"),
        "the panic payload must reach the error screen: {message}"
    );
}

#[test]
fn quit_command_marks_the_app_quit() {
    let mut app = GuiApp::new(GuiState::new());
    assert!(!app.quit_requested());
    app.execute(GuiCommand::Quit);
    assert!(app.quit_requested());
}

#[test]
fn plan_command_runs_a_worker_and_reaches_the_plan_screen() {
    let dir = std::env::temp_dir().join(format!("gameup-gui-plan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("game.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("a.txt", opts).unwrap();
    writer.write_all(b"alpha").unwrap();
    writer.start_file("b.txt", opts).unwrap();
    writer.write_all(b"beta").unwrap();
    writer.finish().unwrap();

    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text(archive.to_str().unwrap());
    state.set_target_text(dir.join("target").to_str().unwrap());
    state.open_options();
    let command = state.request_plan().expect("plan command");
    assert_eq!(state.screen(), GuiScreen::Working);

    let mut app = GuiApp::new(state);
    app.execute(command);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.state().screen() == GuiScreen::Working && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        app.drain();
    }
    assert_eq!(app.state().screen(), GuiScreen::Plan);
    let view = app.state().plan_view().expect("plan view");
    assert!(matches!(view.outcome, PlanOutcome::Selective { .. }));
    assert_eq!(view.outcome.change_count(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn target_check_command_reports_non_directories_and_replace_confirm() {
    let dir = std::env::temp_dir().join(format!("gameup-gui-target-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("file.txt");
    std::fs::write(&file, b"x").unwrap();

    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text(file.to_str().unwrap());
    state.open_options();
    let command = state.request_plan().expect("target check command");
    let mut app = GuiApp::new(state);
    app.execute(command);
    assert_eq!(app.state().screen(), GuiScreen::Error);
    assert!(
        app.state()
            .error_text()
            .unwrap()
            .contains("not a directory")
    );

    let mut state = GuiState::new();
    state.select(1);
    state.activate();
    state.set_source_text("game.zip");
    state.set_target_text(dir.to_str().unwrap());
    state.open_options();
    let command = state.request_plan().expect("target check command");
    app = GuiApp::new(state);
    app.execute(command);
    assert_eq!(app.state().screen(), GuiScreen::Options);
    assert_eq!(app.state().confirm(), Some(GuiConfirm::InstallReplace));
    assert_eq!(app.state_mut().answer_confirm(false), None);
    assert_eq!(app.state().screen(), GuiScreen::Options);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn wait_for_screen(app: &mut GuiApp, screen: GuiScreen) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.state().screen() != screen && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        app.drain();
    }
    assert_eq!(app.state().screen(), screen);
}

#[test]
fn run_command_executes_update_and_reaches_the_result_screen() {
    let dir = std::env::temp_dir().join(format!("gameup-gui-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("game.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("a.txt", opts).unwrap();
    writer.write_all(b"alpha").unwrap();
    writer.start_file("b.txt", opts).unwrap();
    writer.write_all(b"beta").unwrap();
    writer.finish().unwrap();
    let target = dir.join("target");

    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_text(archive.to_str().unwrap());
    state.set_target_text(target.to_str().unwrap());
    state.open_options();
    let plan_cmd = state.request_plan().expect("plan command");
    let mut app = GuiApp::new(state);
    app.execute(plan_cmd);
    wait_for_screen(&mut app, GuiScreen::Plan);

    let run_cmd = app.state_mut().request_run().expect("run command");
    app.execute(run_cmd);
    wait_for_screen(&mut app, GuiScreen::Result);
    let result = app.state().result().expect("result view");
    assert!(
        result.lines.iter().any(|line| line.contains("written")),
        "result should summarize the run: {:?}",
        result.lines
    );
    assert_eq!(
        std::fs::read_to_string(target.join("a.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("b.txt")).unwrap(),
        "beta"
    );

    app.state_mut().dismiss_result();
    assert_eq!(app.state().screen(), GuiScreen::Main);
    app.drain();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn torrent_plan_and_run_work_against_a_loopback_seeder() {
    let dir = std::env::temp_dir().join(format!("gameup-gui-torrent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("game.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("a.txt", opts).unwrap();
    writer.write_all(b"alpha").unwrap();
    writer.start_file("b.txt", opts).unwrap();
    writer.write_all(b"beta").unwrap();
    writer.finish().unwrap();

    let torrent_bytes = torrent::create_torrent_bytes(&archive, 32 * 1024).unwrap();
    let torrent_path = dir.join("game.zip.torrent");
    std::fs::write(&torrent_path, &torrent_bytes).unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(torrent_bytes, &archive, seed_port, false).unwrap();
    let target = dir.join("target");

    let mut state = GuiState::new();
    state.select(0);
    state.activate();
    state.set_source_mode(SourceMode::Torrent);
    state.set_source_text(torrent_path.to_str().unwrap());
    state.set_target_text(target.to_str().unwrap());
    state.open_options();
    state.set_peers_text(format!("127.0.0.1:{seed_port}"));
    let plan_cmd = state.request_plan().expect("plan command");

    let mut app = GuiApp::new(state);
    app.execute(plan_cmd);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.state().screen() == GuiScreen::Working && Instant::now() < deadline {
        seeder.tick();
        std::thread::sleep(Duration::from_millis(20));
        app.drain();
    }
    assert_eq!(app.state().screen(), GuiScreen::Plan);
    let view = app.state().plan_view().expect("plan view");
    assert!(matches!(view.outcome, PlanOutcome::Selective { .. }));
    assert_eq!(view.outcome.change_count(), 2);

    let run_cmd = app.state_mut().request_run().expect("run command");
    app.execute(run_cmd);
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.state().screen() == GuiScreen::Working && Instant::now() < deadline {
        seeder.tick();
        std::thread::sleep(Duration::from_millis(20));
        app.drain();
    }
    seeder.tick();
    assert_eq!(app.state().screen(), GuiScreen::Result);
    assert_eq!(
        std::fs::read_to_string(target.join("a.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("b.txt")).unwrap(),
        "beta"
    );

    app.state_mut().dismiss_result();
    app.drain();
    assert_eq!(app.state().screen(), GuiScreen::Main);
    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clean_work_without_work_data_reports_an_error() {
    let mut app = GuiApp::new(GuiState::new());
    app.execute(GuiCommand::CleanWorkNow);
    assert_eq!(app.state().screen(), GuiScreen::Error);
    assert!(
        app.state()
            .error_text()
            .unwrap()
            .contains("no temporary work data")
    );
}

#[test]
fn share_commands_run_scan_and_seed_worker_and_stop_cleanly() {
    use gameup::gui::state::MenuItem;

    let dir = std::env::temp_dir().join(format!("gameup-gui-share-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pack = dir.join("pack");
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("a.txt"), b"alpha").unwrap();

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Share)
            .unwrap(),
    );
    state.activate();
    state.set_share_folder_text(pack.display().to_string());
    let cmd = state.request_share_list().expect("list command");
    let mut app = GuiApp::new(state);
    app.execute(cmd);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.state().screen() == GuiScreen::Share && Instant::now() < deadline {
        app.drain();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.state().screen(), GuiScreen::ShareTree);
    assert_eq!(app.state().share_entries().len(), 1);

    let cmd = app.state_mut().request_share().expect("share command");
    app.execute(cmd);
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.state().share_info().is_none() && Instant::now() < deadline {
        app.drain();
        assert_ne!(app.state().screen(), GuiScreen::Error);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.state().screen(), GuiScreen::ShareStatus);
    let info = app.state().share_info().expect("share ready").clone();
    assert!(info.code.starts_with("gameup://share/1/"));
    assert_eq!(info.name, "pack");

    let stop = app.state_mut().request_stop_share().expect("stop command");
    app.execute(stop);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.is_busy() && Instant::now() < deadline {
        app.drain();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!app.is_busy(), "the seeding worker must stop promptly");
    assert_eq!(app.state().screen(), GuiScreen::Main);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn verify_command_checks_and_repairs_affected_files() {
    use gameup::gui::state::MenuItem;

    let dir = std::env::temp_dir().join(format!("gameup-gui-verify-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("game.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("a.txt", opts).unwrap();
    writer.write_all(b"alpha").unwrap();
    writer.start_file("b.txt", opts).unwrap();
    writer.write_all(b"beta").unwrap();
    writer.finish().unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("a.txt"), b"alpha").unwrap();
    std::fs::write(target.join("extra.txt"), b"keep me").unwrap();

    let mut state = GuiState::new();
    state.select(
        MenuItem::ALL
            .iter()
            .position(|&item| item == MenuItem::Verify)
            .unwrap(),
    );
    state.activate();
    state.set_source_text(archive.to_str().unwrap());
    state.set_target_text(target.to_str().unwrap());
    let check = state.request_verify().expect("verify command");
    let mut app = GuiApp::new(state);
    app.execute(check);
    wait_for_screen(&mut app, GuiScreen::VerifyResult);
    let report = app.state().verify_report().expect("report");
    assert_eq!(report.checked_files, 2);
    assert_eq!(report.problem_count(), 1);
    assert_eq!(report.problems[0].path(), std::path::Path::new("b.txt"));
    assert!(app.state().verify_can_repair());

    let repair = app
        .state_mut()
        .request_repair_verify()
        .expect("repair command");
    app.execute(repair);
    wait_for_screen(&mut app, GuiScreen::VerifyResult);
    let report = app.state().verify_report().expect("post-repair report");
    assert!(report.is_clean(), "{:?}", report.problems);
    assert!(app.state().verify_repaired());
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"beta");
    assert_eq!(std::fs::read(target.join("extra.txt")).unwrap(), b"keep me");
    app.state_mut().dismiss_verify_result();
    assert_eq!(app.state().screen(), GuiScreen::Main);
    app.drain();
    let _ = std::fs::remove_dir_all(&dir);
}
