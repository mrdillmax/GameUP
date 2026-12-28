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


mod flow;
mod plan;
mod setup;
mod share;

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
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}
