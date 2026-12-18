//! GUI-owned headless state layer.
//!
//! The state owns all screen state and transitions and performs no I/O, so
//! every flow is testable headlessly (SPEC C7). The front-end feeds it user
//! actions and executes the [`GuiCommand`]s the state returns.

use crate::flow::{Action, PlanOutcome, RunOutcome, RunRequest, SourceMode, TargetState};
use crate::lifecycle::CleanupReport;
pub use crate::progress::{ResultView, WorkPhase, WorkingState};
use crate::updater::UpdateEvent;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Main-menu entry. The GUI has no in-app help screen (SPEC C7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
    /// Deferred-cleanup screen.
    Cleanup,
    /// Leave the GUI.
    Quit,
}

impl MenuItem {
    /// Menu rows in display order.
    pub const ALL: [MenuItem; 4] = [
        MenuItem::Update,
        MenuItem::Install,
        MenuItem::Cleanup,
        MenuItem::Quit,
    ];

    /// The row label shown in the window.
    pub fn label(self) -> &'static str {
        match self {
            MenuItem::Update => "Update",
            MenuItem::Install => "Install",
            MenuItem::Cleanup => "Cleanup",
            MenuItem::Quit => "Quit",
        }
    }
}

/// Main-menu rows in display order.
pub const MENU_ITEMS: [MenuItem; 4] = MenuItem::ALL;

/// Screens of the GUI flow. One window: screens are pages within it and
/// confirmations are modal dialogs over the same window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiScreen {
    /// Main menu.
    Main,
    /// Source, target, and prefix setup form.
    Setup,
    /// Options page (checkboxes and peers).
    Options,
    /// Plan/run worker in progress.
    Working,
    /// Plan review with disk impact and deletion keep-selection.
    Plan,
    /// Final result of an update/install.
    Result,
    /// Completion prompt: clean temporary work data now or keep for later.
    CompletionPrompt,
    /// Error screen for a failed plan, run, or target check.
    Error,
    /// Deferred-cleanup screen.
    Cleanup,
}

/// Action chosen from the main menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiAction {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
}

/// Work the state asks the front-end to perform. The state itself never does
/// I/O.
#[derive(Debug, Clone, PartialEq)]
pub enum GuiCommand {
    /// Leave the GUI.
    Quit,
    /// Load the deferred-cleanup registry for the cleanup screen.
    LoadCleanup,
    /// Run the plan phase against the library core.
    Plan(RunRequest),
    /// Classify the install target directory before planning.
    TargetCheck {
        /// Target directory path from the form.
        target: PathBuf,
    },
    /// Run the update/install described by the request (after plan and
    /// deletion confirmation).
    Run(RunRequest),
    /// Remove the deferred-cleanup items now.
    CleanupNow,
    /// Delete the temporary work data of the finished run now.
    CleanWorkNow,
    /// Keep the temporary work data of the finished run for later cleanup.
    DeferWork,
}

/// Open confirmation modal dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiConfirm {
    /// Low-space mode is non-atomic; the user must acknowledge the risk.
    LowSpaceRisk,
    /// Install into a non-empty target directory.
    InstallReplace,
    /// Delete local files absent from the new archive.
    Deletion {
        /// Files still scheduled for deletion (not kept).
        count: usize,
    },
    /// Remove deferred-cleanup items.
    Cleanup {
        /// Number of registry items that will be removed.
        count: usize,
    },
}

/// GUI-owned options edited on the options page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiOptions {
    pub force_reinstall: bool,
    pub manifest: bool,
    pub delete_orphans: bool,
    pub low_space: bool,
    pub dht: bool,
    pub lsd: bool,
    pub peers_text: String,
}

impl Default for GuiOptions {
    fn default() -> Self {
        Self {
            force_reinstall: false,
            manifest: false,
            // C4: by default the deletion list is selected for deletion.
            delete_orphans: true,
            low_space: false,
            dht: false,
            lsd: false,
            peers_text: String::new(),
        }
    }
}

/// Review state of the plan screen.
#[derive(Debug, Clone)]
pub struct PlanView {
    pub outcome: PlanOutcome,
    /// Local files the user chose to keep (instead of deleting).
    pub keep: BTreeSet<PathBuf>,
}

/// State of the GUI flow.
#[derive(Debug, Clone)]
pub struct GuiState {
    screen: GuiScreen,
    action: Option<GuiAction>,
    menu_selection: usize,
    source_mode: SourceMode,
    source_text: String,
    target_text: String,
    prefix_text: String,
    options: GuiOptions,
    confirm: Option<GuiConfirm>,
    error: Option<String>,
    status: Option<String>,
    plan: Option<PlanView>,
    working: WorkingState,
    result: Option<ResultView>,
    cleanup: Vec<PathBuf>,
    /// Whether the settings enable the post-run completion prompt.
    completion_prompt: bool,
    /// Whether the current flow produced torrent work data.
    work_data: bool,
}

impl GuiState {
    pub fn new() -> Self {
        Self {
            screen: GuiScreen::Main,
            action: None,
            menu_selection: 0,
            source_mode: SourceMode::Archive,
            source_text: String::new(),
            target_text: String::new(),
            prefix_text: String::new(),
            options: GuiOptions::default(),
            confirm: None,
            error: None,
            status: None,
            plan: None,
            working: WorkingState::default(),
            result: None,
            cleanup: Vec::new(),
            completion_prompt: false,
            work_data: false,
        }
    }

    pub fn screen(&self) -> GuiScreen {
        self.screen
    }

    /// The action chosen from the main menu, if any.
    pub fn action(&self) -> Option<GuiAction> {
        self.action
    }

    pub fn menu_selection(&self) -> usize {
        self.menu_selection
    }

    /// Move the menu selection, wrapping at both ends.
    pub fn move_selection(&mut self, delta: isize) {
        let len = MENU_ITEMS.len() as isize;
        self.menu_selection = (self.menu_selection as isize + delta).rem_euclid(len) as usize;
    }

    /// Select a menu item by index; out-of-range indices are ignored.
    pub fn select(&mut self, index: usize) {
        if index < MENU_ITEMS.len() {
            self.menu_selection = index;
        }
    }

    /// Activate the selected menu item; returns the command to execute, if
    /// any.
    pub fn activate(&mut self) -> Option<GuiCommand> {
        match MENU_ITEMS[self.menu_selection] {
            MenuItem::Update => {
                self.action = Some(GuiAction::Update);
                self.reset_form();
                self.screen = GuiScreen::Setup;
                None
            }
            MenuItem::Install => {
                self.action = Some(GuiAction::Install);
                self.reset_form();
                self.screen = GuiScreen::Setup;
                None
            }
            MenuItem::Cleanup => {
                self.screen = GuiScreen::Cleanup;
                Some(GuiCommand::LoadCleanup)
            }
            MenuItem::Quit => Some(GuiCommand::Quit),
        }
    }

    pub fn source_mode(&self) -> SourceMode {
        self.source_mode
    }

    pub fn set_source_mode(&mut self, mode: SourceMode) {
        self.source_mode = mode;
    }

    pub fn source_text(&self) -> &str {
        &self.source_text
    }

    pub fn set_source_text(&mut self, text: impl Into<String>) {
        self.source_text = text.into();
        self.status = None;
    }

    pub fn target_text(&self) -> &str {
        &self.target_text
    }

    pub fn set_target_text(&mut self, text: impl Into<String>) {
        self.target_text = text.into();
        self.status = None;
    }

    pub fn prefix_text(&self) -> &str {
        &self.prefix_text
    }

    pub fn set_prefix_text(&mut self, text: impl Into<String>) {
        self.prefix_text = text.into();
    }

    /// Validation hint or completion status shown on the current page.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn options(&self) -> &GuiOptions {
        &self.options
    }

    pub fn options_mut(&mut self) -> &mut GuiOptions {
        &mut self.options
    }

    pub fn set_peers_text(&mut self, text: impl Into<String>) {
        self.options.peers_text = text.into();
    }

    /// Toggle low-space mode from the options page. Enabling it first opens
    /// the explicit non-atomic risk confirmation; disabling is immediate.
    pub fn request_low_space(&mut self, enabled: bool) {
        if enabled {
            if !self.options.low_space {
                self.confirm = Some(GuiConfirm::LowSpaceRisk);
            }
        } else {
            self.options.low_space = false;
        }
    }

    /// Open the options page from the setup form.
    pub fn open_options(&mut self) {
        self.screen = GuiScreen::Options;
    }

    /// The open confirmation modal, if any.
    pub fn confirm(&self) -> Option<GuiConfirm> {
        self.confirm
    }

    /// Answer the open confirmation modal; returns a command when confirming
    /// starts a phase.
    pub fn answer_confirm(&mut self, yes: bool) -> Option<GuiCommand> {
        match self.confirm.take()? {
            GuiConfirm::LowSpaceRisk => {
                if yes {
                    self.options.low_space = true;
                }
                None
            }
            GuiConfirm::InstallReplace => {
                if yes {
                    self.begin_plan()
                } else {
                    None
                }
            }
            GuiConfirm::Deletion { .. } => {
                if yes {
                    self.begin_run(true)
                } else {
                    None
                }
            }
            GuiConfirm::Cleanup { .. } => {
                if yes {
                    Some(GuiCommand::CleanupNow)
                } else {
                    None
                }
            }
        }
    }

    /// Leave the current screen one step back toward the main menu.
    pub fn back(&mut self) {
        match self.screen {
            GuiScreen::Setup => {
                self.screen = GuiScreen::Main;
                self.action = None;
                self.confirm = None;
            }
            GuiScreen::Options => {
                self.screen = GuiScreen::Setup;
                self.confirm = None;
            }
            GuiScreen::Plan => self.screen = GuiScreen::Options,
            GuiScreen::Error => {
                self.error = None;
                self.finish_flow();
            }
            GuiScreen::Cleanup => self.screen = GuiScreen::Main,
            GuiScreen::Main
            | GuiScreen::Working
            | GuiScreen::Result
            | GuiScreen::CompletionPrompt => {}
        }
    }

    /// Ask for a plan from the setup/options form; returns the command the
    /// front-end must execute.
    pub fn request_plan(&mut self) -> Option<GuiCommand> {
        if self.source_text.trim().is_empty() {
            self.status = Some("Source path is required".into());
            return None;
        }
        if self.target_text.trim().is_empty() {
            self.status = Some("Target directory is required".into());
            return None;
        }
        self.status = None;
        let req = self.build_run_request(false);
        if self.action == Some(GuiAction::Install) {
            Some(GuiCommand::TargetCheck { target: req.target })
        } else {
            self.begin_plan_with(req)
        }
    }

    /// Feed the result of checking an install target directory.
    pub fn apply_target_check(&mut self, state: TargetState) -> Option<GuiCommand> {
        match state {
            TargetState::Missing | TargetState::Empty => self.begin_plan(),
            TargetState::NonEmpty => {
                self.screen = GuiScreen::Options;
                self.confirm = Some(GuiConfirm::InstallReplace);
                None
            }
            TargetState::NotADirectory => {
                self.fail("Target path exists but is not a directory".into());
                None
            }
            TargetState::Error(message) => {
                self.fail(message);
                None
            }
        }
    }

    /// Feed the result of the plan phase.
    pub fn apply_plan_result(&mut self, result: Result<PlanOutcome, String>) {
        match result {
            Ok(outcome) => {
                self.plan = Some(PlanView {
                    outcome,
                    keep: BTreeSet::new(),
                });
                self.screen = GuiScreen::Plan;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Start the run phase, asking for deletion confirmation when local files
    /// are still scheduled for deletion.
    pub fn request_run(&mut self) -> Option<GuiCommand> {
        let pending = self.pending_deletions();
        if pending > 0 {
            self.confirm = Some(GuiConfirm::Deletion { count: pending });
            None
        } else {
            self.begin_run(false)
        }
    }

    fn pending_deletions(&self) -> usize {
        let Some(view) = &self.plan else {
            return 0;
        };
        let Some(plan) = view.outcome.plan() else {
            return 0;
        };
        plan.delete_files
            .iter()
            .filter(|file| !view.keep.contains(*file))
            .count()
    }

    fn begin_run(&mut self, confirm_delete: bool) -> Option<GuiCommand> {
        self.working.reset(WorkPhase::Running);
        self.screen = GuiScreen::Working;
        Some(GuiCommand::Run(self.build_run_request(confirm_delete)))
    }

    /// Feed one progress event from a plan/run worker to the working state.
    pub fn apply_event(&mut self, event: &UpdateEvent) {
        self.working.apply_event(event);
    }

    /// Feed the result of the run phase.
    pub fn apply_run_result(&mut self, result: Result<RunOutcome, String>) {
        match result {
            Ok(RunOutcome::Selective(report)) => {
                self.result = Some(crate::progress::selective_result_view(&report));
                self.screen = GuiScreen::Result;
            }
            Ok(RunOutcome::Reinstall(report)) => {
                self.result = Some(crate::progress::reinstall_result_view(&report));
                self.screen = GuiScreen::Result;
            }
            Err(message) => self.fail(message),
        }
    }

    pub fn working(&self) -> &WorkingState {
        &self.working
    }

    pub fn result(&self) -> Option<&ResultView> {
        self.result.as_ref()
    }

    /// Dismiss the result screen: offer the torrent work-data completion
    /// prompt when enabled, otherwise return to the main menu.
    pub fn dismiss_result(&mut self) {
        if self.completion_prompt && self.work_data {
            self.screen = GuiScreen::CompletionPrompt;
        } else {
            self.finish_flow();
        }
    }

    /// Enable/disable the post-run completion prompt (from settings).
    pub fn set_completion_prompt(&mut self, enabled: bool) {
        self.completion_prompt = enabled;
    }

    /// Ask to delete the finished run's work data now.
    pub fn request_clean_work(&mut self) -> Option<GuiCommand> {
        if self.screen == GuiScreen::CompletionPrompt {
            Some(GuiCommand::CleanWorkNow)
        } else {
            None
        }
    }

    /// Ask to keep the finished run's work data for later cleanup.
    pub fn request_defer_work(&mut self) -> Option<GuiCommand> {
        if self.screen == GuiScreen::CompletionPrompt {
            Some(GuiCommand::DeferWork)
        } else {
            None
        }
    }

    /// Report the outcome of cleaning/deferring the run's work data.
    pub fn apply_work_done(&mut self, status: String) {
        self.status = Some(status);
        self.finish_flow();
    }

    /// Report an asynchronous front-end failure as a plain display string on
    /// the error screen.
    pub fn apply_error(&mut self, message: String) {
        self.fail(message);
    }

    pub fn plan_view(&self) -> Option<&PlanView> {
        self.plan.as_ref()
    }

    /// Keep or restore the deletion row at `row` on the plan screen.
    pub fn toggle_keep(&mut self, row: usize) {
        let path = match self.plan.as_ref() {
            Some(view) => match view.outcome.plan() {
                Some(plan) => match plan.delete_files.get(row) {
                    Some(path) => path.clone(),
                    None => return,
                },
                None => return,
            },
            None => return,
        };
        if let Some(view) = &mut self.plan
            && !view.keep.remove(&path)
        {
            view.keep.insert(path);
        }
    }

    pub fn error_text(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Deferred-cleanup items loaded from the registry.
    pub fn cleanup_items(&self) -> &[PathBuf] {
        &self.cleanup
    }

    /// Feed the deferred-cleanup registry contents.
    pub fn apply_cleanup_list(&mut self, items: Vec<PathBuf>) {
        self.cleanup = items;
        self.status = None;
    }

    /// Ask to remove the deferred-cleanup items now; opens the confirmation
    /// dialog, or shows a hint when nothing is registered.
    pub fn request_cleanup(&mut self) -> Option<GuiCommand> {
        if self.cleanup.is_empty() {
            self.status = Some("No deferred cleanup data.".into());
            None
        } else {
            self.status = None;
            self.confirm = Some(GuiConfirm::Cleanup {
                count: self.cleanup.len(),
            });
            None
        }
    }

    /// Report the outcome of removing deferred-cleanup items.
    pub fn apply_cleanup_done(&mut self, report: CleanupReport) {
        self.cleanup.clear();
        self.status = Some(format!(
            "Cleaned {} bytes from {} deferred item(s).",
            report.bytes_freed,
            report.removed_items.len()
        ));
        self.screen = GuiScreen::Main;
        self.confirm = None;
    }

    fn finish_flow(&mut self) {
        self.plan = None;
        self.result = None;
        self.working.reset(WorkPhase::Planning);
        self.work_data = false;
        self.action = None;
        self.confirm = None;
        self.screen = GuiScreen::Main;
    }

    fn fail(&mut self, message: String) {
        self.error = Some(message);
        self.screen = GuiScreen::Error;
        self.confirm = None;
    }

    fn begin_plan(&mut self) -> Option<GuiCommand> {
        let req = self.build_run_request(false);
        self.begin_plan_with(req)
    }

    fn begin_plan_with(&mut self, req: RunRequest) -> Option<GuiCommand> {
        self.work_data = self.source_mode == SourceMode::Torrent;
        self.working.reset(WorkPhase::Planning);
        self.screen = GuiScreen::Working;
        Some(GuiCommand::Plan(req))
    }

    fn build_run_request(&self, confirm_delete: bool) -> RunRequest {
        let prefix = self.prefix_text.clone();
        RunRequest {
            action: match self.action {
                Some(GuiAction::Install) => Action::Install,
                _ => Action::Update,
            },
            source_mode: self.source_mode,
            source: self.source_text.clone(),
            target: PathBuf::from(&self.target_text),
            prefix: if prefix.is_empty() {
                None
            } else {
                Some(prefix)
            },
            force_reinstall: self.options.force_reinstall,
            manifest: self.options.manifest,
            delete_orphans: self.options.delete_orphans,
            low_space: self.options.low_space,
            confirm_delete,
            keep_files: self
                .plan
                .as_ref()
                .map(|view| view.keep.clone())
                .unwrap_or_default(),
            dht: self.options.dht,
            lsd: self.options.lsd,
            peers: self
                .options
                .peers_text
                .split_whitespace()
                .map(str::to_string)
                .collect(),
        }
    }

    fn reset_form(&mut self) {
        let action = self.action;
        let menu_selection = self.menu_selection;
        let screen = self.screen;
        // Persistent settings survive a per-flow form reset.
        let completion_prompt = self.completion_prompt;
        *self = Self {
            action,
            menu_selection,
            screen,
            completion_prompt,
            ..Self::new()
        };
    }
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}
