//! GUI front-end glue: command execution and worker threads.
//!
//! The state decides *what* should happen; this module does the I/O. Worker
//! bodies run on threads via [`spawn_worker`] and report through a handler,
//! with panics turned into error results by the shared [`guard_worker`] so a
//! panicking worker can never freeze the window. Like the TUI worker
//! boundary, errors crossing it are plain display strings for the error
//! screen, not library error types.

use crate::gui::state::{GuiCommand, GuiState};
use crate::worker::guard_worker;

/// The GUI application: state plus the quit signal for the window.
pub struct GuiApp {
    state: GuiState,
    quit: bool,
}

impl GuiApp {
    pub fn new(state: GuiState) -> Self {
        Self { state, quit: false }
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

    /// Execute one state command; [`GuiCommand::Quit`] closes the window.
    pub fn execute(&mut self, cmd: GuiCommand) {
        match cmd {
            GuiCommand::Quit => self.quit = true,
        }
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