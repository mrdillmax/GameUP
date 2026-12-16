//! crossterm event loop for the TUI: terminal setup/teardown, worker threads,
//! and execution of the model's [`Command`]s against the library core.
//!
//! The model decides *what* should happen; this module does the I/O and feeds
//! results back. Plan/run workers run on threads and report through an `mpsc`
//! channel, so the UI stays responsive while planning or running.

use crate::diff::DeletionOptions;
use crate::disk::DiskBudgetOptions;
use crate::format::human;
use crate::lifecycle::{self, CleanupReport, DeferredCleanup, WorkDir};
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ToolConfig};
use crate::settings::AppSettings;
use crate::torrent::{self, TorrentConfig, TorrentReader, TorrentSourceSpec};
use crate::tui::model::{
    Command, Model, PlanOutcome, RunOutcome, RunRequest, Screen, SourceMode, TargetState,
};
use crate::tui::view;
use crate::updater::{self, Progress, SelectiveOptions, UpdateEvent, UpdateOutcome};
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
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

/// Default timeout for torrent metadata/piece waits (seconds), matching the
/// CLI default.
const TORRENT_TIMEOUT_SECS: u64 = 600;

/// Run a worker body, turning a panic into an error result. The event loop
/// only hears back through the channel, so a panicking plan/run worker would
/// otherwise leave the UI frozen on the Working screen (where Ctrl+C is
/// ignored by design).
fn guard_worker<T, F>(body: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => {
            let message = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic payload".to_string()
            };
            Err(format!("internal error: worker panicked: {message}"))
        }
    }
}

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
}

type TuiTerminal = Terminal<CrosstermBackend<std::io::Stdout>>;

/// Runs the interactive TUI: the bare `gameup` entry point (SPEC C6).
pub fn run() -> std::io::Result<()> {
    let mut guard = init_terminal()?;
    // Restoring happens in `TerminalGuard::drop`, which also covers panics.
    let result = event_loop(&mut guard.terminal);
    drop(guard);
    result
}

/// Raw mode + alternate screen + mouse capture; the guard restores them.
struct TerminalGuard {
    terminal: TuiTerminal,
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
        let _ = self.terminal.show_cursor();
    }
}

/// Leave the alternate screen, release mouse capture, and disable raw mode.
/// Safe after a partially completed setup: the terminal commands that were
/// never sent are harmless no-ops.
fn restore_terminal() {
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
    let _ = disable_raw_mode();
}

fn init_terminal() -> std::io::Result<TerminalGuard> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    let terminal = (|| -> std::io::Result<TuiTerminal> {
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        Terminal::new(CrosstermBackend::new(stdout))
    })();
    match terminal {
        Ok(terminal) => Ok(TerminalGuard { terminal }),
        Err(err) => {
            // Never leave the terminal in raw mode or on the alternate screen
            // after a failed setup.
            restore_terminal();
            Err(err)
        }
    }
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
}

fn event_loop(terminal: &mut TuiTerminal) -> std::io::Result<()> {
    let mut model = Model::new();
    let size = terminal.size()?;
    model.set_size(size.width, size.height);
    // Settings: the post-run completion prompt is opt-in.
    if let Ok(settings) = AppSettings::load_optional(&AppSettings::default_path()) {
        model.set_completion_prompt(settings.completion_prompt);
    }

    let (tx, rx) = channel::<WorkerMsg>();
    let mut app = App {
        model,
        tx,
        rx,
        work: None,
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

    /// A progress callback cloning every event into the loop's channel.
    fn progress(&self) -> Progress {
        let tx = self.tx.clone();
        Progress::new(move |event: &UpdateEvent| {
            let _ = tx.send(WorkerMsg::Event(event.clone()));
        })
    }

    fn spawn_plan(&mut self, req: &RunRequest) {
        // Torrent plans need a work directory as the torrent save dir; it
        // lives until the run's completion choice. Archive plans need none.
        if req.source_mode == SourceMode::Torrent {
            // Replace any stale work directory from an abandoned flow.
            drop(self.work.take());
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.model
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work_dir_path();
        let progress = self.progress();
        let tx = self.tx.clone();
        let req = req.clone();
        thread::spawn(move || {
            let result = guard_worker(|| plan_work(&req, save_dir.as_deref(), &progress));
            let _ = tx.send(WorkerMsg::Plan(result));
        });
    }

    fn spawn_run(&mut self, req: &RunRequest) {
        // The plan phase normally created the work directory; recreate it
        // defensively if the flow somehow reaches a run without one.
        if req.source_mode == SourceMode::Torrent && self.work.is_none() {
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.model
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work_dir_path();
        let progress = self.progress();
        let tx = self.tx.clone();
        let req = req.clone();
        thread::spawn(move || {
            let result = guard_worker(|| run_work(&req, save_dir.as_deref(), &progress));
            let _ = tx.send(WorkerMsg::Run(result));
        });
    }

    fn work_dir_path(&self) -> Option<PathBuf> {
        self.work.as_ref().map(|work| work.path().to_path_buf())
    }

    fn spawn_cleanup_list(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result =
                DeferredCleanup::load_optional(&lifecycle::deferred_cleanup_registry_path())
                    .map(|registry| registry.items().to_vec())
                    .map_err(|err| format!("cannot load the cleanup registry: {err}"));
            let _ = tx.send(WorkerMsg::CleanupList(result));
        });
    }

    fn spawn_cleanup_now(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = (|| -> Result<CleanupReport, String> {
                let path = lifecycle::deferred_cleanup_registry_path();
                let mut registry = DeferredCleanup::load_optional(&path)
                    .map_err(|err| format!("cannot load the cleanup registry: {err}"))?;
                let report = registry
                    .cleanup()
                    .map_err(|err| format!("cleanup failed: {err}"))?;
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => {
                        return Err(format!("cannot remove cleanup registry: {err}"));
                    }
                }
                Ok(report)
            })();
            let _ = tx.send(WorkerMsg::CleanupDone(result));
        });
    }

    fn spawn_clean_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.model
                .apply_error("no temporary work data to clean".into());
            return;
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = work
                .cleanup_now()
                .map(|bytes| format!("Cleaned temporary work data ({bytes} bytes)."))
                .map_err(|err| format!("failed to clean temporary work data: {err}"));
            let _ = tx.send(WorkerMsg::WorkDone(result));
        });
    }

    fn spawn_defer_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.model
                .apply_error("no temporary work data to defer".into());
            return;
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let path = work.path().to_path_buf();
                let registry_path = lifecycle::deferred_cleanup_registry_path();
                let mut registry = DeferredCleanup::load_optional(&registry_path)
                    .map_err(|err| format!("cannot load the cleanup registry: {err}"))?;
                registry.register(path.clone());
                registry
                    .save(&registry_path)
                    .map_err(|err| format!("cannot save the cleanup registry: {err}"))?;
                work.defer_cleanup();
                Ok("Temporary work data kept for later cleanup.".to_string())
            })()
            // On any failure the work guard is dropped and its directory is
            // removed with it; say so instead of leaving the user thinking
            // the data is still around.
            .map_err(|err| format!("{err} (the temporary work data was removed)"));
            let _ = tx.send(WorkerMsg::WorkDone(result));
        });
    }
}

/// Resolve the torrent source string like the CLI: magnet URIs pass through,
/// http(s) is rejected, anything else is read as a `.torrent` file.
pub fn torrent_spec(source: &str) -> Result<TorrentSourceSpec, String> {
    if source.starts_with("magnet:") {
        Ok(TorrentSourceSpec::Magnet(source.to_string()))
    } else if source.starts_with("http://") || source.starts_with("https://") {
        Err(
            "http(s) URLs are not fetched directly; use a .torrent file or a magnet URI"
                .to_string(),
        )
    } else {
        std::fs::read(source)
            .map(TorrentSourceSpec::Bytes)
            .map_err(|err| format!("cannot read torrent file '{source}': {err}"))
    }
}

/// Map a TUI run request onto the core selective-update options. The model
/// only sets `low_space` after the risk confirmation, so both disk flags
/// derive from it.
pub fn selective_options(req: &RunRequest) -> SelectiveOptions {
    SelectiveOptions {
        include_prefix: req.prefix.clone(),
        delete_orphans: req.delete_orphans,
        deletion: DeletionOptions {
            keep_files: req.keep_files.clone(),
            confirm_delete: req.confirm_delete,
        },
        use_manifest: req.manifest,
        disk: disk_options(req),
    }
}

/// Map a TUI run request onto the core reinstall options.
pub fn reinstall_options(req: &RunRequest) -> ReinstallOptions {
    ReinstallOptions {
        include_prefix: req.prefix.clone(),
        tools: ToolConfig::default(),
        deletion: DeletionOptions {
            keep_files: req.keep_files.clone(),
            confirm_delete: req.confirm_delete,
        },
        use_manifest: req.manifest,
        disk: disk_options(req),
    }
}

fn disk_options(req: &RunRequest) -> DiskBudgetOptions {
    DiskBudgetOptions {
        low_space_mode: req.low_space,
        confirm_low_space_risk: req.low_space,
        available_space_override: None,
    }
}

/// Classify the install target directory before planning.
pub fn check_target(path: &Path) -> TargetState {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => match std::fs::read_dir(path) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    TargetState::NonEmpty
                } else {
                    TargetState::Empty
                }
            }
            Err(err) => TargetState::Error(err.to_string()),
        },
        Ok(_) => TargetState::NotADirectory,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => TargetState::Missing,
        Err(err) => TargetState::Error(err.to_string()),
    }
}

fn torrent_config(req: &RunRequest, save_dir: &Path) -> Result<TorrentConfig, String> {
    Ok(TorrentConfig {
        save_dir: save_dir.to_path_buf(),
        listen_port: torrent::pick_free_port()
            .map_err(|err| format!("cannot pick a free local port: {err}"))?,
        initial_peers: req.peers.clone(),
        enable_dht: req.dht,
        enable_lsd: req.lsd,
        enable_upnp: false,
        timeout: Duration::from_secs(TORRENT_TIMEOUT_SECS),
    })
}

/// Identify the archive in a torrent by its file name, falling back to the
/// leading magic bytes for unknown names.
fn torrent_format(reader: &mut TorrentReader) -> std::io::Result<Option<ArchiveFormat>> {
    if let Some(format) = reinstall::format_from_name(&reader.file_name) {
        return Ok(Some(format));
    }
    let mut magic = [0u8; 6];
    let n = reader.read(&mut magic)?;
    reader.seek(SeekFrom::Start(0))?;
    Ok(reinstall::detect_format_magic(&magic[..n]))
}

/// The plan phase: exactly what `cmd_plan` does, reported as a `PlanOutcome`.
fn plan_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<PlanOutcome, String> {
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
    match req.source_mode {
        SourceMode::Archive => {
            let format = reinstall::detect_format(&source).map_err(|err| err.to_string())?;
            if format == ArchiveFormat::Zip && !req.force_reinstall {
                let result =
                    updater::plan_from_local_archive(&source, &req.target, &selective, progress)
                        .map_err(|err| err.to_string())?;
                Ok(PlanOutcome::Selective { plan: result.plan })
            } else {
                let plan = reinstall::plan_reinstall(&source, &req.target, &reinstall_options(req))
                    .map_err(|err| err.to_string())?;
                Ok(PlanOutcome::Reinstall {
                    plan: plan.plan,
                    format: plan.format.label().to_string(),
                    reason: plan.reason,
                })
            }
        }
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or("the torrent plan needs a work directory")?,
            )?;
            let mut reader = TorrentReader::open(spec, config).map_err(|err| err.to_string())?;
            let format = torrent_format(&mut reader).map_err(|err| err.to_string())?;
            if format == Some(ArchiveFormat::Zip) && !req.force_reinstall {
                let result =
                    updater::plan_from_open_torrent(reader, &req.target, &selective, progress)
                        .map_err(|err| err.to_string())?;
                Ok(PlanOutcome::Selective { plan: result.plan })
            } else {
                Ok(PlanOutcome::TorrentNonZip {
                    message: non_zip_message(format.as_ref(), req, reader.total_size),
                })
            }
        }
    }
}

/// The run phase: exactly what `cmd_update`/`cmd_install` do, reported as a
/// `RunOutcome`.
fn run_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<RunOutcome, String> {
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
    match req.source_mode {
        SourceMode::Archive => {
            let format = reinstall::detect_format(&source).map_err(|err| err.to_string())?;
            if format == ArchiveFormat::Zip && !req.force_reinstall {
                let report = updater::selective_update_from_archive(
                    &source,
                    &req.target,
                    &selective,
                    progress,
                )
                .map_err(|err| err.to_string())?;
                Ok(RunOutcome::Selective(report))
            } else {
                let report = reinstall::reinstall_archive(
                    &source,
                    &req.target,
                    &reinstall_options(req),
                    progress,
                )
                .map_err(|err| err.to_string())?;
                Ok(RunOutcome::Reinstall(report))
            }
        }
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or("the torrent run needs a work directory")?,
            )?;
            match updater::update_from_torrent_auto(
                spec,
                config,
                &req.target,
                &selective,
                &reinstall_options(req),
                req.force_reinstall,
                progress,
            )
            .map_err(|err| err.to_string())?
            {
                UpdateOutcome::Selective(report) => Ok(RunOutcome::Selective(report)),
                UpdateOutcome::Reinstall(report) => Ok(RunOutcome::Reinstall(report)),
            }
        }
    }
}

/// The notice shown when a torrent holds a non-ZIP archive: the same text
/// the CLI `plan` prints for the same case (including the disk-space line
/// when the target filesystem is known).
fn non_zip_message(format: Option<&ArchiveFormat>, req: &RunRequest, archive_size: u64) -> String {
    let label = format.map(|f| f.label()).unwrap_or("non-ZIP");
    let why = if req.force_reinstall {
        "--force-reinstall was requested"
    } else {
        "selective extraction is not possible"
    };
    let mut message = format!(
        "{label} archive in torrent: {why}, so `update` will download the full archive and \
         perform a clean reinstall (old target folder removed, archive fully unpacked). Showing \
         the exact change list requires the archive; run `gameup update` (or `gameup plan \
         --archive <path>` on a downloaded copy)."
    );
    if let Some(space) = crate::disk::disk_space_for_path(std::path::Path::new(&req.target)) {
        message.push_str(&format!(
            "\nDisk space: {} free of {} on target filesystem; full archive is {} (unpacked \
             size is checked during extraction).",
            human(space.available),
            human(space.total),
            human(archive_size)
        ));
    }
    message
}
#[cfg(test)]
mod tests {
    use super::guard_worker;

    #[test]
    fn guard_worker_passes_through_ok_and_err() {
        assert_eq!(guard_worker(|| Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            guard_worker(|| Err::<(), String>("boom".into())),
            Err("boom".into())
        );
    }

    #[test]
    fn guard_worker_turns_a_panic_into_an_error() {
        let result: Result<(), String> = guard_worker(|| panic!("worker exploded"));
        let Err(message) = result else {
            panic!("a panicking worker must not report success");
        };
        assert!(
            message.contains("worker exploded"),
            "the panic payload must reach the error screen: {message}"
        );
    }

    #[test]
    fn guard_worker_handles_string_payloads() {
        let result = guard_worker(|| -> Result<(), String> {
            std::panic::panic_any(String::from("owned payload"))
        });
        assert!(result.unwrap_err().contains("owned payload"));
    }
}
