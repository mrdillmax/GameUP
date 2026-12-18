//! GUI front-end glue: command execution and worker threads.
//!
//! The state decides *what* should happen; this module does the I/O. Worker
//! bodies run on threads via [`spawn_worker`] and report through a handler,
//! with panics turned into error results by the shared [`guard_worker`] so a
//! panicking worker can never freeze the window. Like the TUI worker
//! boundary, errors crossing it are plain display strings for the error
//! screen, not library error types.

use crate::flow::{
    PlanOutcome, RunOutcome, RunRequest, SourceMode, check_target, plan_work, run_work,
};
use crate::gui::state::{GuiCommand, GuiScreen, GuiState};
use crate::lifecycle::{self, CleanupReport, WorkDir};
use crate::updater::{Progress, UpdateEvent};
use crate::worker::guard_worker;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Messages a worker sends back to the window loop.
enum WorkerMsg {
    /// A progress event streamed from a plan/run worker.
    Event(UpdateEvent),
    /// The plan phase finished.
    Plan(Result<PlanOutcome, String>),
    /// The run phase finished.
    Run(Result<RunOutcome, String>),
    /// The deferred-cleanup registry contents.
    CleanupList(Result<Vec<PathBuf>, String>),
    /// Deferred cleanup ran (or failed).
    CleanupDone(Result<CleanupReport, String>),
    /// Work-data cleaning/deferring ran (or failed).
    WorkDone(Result<String, String>),
}

/// Keeps the app's pending-worker counter accurate even if a handler panics.
struct PendingGuard(Arc<AtomicUsize>);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The GUI application: state, worker channel, and the quit signal for the
/// window.
pub struct GuiApp {
    state: GuiState,
    quit: bool,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    /// Temporary work directory of the torrent flow, from the plan until the
    /// run's completion choice consumes it (or the flow is abandoned).
    work: Option<WorkDir>,
    /// Number of worker threads that have not reported back yet.
    pending: Arc<AtomicUsize>,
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
            pending: Arc::new(AtomicUsize::new(0)),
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

    /// Whether any background worker is still running.
    pub fn is_busy(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0
    }

    /// Feed any finished worker results into the state and release the work
    /// directory once the flow has returned to the main menu.
    pub fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.feed(msg);
        }
        if self.state.screen() == GuiScreen::Main {
            drop(self.work.take());
        }
    }

    fn feed(&mut self, msg: WorkerMsg) {
        match msg {
            WorkerMsg::Event(event) => self.state.apply_event(&event),
            WorkerMsg::Plan(result) => self.state.apply_plan_result(result),
            WorkerMsg::Run(result) => self.state.apply_run_result(result),
            WorkerMsg::CleanupList(result) => match result {
                Ok(items) => self.state.apply_cleanup_list(items),
                Err(message) => self.state.apply_error(message),
            },
            WorkerMsg::CleanupDone(result) => match result {
                Ok(report) => self.state.apply_cleanup_done(report),
                Err(message) => self.state.apply_error(message),
            },
            WorkerMsg::WorkDone(result) => match result {
                Ok(status) => self.state.apply_work_done(status),
                Err(message) => self.state.apply_error(message),
            },
        }
    }

    /// Execute one state command; [`GuiCommand::Quit`] closes the window.
    pub fn execute(&mut self, cmd: GuiCommand) {
        match cmd {
            GuiCommand::Quit => self.quit = true,
            GuiCommand::LoadCleanup => self.spawn_cleanup_list(),
            GuiCommand::Plan(req) => self.spawn_plan(req),
            GuiCommand::TargetCheck { target } => {
                let check = check_target(&target);
                if let Some(next) = self.state.apply_target_check(check) {
                    self.execute(next);
                }
            }
            GuiCommand::Run(req) => self.spawn_run(req),
            GuiCommand::CleanupNow => self.spawn_cleanup_now(),
            GuiCommand::CleanWorkNow => self.spawn_clean_work(),
            GuiCommand::DeferWork => self.spawn_defer_work(),
        }
    }

    /// A progress callback cloning every event into the loop's channel.
    fn progress(&self) -> Progress {
        let tx = self.tx.clone();
        Progress::new(move |event: &UpdateEvent| {
            let _ = tx.send(WorkerMsg::Event(event.clone()));
        })
    }

    fn pending_guard(&self) -> PendingGuard {
        self.pending.fetch_add(1, Ordering::SeqCst);
        PendingGuard(self.pending.clone())
    }

    fn spawn_plan(&mut self, req: RunRequest) {
        // Torrent plans need a work directory as the torrent save dir; it
        // lives until the run's completion choice. Archive plans need none.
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
        let progress = self.progress();
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || plan_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::Plan(result));
            },
        );
    }

    fn spawn_run(&mut self, req: RunRequest) {
        // The plan phase normally created the work directory; recreate it
        // defensively if the flow somehow reaches a run without one.
        if req.source_mode == SourceMode::Torrent && self.work.is_none() {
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
        let progress = self.progress();
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || run_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::Run(result));
            },
        );
    }

    fn spawn_cleanup_list(&self) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            || lifecycle::load_cleanup_items().map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::CleanupList(result));
            },
        );
    }

    fn spawn_cleanup_now(&self) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            || lifecycle::cleanup_deferred().map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::CleanupDone(result));
            },
        );
    }

    fn spawn_clean_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.state
                .apply_error("no temporary work data to clean".into());
            return;
        };
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                work.cleanup_now()
                    .map(|bytes| format!("Cleaned temporary work data ({bytes} bytes)."))
                    .map_err(|err| format!("failed to clean temporary work data: {err}"))
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::WorkDone(result));
            },
        );
    }

    fn spawn_defer_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.state
                .apply_error("no temporary work data to defer".into());
            return;
        };
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                // On any failure the work guard is dropped and its directory
                // is removed with it; say so instead of leaving the user
                // thinking the data is still around.
                lifecycle::defer_work(&mut work)
                    .map(|()| "Temporary work data kept for later cleanup.".to_string())
                    .map_err(|err| format!("{err} (the temporary work data was removed)"))
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::WorkDone(result));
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
