//! GUI front-end glue: command execution and worker threads.
//!
//! The state decides *what* should happen; this module does the I/O. Worker
//! bodies run on threads via [`spawn_worker`] and report through a handler,
//! with panics turned into error results by the shared [`guard_worker`] so a
//! panicking worker can never freeze the window. Like the TUI worker
//! boundary, errors crossing it are plain display strings for the error
//! screen, not library error types.

use crate::flow::{
    self, PlanOutcome, RunOutcome, RunRequest, ShareRequest, ShareSessionEvent, ShareStatus,
    SourceMode, check_target, plan_work, repair_verify_work, run_work, verify_work,
};
use crate::gui::state::{GuiCommand, GuiScreen, GuiState};
use crate::lifecycle::{self, CleanupReport, WorkDir};
use crate::picker::{PickerMode, PickerState};
use crate::profile::ProfileStore;
use crate::share::{self, ShareEntry, ShareInfo};
use crate::updater::{Progress, UpdateEvent};
use crate::verify::VerificationReport;
use crate::worker::guard_worker;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// Folder scan for the share exclusion tree finished.
    ShareList(Result<Vec<ShareEntry>, String>),
    /// Share torrent built and seeder ready (or failed).
    ShareReady(Result<ShareInfo, String>),
    /// Periodic seeding status update.
    ShareStatus(ShareStatus),
    /// Verify check finished.
    Verify(Result<VerificationReport, String>),
    /// Repair-plus-verify finished.
    VerifyRepair(Result<VerificationReport, String>),
}

/// Keeps the app's pending-worker counter accurate even if a handler panics.
struct PendingGuard(Arc<AtomicUsize>);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Field receiving the selected path from the built-in picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerDestination {
    Source,
    Target,
    ShareFolder,
}

struct ActivePicker {
    state: PickerState,
    destination: PickerDestination,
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
    /// Stop signal of the active folder-share seeding worker.
    share_stop: Option<Arc<AtomicBool>>,
    /// Active file/folder browser (front-end I/O state, separate from GuiState).
    picker: Option<ActivePicker>,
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
            share_stop: None,
            picker: None,
        }
    }

    pub fn state(&self) -> &GuiState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut GuiState {
        &mut self.state
    }

    pub fn picker(&self) -> Option<&PickerState> {
        self.picker.as_ref().map(|active| &active.state)
    }

    pub fn open_picker(&mut self, mode: PickerMode, hint: &str, destination: PickerDestination) {
        self.picker = Some(ActivePicker {
            state: PickerState::open(mode, hint),
            destination,
        });
    }

    pub fn cancel_picker(&mut self) {
        self.picker = None;
    }

    pub fn set_picker_filter(&mut self, filter: String) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.set_filter(filter);
        }
    }

    pub fn select_picker_index(&mut self, index: usize) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.select_index(index);
        }
    }

    pub fn move_picker_selection(&mut self, delta: isize) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.move_selection(delta);
        }
    }

    pub fn activate_picker_selection(&mut self) {
        let picked = self
            .picker
            .as_mut()
            .and_then(|picker| picker.state.activate_selected());
        if let Some(path) = picked {
            self.apply_picker_path(path);
        }
    }

    pub fn choose_picker_path(&mut self, path: PathBuf) {
        self.apply_picker_path(path);
    }

    pub fn choose_picker_directory(&mut self) {
        let path = self.picker.as_ref().and_then(|picker| {
            picker
                .state
                .mode()
                .is_directory()
                .then(|| picker.state.select_current_dir())
        });
        if let Some(path) = path {
            self.apply_picker_path(path);
        }
    }

    fn apply_picker_path(&mut self, path: PathBuf) {
        let Some(active) = self.picker.take() else {
            return;
        };
        let text = path.to_string_lossy().into_owned();
        match active.destination {
            PickerDestination::Source => self.state.set_source_text(text),
            PickerDestination::Target => self.state.set_target_text(text),
            PickerDestination::ShareFolder => self.state.set_share_folder_text(text),
        }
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
        if self.state.screen() != GuiScreen::ShareStatus {
            self.stop_share();
        }
    }

    fn stop_share(&mut self) {
        if let Some(stopping) = self.share_stop.take() {
            stopping.store(true, Ordering::Relaxed);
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
            WorkerMsg::ShareList(result) => self.state.apply_share_list(result),
            WorkerMsg::ShareReady(result) => match result {
                Ok(info) => self.state.apply_share_ready(info),
                Err(message) => self.state.apply_error(message),
            },
            WorkerMsg::ShareStatus(status) => self.state.apply_share_status(status),
            WorkerMsg::Verify(result) => self.state.apply_verify_result(result),
            WorkerMsg::VerifyRepair(result) => self.state.apply_verify_repair_result(result),
        }
    }

    /// Execute one state command; [`GuiCommand::Quit`] closes the window.
    pub fn execute(&mut self, cmd: GuiCommand) {
        match cmd {
            GuiCommand::Quit => self.quit = true,
            GuiCommand::LoadCleanup => self.spawn_cleanup_list(),
            GuiCommand::LoadProfiles => {
                let result = ProfileStore::load_optional(&ProfileStore::default_path())
                    .map(|store| store.profiles().to_vec())
                    .map_err(|err| format!("cannot load profiles: {err}"));
                self.state.apply_profiles(result);
            }
            GuiCommand::ActivateProfile { profile, action } => match profile.check_paths() {
                Ok(()) => self.state.apply_profile_loaded(&profile, action),
                Err(err) => self.state.apply_error(err.to_string()),
            },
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
            GuiCommand::ListShareEntries { folder } => self.spawn_share_list(folder),
            GuiCommand::Share(req) => self.spawn_share(req),
            GuiCommand::StopShare => self.stop_share(),
            GuiCommand::Verify(req) => self.spawn_verify(req, false),
            GuiCommand::RepairVerify(req) => self.spawn_verify(req, true),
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
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode) {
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
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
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

    fn spawn_verify(&mut self, req: RunRequest, repair: bool) {
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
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
            move || {
                let result = if repair {
                    repair_verify_work(&req, save_dir.as_deref(), &progress)
                } else {
                    verify_work(&req, save_dir.as_deref(), &progress)
                };
                result.map_err(|err| err.to_string())
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(if repair {
                    WorkerMsg::VerifyRepair(result)
                } else {
                    WorkerMsg::Verify(result)
                });
            },
        );
    }

    fn spawn_share_list(&self, folder: PathBuf) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || share::list_folder_entries(&folder).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::ShareList(result));
            },
        );
    }

    fn spawn_share(&mut self, req: ShareRequest) {
        self.stop_share();
        let stopping = Arc::new(AtomicBool::new(false));
        self.share_stop = Some(stopping.clone());
        let tx = self.tx.clone();
        let tx_handler = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                let prepared = flow::prepare_share(&req).map_err(|err| err.to_string())?;
                flow::run_share(&prepared, &req, &stopping, |event| match event {
                    ShareSessionEvent::Ready(info) => {
                        let _ = tx.send(WorkerMsg::ShareReady(Ok(info)));
                    }
                    ShareSessionEvent::Status(status) => {
                        let _ = tx.send(WorkerMsg::ShareStatus(status));
                    }
                })
                .map_err(|err| err.to_string())?;
                Ok(())
            },
            move |result: Result<(), String>| {
                let _guard = guard;
                if let Err(message) = result {
                    let _ = tx_handler.send(WorkerMsg::ShareReady(Err(message)));
                }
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
