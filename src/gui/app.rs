//! GUI front-end glue: command execution and worker threads.
//!
//! The state decides *what* should happen; this module does the I/O. Worker
//! bodies run on threads via [`spawn_worker`] and report through a handler,
//! with panics turned into error results by the shared [`guard_worker`] so a
//! panicking worker can never freeze the window. Like the TUI worker
//! boundary, errors crossing it are plain display strings for the error
//! screen, not library error types.

use crate::flow::{PlanOutcome, RunRequest, SourceMode, check_target, plan_work};
use crate::gui::state::{GuiCommand, GuiScreen, GuiState};
use crate::lifecycle::WorkDir;
use crate::updater::Progress;
use crate::worker::guard_worker;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Messages a worker sends back to the window loop.
enum WorkerMsg {
    Plan(Result<PlanOutcome, String>),
}

/// The GUI application: state, worker channel, and the quit signal for the
/// window.
pub struct GuiApp {
    state: GuiState,
    quit: bool,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    /// Temporary work directory of the torrent flow, from the plan until the
    /// flow is abandoned.
    work: Option<WorkDir>,
}

impl GuiApp {
    pub fn new(state: GuiState) -> Self {
        let (tx, rx) = channel();
        Self {
            state,
            quit: false,
            tx,
            rx,
            work: None,
        }
    }

    pub fn state(&self) -> &GuiState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut GuiState {
        &mut self.state
    }

    /// Whether the window should close.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// Feed any finished worker results into the state and release the work
    /// directory once the flow has returned to the main menu.
    pub fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Plan(result) => self.state.apply_plan_result(result),
            }
        }
        if self.state.screen() == GuiScreen::Main {
            drop(self.work.take());
        }
    }

    /// Execute one state command; [`GuiCommand::Quit`] closes the window.
    pub fn execute(&mut self, cmd: GuiCommand) {
        match cmd {
            GuiCommand::Quit => self.quit = true,
            GuiCommand::Plan(req) => self.spawn_plan(req),
            GuiCommand::TargetCheck { target } => {
                let check = check_target(&target);
                if let Some(next) = self.state.apply_target_check(check) {
                    self.execute(next);
                }
            }
        }
    }

    fn spawn_plan(&mut self, req: RunRequest) {
        // Torrent plans need a work directory as the torrent save dir.
        if req.source_mode == SourceMode::Torrent {
            // Replace any stale work directory from an abandoned flow.
            drop(self.work.take());
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.state
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work.as_ref().map(|work| work.path().to_path_buf());
        let tx = self.tx.clone();
        spawn_worker(
            move || {
                // Progress display lands in slice 3; discard events for now.
                let progress = Progress::new(|_| {});
                plan_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string())
            },
            move |result| {
                let _ = tx.send(WorkerMsg::Plan(result));
            },
        );
    }
}

/// Run a worker body on a thread and hand its result to `handler`. A
/// panicking body becomes an error result carrying the panic message.
pub fn spawn_worker<T, F, G>(body: F, handler: G)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
    G: FnOnce(Result<T, String>) + Send + 'static,
{
    std::thread::spawn(move || handler(guard_worker(body)));
}
