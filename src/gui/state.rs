//! GUI-owned headless state layer.
//!
//! The state owns all screen state and transitions and performs no I/O, so
//! every flow is testable headlessly (SPEC C7). The front-end feeds it user
//! actions and executes the [`GuiCommand`]s the state returns.

use crate::flow::{
    Action, PlanOutcome, RunOutcome, RunRequest, ShareRequest, ShareStatus, SourceMode, TargetState,
};
use crate::lifecycle::CleanupReport;
pub use crate::progress::{ResultView, WorkPhase, WorkingState};
use crate::profile::Profile;
use crate::share::{ShareEntry, ShareInfo};
use crate::updater::UpdateEvent;
use crate::verify::VerificationReport;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Main-menu entry. The GUI has no in-app help screen (SPEC C7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
    /// Verify an installed target and optionally repair affected files.
    Verify,
    /// Saved profiles/library list.
    Profiles,
    /// Share a folder with another person (copyable share code).
    Share,
    /// Deferred-cleanup screen.
    Cleanup,
    /// Leave the GUI.
    Quit,
}

impl MenuItem {
    /// Menu rows in display order.
    pub const ALL: [MenuItem; 7] = [
        MenuItem::Update,
        MenuItem::Install,
        MenuItem::Verify,
        MenuItem::Profiles,
        MenuItem::Share,
        MenuItem::Cleanup,
        MenuItem::Quit,
    ];

    /// The row label shown in the window.
    pub fn label(self) -> &'static str {
        match self {
            MenuItem::Update => "Update",
            MenuItem::Install => "Install",
            MenuItem::Verify => "Verify",
            MenuItem::Profiles => "Profiles",
            MenuItem::Share => "Share",
            MenuItem::Cleanup => "Cleanup",
            MenuItem::Quit => "Quit",
        }
    }
}

/// Main-menu rows in display order.
pub const MENU_ITEMS: [MenuItem; 7] = MenuItem::ALL;

/// Screens of the GUI flow. One window: screens are pages within it and
/// confirmations are modal dialogs over the same window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiScreen {
    /// Main menu.
    Main,
    /// Source, target, and prefix setup form.
    Setup,
    /// Saved profiles/library list.
    Profiles,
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
    /// Folder share: folder path input.
    Share,
    /// Folder share: exclusion tree (everything selected by default).
    ShareTree,
    /// Folder share: share code, fingerprint, and live seeding status.
    ShareStatus,
    /// Verification report with optional repair.
    VerifyResult,
}

/// Action chosen from the main menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiAction {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
    /// Verify an installed target and optionally repair affected files.
    Verify,
}

/// Work the state asks the front-end to perform. The state itself never does
/// I/O.
#[derive(Debug, Clone, PartialEq)]
pub enum GuiCommand {
    /// Leave the GUI.
    Quit,
    /// Load the deferred-cleanup registry for the cleanup screen.
    LoadCleanup,
    /// Load saved profiles for the profiles page.
    LoadProfiles,
    /// Validate and load a saved profile, then open its options page for
    /// `action`.
    ActivateProfile {
        profile: Box<Profile>,
        action: Action,
    },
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
    /// Scan a folder for the share exclusion tree.
    ListShareEntries { folder: PathBuf },
    /// Start seeding the chosen folder share.
    Share(ShareRequest),
    /// Stop seeding and release the share session.
    StopShare,
    /// Check the installed target against the selected source.
    Verify(RunRequest),
    /// Repair affected files and verify again.
    RepairVerify(RunRequest),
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
    pub history: bool,
    pub delete_orphans: bool,
    pub low_space: bool,
    pub dht: bool,
    pub lsd: bool,
    pub peers_text: String,
    /// Download limit in KiB/s (`0` = unlimited).
    pub download_limit_kib: u32,
    /// Upload limit in KiB/s (`0` = unlimited).
    pub upload_limit_kib: u32,
    /// Maximum peer connections (`0` = default).
    pub max_connections: u32,
    /// TCP listen port (`0` = auto).
    pub listen_port: u16,
    /// Opt-in include filter globs (whitespace-separated).
    pub include_filters_text: String,
    /// Opt-in exclude filter globs (whitespace-separated).
    pub exclude_filters_text: String,
}

impl Default for GuiOptions {
    fn default() -> Self {
        Self {
            force_reinstall: false,
            manifest: false,
            history: false,
            // C4: by default the deletion list is selected for deletion.
            delete_orphans: true,
            low_space: false,
            dht: false,
            lsd: false,
            peers_text: String::new(),
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_connections: 0,
            listen_port: 0,
            include_filters_text: String::new(),
            exclude_filters_text: String::new(),
        }
    }
}

/// Persisted network defaults restored across flow form resets.
#[derive(Debug, Clone, Copy, Default)]
struct NetworkDefaults {
    download_limit_kib: u32,
    upload_limit_kib: u32,
    max_connections: u32,
    listen_port: u16,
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
    /// Persisted network defaults for the options form.
    network_defaults: NetworkDefaults,
    /// Whether the current flow produced torrent work data.
    work_data: bool,
    /// Sender folder-share flow state.
    share_folder_text: String,
    share_entries: Vec<ShareEntry>,
    share_excluded: BTreeSet<PathBuf>,
    share_info: Option<ShareInfo>,
    share_status: Option<ShareStatus>,
    verify_report: Option<VerificationReport>,
    verify_repaired: bool,
    profiles: Vec<Profile>,
    profile_selection: usize,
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
            network_defaults: NetworkDefaults::default(),
            work_data: false,
            share_folder_text: String::new(),
            share_entries: Vec::new(),
            share_excluded: BTreeSet::new(),
            share_info: None,
            share_status: None,
            verify_report: None,
            verify_repaired: false,
            profiles: Vec::new(),
            profile_selection: 0,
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
            MenuItem::Verify => {
                self.action = Some(GuiAction::Verify);
                self.reset_form();
                self.screen = GuiScreen::Setup;
                None
            }
            MenuItem::Profiles => {
                self.action = None;
                self.profile_selection = 0;
                self.status = None;
                self.screen = GuiScreen::Profiles;
                Some(GuiCommand::LoadProfiles)
            }
            MenuItem::Share => {
                self.action = None;
                self.share_folder_text.clear();
                self.share_entries.clear();
                self.share_excluded.clear();
                self.share_info = None;
                self.share_status = None;
                self.status = None;
                self.screen = GuiScreen::Share;
                None
            }
            MenuItem::Cleanup => {
                self.screen = GuiScreen::Cleanup;
                Some(GuiCommand::LoadCleanup)
            }
            MenuItem::Quit => Some(GuiCommand::Quit),
        }
    }

    /// Saved profiles shown on the profiles page.
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn profile_selection(&self) -> usize {
        self.profile_selection
    }

    /// Move the profile selection, clamping at both ends.
    pub fn move_profile_selection(&mut self, delta: isize) {
        let len = self.profiles.len();
        if len == 0 {
            self.profile_selection = 0;
            return;
        }
        self.profile_selection = (self.profile_selection as isize + delta)
            .clamp(0, len as isize - 1) as usize;
    }

    /// Select a profile row by index; out-of-range indices are ignored.
    pub fn select_profile(&mut self, index: usize) {
        if index < self.profiles.len() {
            self.profile_selection = index;
        }
    }

    /// Ask to open the selected profile for `action`.
    pub fn activate_profile(&mut self, action: Action) -> Option<GuiCommand> {
        let Some(profile) = self.profiles.get(self.profile_selection).cloned() else {
            self.status = Some("No saved profiles.".into());
            return None;
        };
        Some(GuiCommand::ActivateProfile {
            profile: Box::new(profile),
            action,
        })
    }

    /// Feed the saved profiles loaded by the front-end.
    pub fn apply_profiles(&mut self, result: Result<Vec<Profile>, String>) {
        match result {
            Ok(profiles) => {
                self.profiles = profiles;
                self.profile_selection = 0;
                self.status = None;
                self.screen = GuiScreen::Profiles;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Load a profile's source, target, prefix, and options into the form and
    /// open the options page for `action`.
    pub fn apply_profile_loaded(&mut self, profile: &Profile, action: Action) {
        let action = match action {
            Action::Verify => GuiAction::Verify,
            _ => GuiAction::Update,
        };
        let opts = &profile.options;
        self.action = Some(action);
        self.source_mode = profile.source.mode();
        self.source_text = profile.source.text();
        self.target_text = profile.target_dir.to_string_lossy().into_owned();
        self.prefix_text = profile.prefix.clone().unwrap_or_default();
        self.options = GuiOptions {
            force_reinstall: opts.force_reinstall,
            manifest: opts.manifest,
            history: opts.history,
            delete_orphans: opts.delete_orphans,
            low_space: opts.low_space,
            dht: opts.dht,
            lsd: opts.lsd,
            peers_text: opts.peers.join(" "),
            download_limit_kib: opts.download_limit_kib,
            upload_limit_kib: opts.upload_limit_kib,
            max_connections: opts.max_connections,
            listen_port: opts.listen_port,
            include_filters_text: opts.include_filters.join(" "),
            exclude_filters_text: opts.exclude_filters.join(" "),
        };
        self.confirm = None;
        self.plan = None;
        self.result = None;
        self.verify_report = None;
        self.verify_repaired = false;
        self.status = Some(format!("Loaded profile '{}'.", profile.name));
        self.screen = GuiScreen::Options;
    }

    pub fn source_mode(&self) -> SourceMode {
        self.source_mode
    }

    pub fn set_source_mode(&mut self, mode: SourceMode) {
        self.source_mode = mode;
        if mode == SourceMode::ShareCode {
            self.options.include_filters_text.clear();
            self.options.exclude_filters_text.clear();
        }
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

    /// Load persisted network defaults into the options form.
    pub fn set_network_options(
        &mut self,
        download_limit_kib: u32,
        upload_limit_kib: u32,
        max_connections: u32,
        listen_port: u16,
    ) {
        self.network_defaults = NetworkDefaults {
            download_limit_kib,
            upload_limit_kib,
            max_connections,
            listen_port,
        };
        self.options.download_limit_kib = download_limit_kib;
        self.options.upload_limit_kib = upload_limit_kib;
        self.options.max_connections = max_connections;
        self.options.listen_port = listen_port;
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
            GuiScreen::Profiles => {
                self.screen = GuiScreen::Main;
                self.status = None;
            }
            GuiScreen::Options => {
                self.screen = GuiScreen::Setup;
                self.confirm = None;
            }
            GuiScreen::Plan => self.screen = GuiScreen::Options,
            GuiScreen::VerifyResult => self.finish_flow(),
            GuiScreen::Error => {
                self.error = None;
                self.finish_flow();
            }
            GuiScreen::Cleanup => self.screen = GuiScreen::Main,
            GuiScreen::Share => {
                self.screen = GuiScreen::Main;
                self.status = None;
            }
            GuiScreen::ShareTree => self.screen = GuiScreen::Share,
            GuiScreen::ShareStatus => {
                self.screen = GuiScreen::Main;
                self.share_info = None;
                self.share_status = None;
                self.status = None;
            }
            GuiScreen::Main
            | GuiScreen::Working
            | GuiScreen::Result
            | GuiScreen::CompletionPrompt => {}
        }
    }

    pub fn share_folder_text(&self) -> &str {
        &self.share_folder_text
    }

    pub fn set_share_folder_text(&mut self, text: impl Into<String>) {
        self.share_folder_text = text.into();
        self.status = None;
    }

    pub fn share_entries(&self) -> &[ShareEntry] {
        &self.share_entries
    }

    pub fn share_excluded(&self) -> &BTreeSet<PathBuf> {
        &self.share_excluded
    }

    pub fn is_share_excluded(&self, path: &str) -> bool {
        self.share_excluded.contains(std::path::Path::new(path))
    }

    /// Check or uncheck one share-tree entry (unchecked means excluded).
    pub fn set_share_excluded(&mut self, path: &str, excluded: bool) {
        let path = PathBuf::from(path);
        if excluded {
            self.share_excluded.insert(path);
        } else {
            self.share_excluded.remove(&path);
        }
    }

    pub fn share_info(&self) -> Option<&ShareInfo> {
        self.share_info.as_ref()
    }

    pub fn share_status(&self) -> Option<&ShareStatus> {
        self.share_status.as_ref()
    }

    /// Scan the typed folder for the share exclusion tree.
    pub fn request_share_list(&mut self) -> Option<GuiCommand> {
        let folder = self.share_folder_text.trim();
        if folder.is_empty() {
            self.status = Some("Folder path is required".into());
            return None;
        }
        self.status = Some("Listing folder...".into());
        Some(GuiCommand::ListShareEntries {
            folder: PathBuf::from(folder),
        })
    }

    /// Feed the folder scan for the share exclusion tree.
    pub fn apply_share_list(&mut self, result: Result<Vec<ShareEntry>, String>) {
        match result {
            Ok(entries) => {
                if entries.is_empty() {
                    self.fail("Folder has no files to share".into());
                    return;
                }
                self.share_entries = entries;
                self.share_excluded.clear();
                self.status = None;
                self.screen = GuiScreen::ShareTree;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Start sharing the folder with the selected exclusions.
    pub fn request_share(&mut self) -> Option<GuiCommand> {
        if self.share_entries.is_empty() {
            self.status = Some("Folder has no files to share".into());
            return None;
        }
        let defaults = self.network_defaults;
        let req = ShareRequest {
            folder: PathBuf::from(self.share_folder_text.trim()),
            excluded: self.share_excluded.clone(),
            port: if defaults.listen_port == 0 {
                6881
            } else {
                defaults.listen_port
            },
            download_limit: defaults.download_limit_kib.saturating_mul(1024),
            upload_limit: defaults.upload_limit_kib.saturating_mul(1024),
            max_connections: defaults.max_connections,
            ..ShareRequest::default()
        };
        self.share_info = None;
        self.share_status = None;
        self.status = Some("Preparing share...".into());
        self.screen = GuiScreen::ShareStatus;
        Some(GuiCommand::Share(req))
    }

    /// Stop sharing and return to the main menu.
    pub fn request_stop_share(&mut self) -> Option<GuiCommand> {
        if self.screen != GuiScreen::ShareStatus {
            return None;
        }
        self.screen = GuiScreen::Main;
        self.share_info = None;
        self.share_status = None;
        self.status = None;
        Some(GuiCommand::StopShare)
    }

    /// Feed the ready share identity (code/fingerprint) from the share worker.
    pub fn apply_share_ready(&mut self, info: ShareInfo) {
        self.share_info = Some(info);
        self.share_status = Some(ShareStatus::default());
        if self.screen == GuiScreen::ShareStatus {
            self.status = Some("Seeding - give the other person the share code.".into());
        }
    }

    /// Feed one periodic seeding status update.
    pub fn apply_share_status(&mut self, status: ShareStatus) {
        self.share_status = Some(status);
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
        view.outcome
            .delete_files()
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
            Ok(RunOutcome::Share(report)) => {
                self.result = Some(crate::progress::share_result_view(&report));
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

    /// Ask for a verification check from the setup form.
    pub fn request_verify(&mut self) -> Option<GuiCommand> {
        if self.source_text.trim().is_empty() {
            self.status = Some("Source path is required".into());
            return None;
        }
        if self.target_text.trim().is_empty() {
            self.status = Some("Target directory is required".into());
            return None;
        }
        self.status = None;
        self.verify_report = None;
        self.verify_repaired = false;
        self.working.reset(WorkPhase::Planning);
        self.screen = GuiScreen::Working;
        let req = self.build_run_request(false);
        Some(GuiCommand::Verify(req))
    }

    /// Feed the verify check result.
    pub fn apply_verify_result(&mut self, result: Result<VerificationReport, String>) {
        match result {
            Ok(report) => {
                self.verify_report = Some(report);
                self.verify_repaired = false;
                self.screen = GuiScreen::VerifyResult;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Feed the post-repair verification result.
    pub fn apply_verify_repair_result(&mut self, result: Result<VerificationReport, String>) {
        match result {
            Ok(report) => {
                self.verify_report = Some(report);
                self.verify_repaired = true;
                self.screen = GuiScreen::VerifyResult;
            }
            Err(message) => self.fail(message),
        }
    }

    pub fn verify_report(&self) -> Option<&VerificationReport> {
        self.verify_report.as_ref()
    }

    pub fn verify_repaired(&self) -> bool {
        self.verify_repaired
    }

    /// Whether the report has unresolved problems that repair can address.
    pub fn verify_can_repair(&self) -> bool {
        self.verify_report
            .as_ref()
            .is_some_and(|report| !report.is_clean())
    }

    /// Ask to repair detected problems and verify again.
    pub fn request_repair_verify(&mut self) -> Option<GuiCommand> {
        if !self.verify_can_repair() {
            return None;
        }
        self.working.reset(WorkPhase::Running);
        self.status = None;
        self.screen = GuiScreen::Working;
        Some(GuiCommand::RepairVerify(self.build_run_request(false)))
    }

    /// Dismiss the verify result and return to the main menu.
    pub fn dismiss_verify_result(&mut self) {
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
            Some(view) => match view.outcome.delete_files().get(row) {
                Some(path) => path.clone(),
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
        self.verify_report = None;
        self.verify_repaired = false;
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
        self.work_data = matches!(
            self.source_mode,
            SourceMode::Torrent | SourceMode::ShareCode
        );
        self.working.reset(WorkPhase::Planning);
        self.screen = GuiScreen::Working;
        Some(GuiCommand::Plan(req))
    }

    fn build_run_request(&self, confirm_delete: bool) -> RunRequest {
        let prefix = self.prefix_text.clone();
        RunRequest {
            action: match self.action {
                Some(GuiAction::Install) => Action::Install,
                Some(GuiAction::Verify) => Action::Verify,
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
            history: self.options.history,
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
            download_limit_kib: self.options.download_limit_kib,
            upload_limit_kib: self.options.upload_limit_kib,
            max_connections: self.options.max_connections,
            listen_port: self.options.listen_port,
            include_filters: self
                .options
                .include_filters_text
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            exclude_filters: self
                .options
                .exclude_filters_text
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            expected_sha256: None,
        }
    }

    fn reset_form(&mut self) {
        let action = self.action;
        let menu_selection = self.menu_selection;
        let screen = self.screen;
        // Persistent settings survive a per-flow form reset.
        let completion_prompt = self.completion_prompt;
        let network_defaults = self.network_defaults;
        *self = Self {
            action,
            menu_selection,
            screen,
            completion_prompt,
            network_defaults,
            ..Self::new()
        };
        self.options.download_limit_kib = network_defaults.download_limit_kib;
        self.options.upload_limit_kib = network_defaults.upload_limit_kib;
        self.options.max_connections = network_defaults.max_connections;
        self.options.listen_port = network_defaults.listen_port;
    }
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}
