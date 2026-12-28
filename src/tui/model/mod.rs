//! UI-independent TUI state model.
//!
//! The model owns all screen state and transitions and performs no I/O: it
//! never touches a terminal, so every flow is testable headlessly (SPEC C6).
//! The front-end event loop feeds it crossterm events and core `UpdateEvent`s
//! and executes the [`Command`]s the model returns.
//!
//! Errors crossing the model boundary are plain display strings: the model
//! never raises errors itself, the front-end flattens core errors with
//! `ToString` before handing them over, and the model only shows them.

pub use crate::flow::{
    Action, PlanOutcome, RunOutcome, RunRequest, ShareRequest, ShareStatus, SourceMode, TargetState,
};
use crate::lifecycle::CleanupReport;
use crate::picker::{PickerMode, PickerState};
use crate::profile::Profile;
pub use crate::progress::{ResultView, WorkPhase, WorkingState};
use crate::share::{ShareEntry, ShareInfo};
use crate::updater::UpdateEvent;
use crate::verify::VerificationReport;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Screens of the TUI flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Main menu.
    Main,
    /// Source selection: local archive path or torrent file/magnet.
    Source,
    /// Saved profiles/library list.
    Profiles,
    /// Target directory input.
    Target,
    /// Optional archive prefix input.
    Prefix,
    /// Update/install options (toggles and peer input).
    Options,
    /// A plan or update worker is running.
    Working,
    /// Plan review: changes, deletion keep-selection, disk impact.
    Plan,
    /// Final result of an update/install.
    Result,
    /// Completion prompt: clean temporary work data now or keep for later.
    CompletionPrompt,
    /// Deferred-cleanup screen.
    Cleanup,
    /// Keybinding help.
    Help,
    /// Folder share: folder path input.
    ShareFolder,
    /// Folder share: exclusion tree (everything selected by default).
    ShareTree,
    /// Folder share: live share code, fingerprint, and seeding status.
    ShareStatus,
    /// Verification report with optional repair.
    VerifyResult,
    /// Error message.
    Error,
}

/// Confirmation dialogs; while one is open it intercepts every key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Low-space mode is non-atomic; the user must acknowledge the risk.
    LowSpaceRisk,
    /// Install over a non-empty target directory.
    InstallReplace,
    /// Delete local files absent from the new archive.
    Deletion { count: usize },
    /// Remove deferred-cleanup items.
    Cleanup { count: usize },
}

/// Work the model asks the front-end to perform. The model itself never does
/// I/O.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Leave the TUI.
    Quit,
    /// Load the deferred-cleanup registry for the cleanup screen.
    LoadCleanup,
    /// Load saved profiles for the profiles screen.
    LoadProfiles,
    /// Validate and load a saved profile, then open its form for `action`.
    ActivateProfile {
        profile: Box<Profile>,
        action: Action,
    },
    /// Plan the update/install described by the request.
    Plan(RunRequest),
    /// Check the install target directory before planning.
    TargetCheck { target: PathBuf },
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
    ListShare(PathBuf),
    /// Start seeding the chosen folder share.
    Share(ShareRequest),
    /// Stop seeding and release the share session.
    StopShare,
    /// Copy the one-line share code to the terminal clipboard (OSC 52).
    CopyShareCode(String),
    /// Check the installed target against the selected source.
    Verify(RunRequest),
    /// Repair affected files and verify again.
    RepairVerify(RunRequest),
}

/// Sections of the plan screen list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanSection {
    /// Changed/new files (informational).
    Changes,
    /// Local files absent from the archive (keep-selection applies).
    Deletions,
}

/// Review state of the plan screen.
#[derive(Debug, Clone)]
pub struct PlanView {
    pub outcome: PlanOutcome,
    pub scroll: usize,
    pub section: PlanSection,
    pub selection: usize,
}

/// Main-menu entries, in order.
pub const MENU_ITEMS: [&str; 8] = [
    "Update", "Install", "Verify", "Profiles", "Share", "Cleanup", "Help", "Quit",
];

/// Help-screen content: the single source of truth for the documented keys,
/// mouse controls, and confirmations (SPEC C6 requires them documented).
/// Keep in sync with the key/mouse handling in this module.
pub const HELP_LINES: &[&str] = &[
    "Keys (every action is reachable without the mouse)",
    "  Enter            activate / continue / start",
    "  Esc              back one step; closes dialogs; ignored during a run",
    "  q                quit from the menu; back from Help/Cleanup",
    "  Up/Down or j/k   move the selection (j/k: menu/options only)",
    "  Tab              source mode (Archive/Torrent/Share code); plan section",
    "  Space            toggle checkboxes; keep a deletion row; exclude a share entry",
    "  c                copy the one-line share code (Share status screen)",
    "  r / v            repair Verify results / verify the selected profile",
    "  PageUp/PageDown  scroll lists (mouse-wheel equivalent)",
    "  Left/Right/Home/End  move the text cursor; Backspace/Delete edits",
    "  Ctrl+O browse source/target/share folder; Ctrl+S selects the current folder",
    "  Picker: type to filter; Enter opens folders or picks files; Esc cancels",
    "  Backspace goes to the parent; Ctrl+H shows hidden entries",
    "Mouse: click rows, tabs, checkboxes, Browse, and buttons; double-click",
    "  opens a picker folder or chooses a file; click in input to place cursor",
    "  Wheel scrolls lists. Yes / No confirmation buttons are clickable.",
    "Confirmations: y / Y yes; n / N / Esc / Enter no (Enter is the safe 'no')",
    "  Low-space mode (non-atomic), install replacement, deletions, and cleanup",
    "  ask for confirmation first.",
    "  Results/errors close Enter/Esc/q; Verify: Enter/r repairs; Esc goes back.",
    "Notes: runs cannot be cancelled mid-flight; Ctrl+C quits only when idle.",
];

/// Default terminal size used until the event loop reports the real one.
const DEFAULT_SIZE: Rect = Rect::new(0, 0, 80, 24);

/// Mouse hit-test regions derived from the current terminal size. The view
/// renders from these same regions, so clicks and pixels never drift apart.
#[derive(Debug, Clone, Default)]
pub struct Regions {
    /// One row per main-menu item.
    pub menu: Vec<Rect>,
    /// Source-mode tabs: `[Archive, Torrent, Share code]`.
    pub source_tabs: [Rect; 3],
    /// The text input of the active form screen.
    pub input: Rect,
    /// Browse button beside the source/target/share-folder input.
    pub browse: Rect,
    /// One row per options row.
    pub option_rows: Vec<Rect>,
    /// One row per share-tree entry.
    pub share_rows: Vec<Rect>,
    /// One row per saved profile.
    pub profile_rows: Vec<Rect>,
    /// Changes list on the plan screen.
    pub plan_changes: Rect,
    /// Deletions list on the plan screen.
    pub plan_deletes: Rect,
    /// Primary button (Continue/Start/OK/Yes/Clean).
    pub primary: Rect,
    /// Secondary button (Back/Cancel/No).
    pub secondary: Rect,
    /// Yes button of the confirmation modal.
    pub confirm_yes: Rect,
    /// No button of the confirmation modal.
    pub confirm_no: Rect,
}

pub struct Model {
    screen: Screen,
    main_selection: usize,
    action: Option<Action>,
    source_mode: SourceMode,
    source: TextInput,
    target: TextInput,
    prefix: TextInput,
    options: OptionsState,
    options_selection: usize,
    peers_input: TextInput,
    download_limit_input: TextInput,
    upload_limit_input: TextInput,
    max_connections_input: TextInput,
    listen_port_input: TextInput,
    include_filters_input: TextInput,
    exclude_filters_input: TextInput,
    network_defaults: options::NetworkDefaults,
    confirm: Option<Confirm>,
    error: Option<String>,
    status: Option<String>,
    working: WorkingState,
    plan: Option<PlanView>,
    keep: BTreeSet<PathBuf>,
    cleanup: Vec<PathBuf>,
    result: Option<ResultView>,
    /// Whether the current/last run produced temporary work data (torrent
    /// downloads) that the completion prompt can clean now or defer.
    work_data: bool,
    completion_prompt: bool,
    /// Terminal size for layout hit-testing (resizes come from the event loop).
    size: Rect,
    /// Scroll offset of the help screen.
    help_scroll: usize,
    /// Sender folder-share flow state.
    share_folder: TextInput,
    share_entries: Vec<ShareEntry>,
    share_excluded: BTreeSet<PathBuf>,
    share_selection: usize,
    share_scroll: usize,
    share_info: Option<ShareInfo>,
    share_status: Option<ShareStatus>,
    verify_report: Option<VerificationReport>,
    verify_repaired: bool,
    /// Saved profiles loaded from the profile store.
    profiles: Vec<Profile>,
    profile_selection: usize,
    /// Active built-in file/folder picker overlay (SPEC C22).
    picker: Option<PickerState>,
}

use input::TextInput;
use options::NetworkDefaults;
pub use options::{OptionRow, OptionsState, option_text_column, peers_text_column};

mod flow;
mod forms;
mod input;
mod mouse;
mod options;
mod picker;
mod plan;
mod regions;
mod share;
mod verify;

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            screen: Screen::Main,
            main_selection: 0,
            action: None,
            source_mode: SourceMode::Archive,
            source: TextInput::new(),
            target: TextInput::new(),
            prefix: TextInput::new(),
            options: OptionsState {
                delete_orphans: true,
                ..Default::default()
            },
            options_selection: 0,
            peers_input: TextInput::new(),
            download_limit_input: TextInput::from_text("0"),
            upload_limit_input: TextInput::from_text("0"),
            max_connections_input: TextInput::from_text("0"),
            listen_port_input: TextInput::from_text("0"),
            include_filters_input: TextInput::new(),
            exclude_filters_input: TextInput::new(),
            network_defaults: NetworkDefaults::default(),
            confirm: None,
            error: None,
            status: None,
            working: WorkingState::default(),
            plan: None,
            keep: BTreeSet::new(),
            cleanup: Vec::new(),
            result: None,
            work_data: false,
            completion_prompt: false,
            size: DEFAULT_SIZE,
            help_scroll: 0,
            share_folder: TextInput::new(),
            share_entries: Vec::new(),
            share_excluded: BTreeSet::new(),
            share_selection: 0,
            share_scroll: 0,
            share_info: None,
            share_status: None,
            verify_report: None,
            verify_repaired: false,
            profiles: Vec::new(),
            profile_selection: 0,
            picker: None,
        }
    }

    /// Feed the terminal size (the event loop reports resizes); layout
    /// hit-testing derives from it.
    pub fn set_size(&mut self, width: u16, height: u16) {
        self.size = Rect::new(0, 0, width, height);
    }

    /// Scroll offset of the help screen (mouse wheel).
    pub fn help_scroll(&self) -> usize {
        self.help_scroll
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn main_selection(&self) -> usize {
        self.main_selection
    }

    pub fn action(&self) -> Option<Action> {
        self.action
    }

    pub fn source_mode(&self) -> SourceMode {
        self.source_mode
    }

    /// Saved profiles shown by the profiles screen.
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn profile_selection(&self) -> usize {
        self.profile_selection
    }

    /// Transient status hint (e.g. rejected empty input).
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn options(&self) -> &OptionsState {
        &self.options
    }

    pub fn options_selection(&self) -> usize {
        self.options_selection
    }

    /// Open confirmation dialog, if any (intercepts all keys while open).
    pub fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    pub fn working(&self) -> &WorkingState {
        &self.working
    }

    pub fn plan_view(&self) -> Option<&PlanView> {
        self.plan.as_ref()
    }

    pub fn result(&self) -> Option<&ResultView> {
        self.result.as_ref()
    }

    pub fn error_text(&self) -> Option<&str> {
        self.error.as_deref()
    }
}
