//! crossterm event loop for the TUI: terminal setup/teardown, worker threads,
//! and execution of the model's [`Command`]s against the library core.
//!
//! The model decides *what* should happen; this module does the I/O and feeds
//! results back. Plan/run workers run on threads and report through an `mpsc`
//! channel, so the UI stays responsive while planning or running.

use crate::flow::{
    self, ShareRequest, ShareSessionEvent, ShareStatus, check_target, plan_work,
    repair_verify_work, run_work, verify_work,
};
use crate::lifecycle::{self, CleanupReport, WorkDir};
use crate::profile::ProfileStore;
use crate::settings::AppSettings;
use crate::share::{self, ShareEntry, ShareInfo};
use crate::tui::model::{Command, Model, PlanOutcome, RunOutcome, RunRequest, Screen, SourceMode};
use crate::tui::view;
use crate::updater::{Progress, UpdateEvent};
use crate::verify::VerificationReport;
use crate::worker::guard_worker;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers,
    MouseEvent,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

mod terminal;
mod workers;

use terminal::{TuiTerminal, init_terminal};

/// Messages a worker sends back to the event loop.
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

/// Runs the interactive TUI: the bare `gameup` entry point (SPEC C6).
pub fn run() -> std::io::Result<()> {
    let mut guard = init_terminal()?;
    // Restoring happens in `TerminalGuard::drop`, which also covers panics.
    let result = event_loop(&mut guard.terminal);
    drop(guard);
    result
}
/// The event-loop state: model, worker channel, and the torrent flow's work
/// directory.
struct App {
    model: Model,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    /// Temporary work directory of the torrent flow, from the plan until the
    /// run's completion choice consumes it (or the flow is abandoned).
    work: Option<WorkDir>,
    /// Stop signal of the active folder-share seeding worker.
    share_stop: Option<Arc<AtomicBool>>,
}
fn event_loop(terminal: &mut TuiTerminal) -> std::io::Result<()> {
    let mut model = Model::new();
    let size = terminal.size()?;
    model.set_size(size.width, size.height);
    // Settings: the post-run completion prompt is opt-in.
    if let Ok(settings) = AppSettings::load_optional(&AppSettings::default_path()) {
        model.set_completion_prompt(settings.completion_prompt);
        model.set_network_options(
            settings.download_limit_kib,
            settings.upload_limit_kib,
            settings.max_connections,
            settings.listen_port,
        );
    }

    let (tx, rx) = channel::<WorkerMsg>();
    let mut app = App {
        model,
        tx,
        rx,
        work: None,
        share_stop: None,
    };

    loop {
        terminal.draw(|frame| view::draw(&app.model, frame))?;

        // Worker results first, then fresh input.
        while let Ok(msg) = app.rx.try_recv() {
            app.feed(msg);
        }

        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) => {
                    if is_ctrl_c(&key) {
                        // Ctrl+C quits when nothing is running; during a run
                        // the operation cannot be cancelled (the help says
                        // so). Note: quitting from the completion prompt
                        // discards the pending clean/defer choice — the work
                        // data is removed with the process.
                        if app.model.screen() != Screen::Working {
                            break;
                        }
                    } else if !app.key(key) {
                        break;
                    }
                }
                Event::Mouse(mouse) => {
                    if !app.mouse(mouse) {
                        break;
                    }
                }
                Event::Resize(width, height) => app.model.set_size(width, height),
                _ => {}
            }
        }

        // Back at the main menu with work data still around: the flow ended
        // without a clean/defer choice, so remove the temporary work dir.
        if app.model.screen() == Screen::Main {
            drop(app.work.take());
        }
        // Leaving the share status screen for any reason stops seeding.
        if app.model.screen() != Screen::ShareStatus {
            app.stop_share();
        }
    }
    Ok(())
}

fn is_ctrl_c(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
}

impl App {
    /// Feed one worker result into the model.
    fn feed(&mut self, msg: WorkerMsg) {
        match msg {
            WorkerMsg::Event(event) => self.model.apply_event(&event),
            WorkerMsg::Plan(result) => self.model.apply_plan_result(result),
            WorkerMsg::Run(result) => self.model.apply_run_result(result),
            WorkerMsg::CleanupList(result) => match result {
                Ok(items) => self.model.apply_cleanup_list(items),
                Err(message) => self.model.apply_error(message),
            },
            WorkerMsg::CleanupDone(result) => match result {
                Ok(report) => self.model.apply_cleanup_done(report),
                Err(message) => self.model.apply_error(message),
            },
            WorkerMsg::WorkDone(result) => match result {
                Ok(status) => self.model.apply_work_done(status),
                Err(message) => self.model.apply_error(message),
            },
            WorkerMsg::ShareList(result) => self.model.apply_share_entries(result),
            WorkerMsg::ShareReady(result) => match result {
                Ok(info) => self.model.apply_share_ready(info),
                Err(message) => self.model.apply_error(message),
            },
            WorkerMsg::ShareStatus(status) => self.model.apply_share_status(status),
            WorkerMsg::Verify(result) => self.model.apply_verify_result(result),
            WorkerMsg::VerifyRepair(result) => self.model.apply_verify_repair_result(result),
        }
    }

    fn stop_share(&mut self) {
        if let Some(stopping) = self.share_stop.take() {
            stopping.store(true, Ordering::Relaxed);
        }
    }

    /// Execute one model command against the library core; returns `false`
    /// when the TUI should quit.
    fn execute(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Quit => false,
            Command::LoadCleanup => {
                self.spawn_cleanup_list();
                true
            }
            Command::LoadProfiles => {
                let result = ProfileStore::load_optional(&ProfileStore::default_path())
                    .map(|store| store.profiles().to_vec())
                    .map_err(|err| format!("cannot load profiles: {err}"));
                self.model.apply_profiles(result);
                true
            }
            Command::ActivateProfile { profile, action } => {
                match profile.check_paths() {
                    Ok(()) => self.model.apply_profile_loaded(&profile, action),
                    Err(err) => self.model.apply_error(err.to_string()),
                }
                true
            }
            Command::Plan(req) => {
                self.spawn_plan(&req);
                true
            }
            Command::TargetCheck { target } => {
                let state = check_target(&target);
                match self.model.apply_target_check(state) {
                    Some(next) => self.execute(next),
                    None => true,
                }
            }
            Command::Run(req) => {
                self.spawn_run(&req);
                true
            }
            Command::CleanupNow => {
                self.spawn_cleanup_now();
                true
            }
            Command::CleanWorkNow => {
                self.spawn_clean_work();
                true
            }
            Command::DeferWork => {
                self.spawn_defer_work();
                true
            }
            Command::ListShare(folder) => {
                self.spawn_share_list(folder);
                true
            }
            Command::Share(req) => {
                self.spawn_share(req);
                true
            }
            Command::StopShare => {
                self.stop_share();
                true
            }
            Command::Verify(req) => {
                self.spawn_verify(&req, false);
                true
            }
            Command::RepairVerify(req) => {
                self.spawn_verify(&req, true);
                true
            }
            Command::CopyShareCode(code) => {
                use base64::Engine;
                let escape = format!(
                    "\x1b]52;c;{}\x07",
                    base64::engine::general_purpose::STANDARD.encode(code)
                );
                if let Err(err) = execute!(std::io::stdout(), crossterm::style::Print(escape)) {
                    self.model
                        .apply_error(format!("failed to copy share code: {err}"));
                }
                true
            }
        }
    }

    /// Apply one key/mouse event to the model and run any resulting command;
    /// returns `false` when the TUI should quit.
    fn key(&mut self, key: KeyEvent) -> bool {
        match self.model.handle_key(key) {
            Some(cmd) => self.execute(cmd),
            None => true,
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) -> bool {
        match self.model.handle_mouse(&mouse) {
            Some(cmd) => self.execute(cmd),
            None => true,
        }
    }
}
