//! Headless tests for the GUI front-end glue (T6 slice 1): worker spawning
//! delivers results through the handler and turns panics into error results,
//! so a panicking worker can never freeze the window. No eframe runtime.

use gameup::gui::app::spawn_worker;
use gameup::gui::state::{GuiCommand, GuiState};

#[test]
fn worker_results_reach_the_handler() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_worker(|| Ok::<_, String>(42), move |result| {
        let _ = tx.send(result);
    });
    assert_eq!(rx.recv().unwrap(), Ok(42));
}

#[test]
fn worker_errors_reach_the_handler() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_worker(|| Err::<(), String>("boom".into()), move |result| {
        let _ = tx.send(result);
    });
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
    let mut app = gameup::gui::app::GuiApp::new(GuiState::new());
    assert!(!app.quit_requested());
    app.execute(GuiCommand::Quit);
    assert!(app.quit_requested());
}