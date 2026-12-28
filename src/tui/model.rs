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

/// Update/install options shown as toggle rows on the options screen.
#[derive(Debug, Clone, Default)]
pub struct OptionsState {
    pub force_reinstall: bool,
    pub manifest: bool,
    pub history: bool,
    pub delete_orphans: bool,
    pub low_space: bool,
    pub dht: bool,
    pub lsd: bool,
}

/// Option rows on the options screen, in display order. The peers row is a
/// text input; all others are checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionRow {
    ForceReinstall,
    Manifest,
    History,
    DeleteOrphans,
    LowSpace,
    Dht,
    Lsd,
    Peers,
    DownloadLimit,
    UploadLimit,
    MaxConnections,
    ListenPort,
    IncludeFilters,
    ExcludeFilters,
}

/// Rows shown in archive mode.
const OPTION_ROWS_ARCHIVE: [OptionRow; 7] = [
    OptionRow::ForceReinstall,
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::IncludeFilters,
    OptionRow::ExcludeFilters,
];

/// Rows shown in share-code mode (folder shares have no prefix/reinstall,
/// but still accept DHT/LSD/extra peers for VPN or internet shares).
const OPTION_ROWS_SHARE: [OptionRow; 11] = [
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::Dht,
    OptionRow::Lsd,
    OptionRow::Peers,
    OptionRow::DownloadLimit,
    OptionRow::UploadLimit,
    OptionRow::MaxConnections,
    OptionRow::ListenPort,
];

/// Rows shown in torrent mode (everything, including DHT/LSD/peers/network).
const OPTION_ROWS_TORRENT: [OptionRow; 14] = [
    OptionRow::ForceReinstall,
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::IncludeFilters,
    OptionRow::ExcludeFilters,
    OptionRow::Dht,
    OptionRow::Lsd,
    OptionRow::Peers,
    OptionRow::DownloadLimit,
    OptionRow::UploadLimit,
    OptionRow::MaxConnections,
    OptionRow::ListenPort,
];

impl OptionRow {
    /// Human-readable label shown on the options screen.
    pub fn label(self) -> &'static str {
        match self {
            OptionRow::ForceReinstall => "Force full reinstall",
            OptionRow::Manifest => "Record manifest (.gameup-manifest)",
            OptionRow::History => "Keep rollback history (opt-in)",
            OptionRow::DeleteOrphans => "Delete files missing from the archive",
            OptionRow::LowSpace => "Low-space mode (non-atomic)",
            OptionRow::Dht => "Enable DHT",
            OptionRow::Lsd => "Enable local peer discovery",
            OptionRow::Peers => "Peers (host:port, space-separated)",
            OptionRow::DownloadLimit => "Download limit (KiB/s, 0 = unlimited)",
            OptionRow::UploadLimit => "Upload limit (KiB/s, 0 = unlimited)",
            OptionRow::MaxConnections => "Max connections (0 = default)",
            OptionRow::ListenPort => "Listen port (0 = auto)",
            OptionRow::IncludeFilters => "Include filters (space-separated globs, opt-in)",
            OptionRow::ExcludeFilters => "Exclude filters (space-separated globs, opt-in)",
        }
    }

    /// Checkbox rows toggle with Space; text rows edit their input.
    pub fn is_checkbox(self) -> bool {
        matches!(
            self,
            OptionRow::ForceReinstall
                | OptionRow::Manifest
                | OptionRow::History
                | OptionRow::DeleteOrphans
                | OptionRow::LowSpace
                | OptionRow::Dht
                | OptionRow::Lsd
        )
    }

    /// Whether this row edits a text field.
    pub fn is_text(self) -> bool {
        !self.is_checkbox()
    }
}

/// Default network values loaded from persisted settings.
#[derive(Debug, Clone, Copy, Default)]
struct NetworkDefaults {
    download_limit_kib: u32,
    upload_limit_kib: u32,
    max_connections: u32,
    listen_port: u16,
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
    network_defaults: NetworkDefaults,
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

    /// Number of share-tree rows that fit on screen given the current size.
    fn share_visible_rows(&self) -> usize {
        self.size.height.saturating_sub(6) as usize
    }

    /// Largest valid scroll offset for the share exclusion tree.
    fn max_share_scroll(&self) -> usize {
        self.share_entries
            .len()
            .saturating_sub(self.share_visible_rows())
    }

    /// Mouse hit-test regions for the current screen and terminal size.
    pub fn regions(&self) -> Regions {
        let w = self.size.width;
        let h = self.size.height;
        let body_w = w.saturating_sub(4);
        let filtered = self
            .plan
            .as_ref()
            .and_then(|view| view.outcome.plan())
            .is_some_and(|plan| plan.filters.is_active());
        let has_sha256 = self
            .plan
            .as_ref()
            .and_then(|view| view.outcome.sha256())
            .is_some();
        let plan_top = 3u16 + if filtered { 2 } else { 0 } + if has_sha256 { 1 } else { 0 };
        let plan_h = h.saturating_sub(2).saturating_sub(plan_top);
        let plan_half = plan_h / 2;
        let mx = w.saturating_sub(40) / 2;
        let my = h.saturating_sub(7) / 2;
        Regions {
            menu: (0..MENU_ITEMS.len())
                .map(|i| Rect::new(2, 3 + i as u16, body_w, 1))
                .collect(),
            source_tabs: [
                Rect::new(2, 1, 12, 1),
                Rect::new(15, 1, 12, 1),
                Rect::new(28, 1, 12, 1),
            ],
            input: Rect::new(2, 3, body_w, 1),
            browse: Rect::new(w.saturating_sub(13), 3, 11, 1),
            option_rows: (0..self.option_rows().len() as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            share_rows: (0..self.share_visible_rows().min(self.share_entries.len()) as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            profile_rows: (0..self
                .profiles
                .len()
                .min(self.size.height.saturating_sub(5) as usize)
                as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            plan_changes: Rect::new(2, plan_top, body_w, plan_half),
            plan_deletes: Rect::new(2, plan_top + plan_half, body_w, plan_h - plan_half),
            primary: Rect::new(w.saturating_sub(12), h.saturating_sub(2), 10, 1),
            secondary: Rect::new(w.saturating_sub(24), h.saturating_sub(2), 10, 1),
            confirm_yes: Rect::new(mx + 6, my + 4, 12, 1),
            confirm_no: Rect::new(mx + 22, my + 4, 12, 1),
        }
    }

    /// Scroll offset of the help screen (mouse wheel).
    pub fn help_scroll(&self) -> usize {
        self.help_scroll
    }

    /// Cursor position of the text input the current screen edits, so the
    /// view can draw the caret. 0 when the screen has no active text input.
    pub fn text_cursor(&self) -> usize {
        match self.screen {
            Screen::Source => self.source.cursor,
            Screen::Target => self.target.cursor,
            Screen::Prefix => self.prefix.cursor,
            Screen::ShareFolder => self.share_folder.cursor,
            Screen::Options => {
                let rows = self.option_rows();
                rows.get(self.options_selection)
                    .and_then(|row| self.option_input(*row))
                    .map_or(0, |input| input.cursor)
            }
            _ => 0,
        }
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

    /// Feed the saved profiles loaded by the front-end.
    pub fn apply_profiles(&mut self, result: Result<Vec<Profile>, String>) {
        match result {
            Ok(profiles) => {
                self.profiles = profiles;
                self.profile_selection = 0;
                self.status = None;
                self.screen = Screen::Profiles;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Load one profile's source, target, prefix, and options into the form
    /// and open the options screen for `action`.
    pub fn apply_profile_loaded(&mut self, profile: &Profile, action: Action) {
        let action = if action == Action::Install {
            Action::Update
        } else {
            action
        };
        self.action = Some(action);
        self.source_mode = profile.source.mode();
        self.source = TextInput::from_text(&profile.source.text());
        self.target = TextInput::from_text(&profile.target_dir.to_string_lossy());
        self.prefix = TextInput::from_text(profile.prefix.as_deref().unwrap_or(""));
        let opts = &profile.options;
        self.options = OptionsState {
            force_reinstall: opts.force_reinstall,
            manifest: opts.manifest,
            history: opts.history,
            delete_orphans: opts.delete_orphans,
            low_space: opts.low_space,
            dht: opts.dht,
            lsd: opts.lsd,
        };
        self.options_selection = 0;
        self.peers_input = TextInput::from_text(&opts.peers.join(" "));
        self.download_limit_input = TextInput::from_text(&opts.download_limit_kib.to_string());
        self.upload_limit_input = TextInput::from_text(&opts.upload_limit_kib.to_string());
        self.max_connections_input = TextInput::from_text(&opts.max_connections.to_string());
        self.listen_port_input = TextInput::from_text(&opts.listen_port.to_string());
        self.include_filters_input = TextInput::from_text(&opts.include_filters.join(" "));
        self.exclude_filters_input = TextInput::from_text(&opts.exclude_filters.join(" "));
        self.plan = None;
        self.keep.clear();
        self.result = None;
        self.verify_report = None;
        self.verify_repaired = false;
        self.confirm = None;
        self.status = Some(format!("Loaded profile '{}'.", profile.name));
        self.screen = Screen::Options;
    }

    fn profiles_key(&mut self, key: KeyEvent) -> Option<Command> {
        let len = self.profiles.len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.status = None;
                self.screen = Screen::Main;
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.profile_selection = self.profile_selection.saturating_sub(1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.profile_selection = (self.profile_selection + 1).min(len - 1);
                }
                None
            }
            KeyCode::Enter => self.activate_profile(Action::Update),
            KeyCode::Char('v') | KeyCode::Char('V') => self.activate_profile(Action::Verify),
            _ => None,
        }
    }

    fn activate_profile(&mut self, action: Action) -> Option<Command> {
        let Some(profile) = self.profiles.get(self.profile_selection).cloned() else {
            self.status = Some("No saved profiles.".into());
            return None;
        };
        Some(Command::ActivateProfile {
            profile: Box::new(profile),
            action,
        })
    }

    pub fn source_text(&self) -> String {
        self.source.text()
    }

    pub fn target_text(&self) -> String {
        self.target.text()
    }

    pub fn prefix_text(&self) -> String {
        self.prefix.text()
    }

    pub fn share_folder_text(&self) -> String {
        self.share_folder.text()
    }

    pub fn share_entries(&self) -> &[ShareEntry] {
        &self.share_entries
    }

    /// Entries the user unchecked (excluded from the share).
    pub fn share_excluded(&self) -> &BTreeSet<PathBuf> {
        &self.share_excluded
    }

    pub fn share_selection(&self) -> usize {
        self.share_selection
    }

    pub fn share_scroll(&self) -> usize {
        self.share_scroll
    }

    pub fn share_info(&self) -> Option<&ShareInfo> {
        self.share_info.as_ref()
    }

    pub fn share_status(&self) -> Option<&ShareStatus> {
        self.share_status.as_ref()
    }

    pub fn verify_report(&self) -> Option<&VerificationReport> {
        self.verify_report.as_ref()
    }

    pub fn verify_repaired(&self) -> bool {
        self.verify_repaired
    }

    /// Entry path under the tree cursor, if any.
    pub fn share_selected_entry(&self) -> Option<&ShareEntry> {
        self.share_entries.get(self.share_selection)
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

    /// Local files the user chose to keep on the plan screen.
    pub fn keep_selection(&self) -> &BTreeSet<PathBuf> {
        &self.keep
    }

    /// Enable/disable the post-run completion prompt (from settings).
    pub fn set_completion_prompt(&mut self, enabled: bool) {
        self.completion_prompt = enabled;
    }

    /// Deferred-cleanup items loaded from the registry.
    pub fn cleanup_items(&self) -> &[PathBuf] {
        &self.cleanup
    }

    /// Feed the deferred-cleanup registry contents.
    pub fn apply_cleanup_list(&mut self, items: Vec<PathBuf>) {
        self.cleanup = items;
    }

    /// Report the outcome of removing deferred-cleanup items.
    pub fn apply_cleanup_done(&mut self, report: CleanupReport) {
        self.cleanup.clear();
        self.status = Some(format!(
            "Cleaned {} bytes from {} deferred item(s).",
            report.bytes_freed,
            report.removed_items.len()
        ));
        self.screen = Screen::Main;
    }

    /// Active file/folder picker overlay, if open.
    pub fn picker(&self) -> Option<&PickerState> {
        self.picker.as_ref()
    }

    /// Open the built-in file/folder picker for the current form screen.
    pub fn open_picker(&mut self) {
        let mode_and_hint = match self.screen {
            Screen::Source => match self.source_mode {
                SourceMode::Archive => Some((PickerMode::Archive, self.source.text())),
                SourceMode::Torrent => Some((PickerMode::Torrent, self.source.text())),
                SourceMode::ShareCode => None,
            },
            Screen::Target => Some((PickerMode::Directory, self.target.text())),
            Screen::ShareFolder => Some((PickerMode::Directory, self.share_folder.text())),
            _ => None,
        };
        if let Some((mode, hint)) = mode_and_hint {
            self.picker = Some(PickerState::open(mode, &hint));
            self.status = None;
        }
    }

    /// Apply a path picked from the built-in picker into the current screen.
    fn apply_picked_path(&mut self, path: PathBuf) {
        let text = path.to_string_lossy().into_owned();
        match self.screen {
            Screen::Source => self.source = TextInput::from_text(&text),
            Screen::Target => self.target = TextInput::from_text(&text),
            Screen::ShareFolder => self.share_folder = TextInput::from_text(&text),
            _ => {}
        }
        self.picker = None;
        self.status = None;
    }

    /// Visible row count inside the centered TUI picker overlay.
    pub fn picker_visible_rows(&self) -> usize {
        self.size.height.saturating_sub(11).max(3) as usize
    }

    fn picker_key(&mut self, key: KeyEvent) -> Option<Command> {
        let visible = self.picker_visible_rows();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let mut chosen = None;
        let mut close = false;
        if let Some(picker) = self.picker.as_mut() {
            match key.code {
                KeyCode::Esc => close = true,
                KeyCode::Up => {
                    picker.move_selection(-1);
                    picker.ensure_visible(visible);
                }
                KeyCode::Down => {
                    picker.move_selection(1);
                    picker.ensure_visible(visible);
                }
                KeyCode::PageUp => {
                    picker.move_selection(-8);
                    picker.ensure_visible(visible);
                }
                KeyCode::PageDown => {
                    picker.move_selection(8);
                    picker.ensure_visible(visible);
                }
                KeyCode::Enter => {
                    chosen = picker.activate_selected();
                    picker.ensure_visible(visible);
                }
                KeyCode::Char('s') if ctrl && picker.mode().is_directory() => {
                    chosen = Some(picker.select_current_dir());
                }
                KeyCode::Char('h') if ctrl => {
                    picker.toggle_hidden();
                }
                KeyCode::Backspace => {
                    if picker.filter().is_empty() {
                        picker.go_parent();
                    } else {
                        picker.pop_filter();
                    }
                    picker.ensure_visible(visible);
                }
                KeyCode::Char(ch) if !ctrl && !alt => {
                    picker.push_filter(ch);
                    picker.ensure_visible(visible);
                }
                _ => {}
            }
        }
        if let Some(path) = chosen {
            self.apply_picked_path(path);
        } else if close {
            self.picker = None;
        }
        None
    }

    /// Handle one keyboard event; returns a command for the front-end when
    /// the transition requires I/O or exiting.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Command> {
        if self.confirm.is_some() {
            return self.confirm_key(key);
        }
        if self.picker.is_some() {
            return self.picker_key(key);
        }
        match self.screen {
            Screen::Main => self.main_key(key),
            Screen::Source => self.source_key(key),
            Screen::Profiles => self.profiles_key(key),
            Screen::Target => self.target_key(key),
            Screen::Prefix => self.prefix_key(key),
            Screen::Options => self.options_key(key),
            Screen::Working => self.working_key(key),
            Screen::Plan => self.plan_key(key),
            Screen::Cleanup => self.cleanup_key(key),
            Screen::ShareFolder => self.share_folder_key(key),
            Screen::ShareTree => self.share_tree_key(key),
            Screen::ShareStatus => self.share_status_key(key),
            Screen::VerifyResult => self.verify_result_key(key),
            Screen::Result
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) =>
            {
                self.dismiss_result();
                None
            }
            Screen::CompletionPrompt => self.completion_prompt_key(key),
            Screen::Help => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.screen = Screen::Main;
                    None
                }
                KeyCode::PageDown => {
                    self.help_scroll += 1;
                    None
                }
                KeyCode::PageUp => {
                    self.help_scroll = self.help_scroll.saturating_sub(1);
                    None
                }
                _ => None,
            },
            Screen::Error
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) =>
            {
                self.error = None;
                self.finish_flow();
                None
            }
            _ => None,
        }
    }

    /// The run cannot be cancelled mid-flight; acknowledge the key with a
    /// hint instead of leaving the screen.
    fn working_key(&mut self, key: KeyEvent) -> Option<Command> {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
            self.status = Some("Operation in progress; please wait...".into());
        }
        None
    }

    fn plan_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Options;
                None
            }
            KeyCode::Tab => {
                if let Some(view) = &mut self.plan {
                    view.section = match view.section {
                        PlanSection::Changes => PlanSection::Deletions,
                        PlanSection::Deletions => PlanSection::Changes,
                    };
                    view.selection = 0;
                }
                None
            }
            KeyCode::Up => {
                if let Some(view) = &mut self.plan {
                    view.selection = view.selection.saturating_sub(1);
                }
                None
            }
            KeyCode::Down => {
                let len = match &self.plan {
                    Some(view) => match view.section {
                        PlanSection::Changes => view.outcome.change_count(),
                        PlanSection::Deletions => view.outcome.delete_count(),
                    },
                    None => 0,
                };
                if let Some(view) = &mut self.plan {
                    view.selection = (view.selection + 1).min(len.saturating_sub(1));
                }
                None
            }
            KeyCode::Char(' ') => {
                self.toggle_keep_selected();
                None
            }
            KeyCode::PageDown => {
                if let Some(view) = &mut self.plan {
                    view.scroll += 1;
                }
                None
            }
            KeyCode::PageUp => {
                if let Some(view) = &mut self.plan {
                    view.scroll = view.scroll.saturating_sub(1);
                }
                None
            }
            KeyCode::Enter => self.start_run_or_confirm_deletion(),
            _ => None,
        }
    }

    /// Keep/delete toggle for the deletion row under the cursor (Space key).
    fn toggle_keep_selected(&mut self) {
        let row = match &self.plan {
            Some(view) if view.section == PlanSection::Deletions => view.selection,
            _ => return,
        };
        self.toggle_keep_row(row);
    }

    /// Keep/delete toggle for one deletion row; shared by the Space key and
    /// mouse clicks on the deletions list.
    fn toggle_keep_row(&mut self, row: usize) {
        let Some(path) = self
            .plan
            .as_ref()
            .and_then(|view| view.outcome.delete_files().get(row))
        else {
            return;
        };
        if !self.keep.remove(path) {
            self.keep.insert(path.clone());
        }
    }

    fn start_run_or_confirm_deletion(&mut self) -> Option<Command> {
        let pending = self.pending_deletions();
        if pending > 0 {
            self.confirm = Some(Confirm::Deletion { count: pending });
            None
        } else {
            self.begin_run(false)
        }
    }

    /// Deletions not covered by the keep selection.
    fn pending_deletions(&self) -> usize {
        self.plan
            .as_ref()
            .map(|view| {
                view.outcome
                    .delete_files()
                    .iter()
                    .filter(|file| !self.keep.contains(*file))
                    .count()
            })
            .unwrap_or(0)
    }

    fn begin_run(&mut self, confirm_delete: bool) -> Option<Command> {
        self.working.reset(WorkPhase::Running);
        self.screen = Screen::Working;
        Some(Command::Run(self.build_run_request(confirm_delete)))
    }

    /// Enter/Esc on the Target or Prefix form, shared by key presses and by
    /// the Continue/Back button clicks.
    fn form_key(&mut self, key: KeyEvent) -> Option<Command> {
        if self.screen == Screen::Target {
            self.target_key(key)
        } else {
            self.prefix_key(key)
        }
    }

    fn completion_prompt_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => Some(Command::CleanWorkNow),
            // Enter is the safe "no", like in the confirmation dialogs.
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Enter => {
                Some(Command::DeferWork)
            }
            _ => None,
        }
    }

    fn cleanup_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.screen = Screen::Main;
                None
            }
            KeyCode::Enter => self.cleanup_confirm(),
            _ => None,
        }
    }

    /// Enter on the cleanup screen: confirm removal or hint about an empty
    /// registry; shared by the Enter key and the primary mouse button.
    fn cleanup_confirm(&mut self) -> Option<Command> {
        if self.cleanup.is_empty() {
            self.status = Some("No deferred cleanup data.".into());
            None
        } else {
            let count = self.cleanup.len();
            self.confirm = Some(Confirm::Cleanup { count });
            None
        }
    }

    fn dismiss_result(&mut self) {
        self.result = None;
        if self.completion_prompt && self.work_data {
            self.screen = Screen::CompletionPrompt;
        } else {
            self.finish_flow();
        }
    }

    fn finish_flow(&mut self) {
        self.plan = None;
        self.keep.clear();
        self.verify_report = None;
        self.verify_repaired = false;
        self.working.reset(WorkPhase::Planning);
        self.work_data = false;
        self.screen = Screen::Main;
    }

    /// Report the outcome of cleaning/deferring the run's work data.
    pub fn apply_work_done(&mut self, status: String) {
        self.status = Some(status);
        self.finish_flow();
    }

    fn confirm_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.resolve_confirm(true),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Enter => {
                self.resolve_confirm(false)
            }
            _ => None,
        }
    }

    /// Apply the user's answer to the open dialog. `yes` enables the
    /// confirmed action; anything else cancels it.
    fn resolve_confirm(&mut self, yes: bool) -> Option<Command> {
        match self.confirm.take()? {
            Confirm::LowSpaceRisk => {
                if yes {
                    self.options.low_space = true;
                }
                None
            }
            Confirm::InstallReplace => {
                if yes {
                    self.begin_plan()
                } else {
                    None
                }
            }
            Confirm::Deletion { .. } => {
                if yes {
                    self.working.reset(WorkPhase::Running);
                    self.screen = Screen::Working;
                    Some(Command::Run(self.build_run_request(true)))
                } else {
                    None
                }
            }
            Confirm::Cleanup { .. } => {
                if yes {
                    Some(Command::CleanupNow)
                } else {
                    None
                }
            }
        }
    }

    /// Feed the result of an install target-directory check.
    pub fn apply_target_check(&mut self, state: TargetState) -> Option<Command> {
        match state {
            TargetState::Missing | TargetState::Empty => self.begin_plan(),
            TargetState::NonEmpty => {
                self.confirm = Some(Confirm::InstallReplace);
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

    fn begin_plan(&mut self) -> Option<Command> {
        self.working.reset(WorkPhase::Planning);
        self.screen = Screen::Working;
        Some(Command::Plan(self.build_run_request(false)))
    }

    /// Apply one progress event from a plan/run worker to the working state.
    pub fn apply_event(&mut self, event: &UpdateEvent) {
        self.working.apply_event(event);
    }

    /// Feed the result of the plan phase.
    pub fn apply_plan_result(&mut self, result: Result<PlanOutcome, String>) {
        match result {
            Ok(outcome) => {
                self.plan = Some(PlanView {
                    outcome,
                    scroll: 0,
                    section: PlanSection::Changes,
                    selection: 0,
                });
                self.keep.clear();
                self.screen = Screen::Plan;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Feed the result of the verify check phase.
    pub fn apply_verify_result(&mut self, result: Result<VerificationReport, String>) {
        match result {
            Ok(report) => {
                self.verify_report = Some(report);
                self.verify_repaired = false;
                self.screen = Screen::VerifyResult;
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
                self.screen = Screen::VerifyResult;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Whether the current verification report has unresolved problems.
    pub fn verify_can_repair(&self) -> bool {
        self.verify_report
            .as_ref()
            .is_some_and(|report| !report.is_clean())
    }

    fn begin_verify(&mut self) -> Option<Command> {
        self.working.reset(WorkPhase::Planning);
        self.verify_report = None;
        self.verify_repaired = false;
        self.status = None;
        self.screen = Screen::Working;
        Some(Command::Verify(self.build_run_request(false)))
    }

    /// Enter on the verify report starts repair when needed; Esc/Enter on a
    /// clean (or repaired) report returns to the menu.
    fn verify_result_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Char('r') | KeyCode::Enter if self.verify_can_repair() => {
                self.working.reset(WorkPhase::Running);
                self.status = None;
                self.screen = Screen::Working;
                Some(Command::RepairVerify(self.build_run_request(false)))
            }
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('r') => {
                self.finish_flow();
                None
            }
            _ => None,
        }
    }

    /// Report an asynchronous front-end failure (e.g. a corrupt cleanup
    /// registry) as a plain display string on the error screen.
    pub fn apply_error(&mut self, message: String) {
        self.fail(message);
    }

    /// Feed the result of the run phase.
    pub fn apply_run_result(&mut self, result: Result<RunOutcome, String>) {
        match result {
            Ok(RunOutcome::Selective(report)) => {
                self.result = Some(crate::progress::selective_result_view(&report));
                self.screen = Screen::Result;
            }
            Ok(RunOutcome::Reinstall(report)) => {
                self.result = Some(crate::progress::reinstall_result_view(&report));
                self.screen = Screen::Result;
            }
            Ok(RunOutcome::Share(report)) => {
                self.result = Some(crate::progress::share_result_view(&report));
                self.screen = Screen::Result;
            }
            Err(message) => self.fail(message),
        }
    }

    fn fail(&mut self, message: String) {
        self.error = Some(message);
        self.screen = Screen::Error;
        self.confirm = None;
    }

    /// Handle one mouse event (hit regions come from the shared layout).
    /// A click is a left-button press; the wheel scrolls lists.
    pub fn handle_mouse(&mut self, mouse: &MouseEvent) -> Option<Command> {
        let clicked = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        let at = Position {
            x: mouse.column,
            y: mouse.row,
        };
        let regions = self.regions();
        if self.confirm.is_some() {
            // The open modal intercepts every click: its Yes/No buttons
            // answer the dialog, anything else is ignored.
            if clicked && regions.confirm_yes.contains(at) {
                return self.resolve_confirm(true);
            }
            if clicked && regions.confirm_no.contains(at) {
                return self.resolve_confirm(false);
            }
            return None;
        }
        let picker_visible = self.picker_visible_rows();
        if let Some(picker) = self.picker.as_mut() {
            let visible = picker_visible;
            let modal_w = self.size.width.saturating_sub(6).min(76);
            let modal_h = self.size.height.saturating_sub(4).min(20);
            let mx = self.size.width.saturating_sub(modal_w) / 2;
            let my = self.size.height.saturating_sub(modal_h) / 2;
            let list_top = my + 4;
            let list_bottom = my + modal_h.saturating_sub(3);
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    picker.move_selection(-1);
                    picker.ensure_visible(visible);
                }
                MouseEventKind::ScrollDown => {
                    picker.move_selection(1);
                    picker.ensure_visible(visible);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if at.y >= list_top
                        && at.y < list_bottom
                        && at.x > mx
                        && at.x < mx + modal_w.saturating_sub(1)
                    {
                        let idx = picker.scroll() + (at.y - list_top) as usize;
                        if idx < picker.entries().len() {
                            let same = idx == picker.selected();
                            picker.select_index(idx);
                            if same && let Some(path) = picker.activate_selected() {
                                self.apply_picked_path(path);
                            }
                        }
                    } else if at.y == my + modal_h.saturating_sub(2) {
                        let btn_right = mx + modal_w.saturating_sub(2);
                        let cancel_rect = Rect::new(btn_right.saturating_sub(10), at.y, 10, 1);
                        let select_rect = Rect::new(btn_right.saturating_sub(24), at.y, 12, 1);
                        if cancel_rect.contains(at) {
                            self.picker = None;
                        } else if picker.mode().is_directory() && select_rect.contains(at) {
                            let path = picker.select_current_dir();
                            self.apply_picked_path(path);
                        }
                    }
                }
                _ => {}
            }
            return None;
        }
        match self.screen {
            Screen::Main if clicked => {
                if let Some(item) = regions.menu.iter().position(|r| r.contains(at)) {
                    self.main_selection = item;
                    return self.activate_main();
                }
                None
            }
            Screen::Source => {
                if clicked {
                    if regions.source_tabs[0].contains(at) {
                        self.switch_source_mode(SourceMode::Archive);
                    } else if regions.source_tabs[1].contains(at) {
                        self.switch_source_mode(SourceMode::Torrent);
                    } else if regions.source_tabs[2].contains(at) {
                        self.switch_source_mode(SourceMode::ShareCode);
                    } else if regions.browse.contains(at)
                        && self.source_mode != SourceMode::ShareCode
                    {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        click_cursor(&mut self.source, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.source_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.source_key(esc_key());
                    }
                }
                None
            }
            Screen::Target | Screen::Prefix => {
                if clicked {
                    if self.screen == Screen::Target && regions.browse.contains(at) {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        let input = if self.screen == Screen::Target {
                            &mut self.target
                        } else {
                            &mut self.prefix
                        };
                        click_cursor(input, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.form_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.form_key(esc_key());
                    }
                }
                None
            }
            Screen::Profiles => {
                if clicked {
                    if let Some(row) = regions.profile_rows.iter().position(|r| r.contains(at)) {
                        self.profile_selection = row;
                        return self.activate_profile(Action::Update);
                    } else if regions.secondary.contains(at) {
                        self.profiles_key(esc_key());
                    }
                }
                None
            }
            Screen::Options => {
                if clicked {
                    if let Some(row) = regions.option_rows.iter().position(|r| r.contains(at)) {
                        self.options_selection = row;
                        // Region rows and option rows are built from the same
                        // list, so the index is always valid.
                        let option = self.option_rows()[row];
                        if option.is_checkbox() {
                            self.toggle_option(option);
                        } else if let Some(input) = self.option_input_mut(option) {
                            // The text starts after the selection prefix and
                            // the row label.
                            click_cursor(
                                input,
                                &regions.option_rows[row],
                                mouse
                                    .column
                                    .saturating_sub(option_text_column(option) as u16),
                            );
                        }
                    } else if regions.primary.contains(at) {
                        return self.start_plan_or_check();
                    } else if regions.secondary.contains(at) {
                        return self.options_key(esc_key());
                    }
                }
                None
            }
            Screen::ShareFolder => {
                if clicked {
                    if regions.browse.contains(at) {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        click_cursor(&mut self.share_folder, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.share_folder_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.share_folder_key(esc_key());
                    }
                }
                None
            }
            Screen::ShareTree => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    self.share_scroll = (self.share_scroll + 1).min(self.max_share_scroll());
                    None
                }
                MouseEventKind::ScrollUp => {
                    self.share_scroll = self.share_scroll.saturating_sub(1);
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(row) = regions.share_rows.iter().position(|r| r.contains(at)) {
                        let index = self.share_scroll + row;
                        if index < self.share_entries.len() {
                            self.share_selection = index;
                            self.toggle_share_entry(index);
                        }
                        None
                    } else if regions.primary.contains(at) {
                        self.share_tree_key(enter_key())
                    } else if regions.secondary.contains(at) {
                        self.share_tree_key(esc_key())
                    } else {
                        None
                    }
                }
                _ => None,
            },
            Screen::ShareStatus => {
                if clicked && regions.secondary.contains(at) {
                    return self.share_status_key(esc_key());
                }
                None
            }
            Screen::Plan => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    if let Some(view) = &mut self.plan {
                        view.scroll += 1;
                    }
                    None
                }
                MouseEventKind::ScrollUp => {
                    if let Some(view) = &mut self.plan {
                        view.scroll = view.scroll.saturating_sub(1);
                    }
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if regions.plan_changes.contains(at) {
                        // The first row of the region is the section header.
                        if mouse.row > regions.plan_changes.y {
                            let row = self.plan_click_row(
                                regions.plan_changes,
                                mouse.row,
                                PlanSection::Changes,
                            );
                            if let Some(view) = &mut self.plan {
                                view.section = PlanSection::Changes;
                                view.selection = row;
                            }
                        }
                        None
                    } else if regions.plan_deletes.contains(at) {
                        if mouse.row > regions.plan_deletes.y {
                            let row = self.plan_click_row(
                                regions.plan_deletes,
                                mouse.row,
                                PlanSection::Deletions,
                            );
                            if let Some(view) = &mut self.plan {
                                view.section = PlanSection::Deletions;
                                view.selection = row;
                            }
                            self.toggle_keep_row(row);
                        }
                        None
                    } else if regions.primary.contains(at) {
                        self.start_run_or_confirm_deletion()
                    } else if regions.secondary.contains(at) {
                        self.screen = Screen::Options;
                        None
                    } else {
                        None
                    }
                }
                _ => None,
            },
            Screen::VerifyResult => {
                if clicked && regions.primary.contains(at) {
                    self.verify_result_key(enter_key())
                } else if clicked && regions.secondary.contains(at) {
                    self.verify_result_key(esc_key())
                } else {
                    None
                }
            }
            Screen::Result => {
                if clicked && regions.primary.contains(at) {
                    self.dismiss_result();
                }
                None
            }
            Screen::CompletionPrompt => {
                if clicked && regions.primary.contains(at) {
                    Some(Command::CleanWorkNow)
                } else if clicked && regions.secondary.contains(at) {
                    Some(Command::DeferWork)
                } else {
                    None
                }
            }
            Screen::Cleanup => {
                if clicked && regions.primary.contains(at) {
                    self.cleanup_confirm()
                } else if clicked && regions.secondary.contains(at) {
                    self.screen = Screen::Main;
                    None
                } else {
                    None
                }
            }
            Screen::Help => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    self.help_scroll += 1;
                    None
                }
                MouseEventKind::ScrollUp => {
                    self.help_scroll = self.help_scroll.saturating_sub(1);
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if regions.secondary.contains(at) {
                        self.screen = Screen::Main;
                    }
                    None
                }
                _ => None,
            },
            Screen::Error => {
                if clicked && regions.primary.contains(at) {
                    self.error = None;
                    self.finish_flow();
                }
                None
            }
            _ => None,
        }
    }

    /// Plan-list row under a click at `row`, offset by the current scroll and
    /// clamped to the section length. The region's first row is the section
    /// header, so data rows start one row below `rect.y` (callers guard
    /// against header clicks).
    fn plan_click_row(&self, rect: Rect, row: u16, section: PlanSection) -> usize {
        let (scroll, count) = self
            .plan
            .as_ref()
            .map(|view| {
                (
                    view.scroll,
                    match section {
                        PlanSection::Changes => view.outcome.change_count(),
                        PlanSection::Deletions => view.outcome.delete_count(),
                    },
                )
            })
            .unwrap_or((0, 0));
        (scroll + row.saturating_sub(rect.y + 1) as usize).min(count.saturating_sub(1))
    }

    /// Enter/Esc on the share folder form; shared by keys and button clicks.
    fn share_folder_key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.open_picker();
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Main;
                self.status = None;
                None
            }
            KeyCode::Enter => {
                let folder = self.share_folder.text();
                if folder.trim().is_empty() {
                    self.status = Some("Folder path is required".into());
                    return None;
                }
                self.status = Some("Listing folder...".into());
                Some(Command::ListShare(PathBuf::from(folder.trim())))
            }
            _ => {
                self.status = None;
                apply_text_key(&mut self.share_folder, key);
                None
            }
        }
    }

    fn share_tree_key(&mut self, key: KeyEvent) -> Option<Command> {
        let len = self.share_entries.len();
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::ShareFolder;
                self.status = None;
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.share_selection = self.share_selection.saturating_sub(1);
                self.scroll_share_to_selection();
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.share_selection = (self.share_selection + 1).min(len - 1);
                }
                self.scroll_share_to_selection();
                None
            }
            KeyCode::Char(' ') => {
                let row = self.share_selection;
                self.toggle_share_entry(row);
                None
            }
            KeyCode::PageDown => {
                self.share_scroll = (self.share_scroll + 1).min(self.max_share_scroll());
                None
            }
            KeyCode::PageUp => {
                self.share_scroll = self.share_scroll.saturating_sub(1);
                None
            }
            KeyCode::Enter => {
                if len == 0 {
                    self.status = Some("Folder has no files to share".into());
                    return None;
                }
                let defaults = self.network_defaults;
                let req = ShareRequest {
                    folder: PathBuf::from(self.share_folder.text().trim()),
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
                self.screen = Screen::ShareStatus;
                self.status = Some("Preparing share...".into());
                Some(Command::Share(req))
            }
            _ => None,
        }
    }

    /// Keep the selected share-tree entry inside the visible rows.
    fn scroll_share_to_selection(&mut self) {
        let visible = self.share_visible_rows();
        if visible == 0 {
            return;
        }
        if self.share_selection < self.share_scroll {
            self.share_scroll = self.share_selection;
        } else if self.share_selection >= self.share_scroll + visible {
            self.share_scroll = self.share_selection + 1 - visible;
        }
        self.share_scroll = self.share_scroll.min(self.max_share_scroll());
    }

    /// Toggle one share-tree entry; excluding a directory excludes its whole
    /// subtree because the torrent walk skips excluded directories.
    fn toggle_share_entry(&mut self, row: usize) {
        let Some(entry) = self.share_entries.get(row) else {
            return;
        };
        let path = PathBuf::from(&entry.path);
        if !self.share_excluded.remove(&path) {
            self.share_excluded.insert(path);
        }
    }

    fn share_status_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.status = None;
                self.screen = Screen::Main;
                Some(Command::StopShare)
            }
            KeyCode::Char('c') => {
                if let Some(info) = &self.share_info {
                    self.status = Some("Share code copied (OSC 52).".into());
                    Some(Command::CopyShareCode(info.code.clone()))
                } else {
                    self.status = Some("Share is not ready yet".into());
                    None
                }
            }
            _ => None,
        }
    }

    /// Feed the folder scan for the share exclusion tree.
    pub fn apply_share_entries(&mut self, result: Result<Vec<ShareEntry>, String>) {
        match result {
            Ok(entries) => {
                if entries.is_empty() {
                    self.fail("Folder has no files to share".into());
                    return;
                }
                self.share_entries = entries;
                self.share_excluded.clear();
                self.share_selection = 0;
                self.share_scroll = 0;
                self.status = None;
                self.screen = Screen::ShareTree;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Feed the ready share identity (code/fingerprint) from the share worker.
    pub fn apply_share_ready(&mut self, info: ShareInfo) {
        self.share_info = Some(info);
        self.share_status = Some(ShareStatus::default());
        if self.screen == Screen::ShareStatus {
            self.status = Some("Seeding. Press c to copy the share code, Esc to stop.".into());
        }
    }

    /// Feed one periodic seeding status update.
    pub fn apply_share_status(&mut self, status: ShareStatus) {
        self.share_status = Some(status);
    }

    fn source_key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.open_picker();
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Main;
                self.status = None;
                None
            }
            KeyCode::Tab => {
                let next = match self.source_mode {
                    SourceMode::Archive => SourceMode::Torrent,
                    SourceMode::Torrent => SourceMode::ShareCode,
                    SourceMode::ShareCode => SourceMode::Archive,
                };
                self.switch_source_mode(next);
                None
            }
            KeyCode::Enter if self.source.is_empty() => {
                self.status = Some("Source path is required".into());
                None
            }
            KeyCode::Enter => {
                self.screen = Screen::Target;
                self.status = None;
                None
            }
            _ => {
                self.status = None;
                apply_text_key(&mut self.source, key);
                None
            }
        }
    }

    fn target_key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.open_picker();
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Source;
                self.status = None;
                None
            }
            KeyCode::Enter if self.target.is_empty() => {
                self.status = Some("Target directory is required".into());
                None
            }
            KeyCode::Enter => {
                self.screen = Screen::Prefix;
                self.status = None;
                None
            }
            _ => {
                self.status = None;
                apply_text_key(&mut self.target, key);
                None
            }
        }
    }

    fn prefix_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Target;
                self.status = None;
                None
            }
            KeyCode::Enter => {
                self.status = None;
                self.screen = Screen::Options;
                None
            }
            _ => {
                self.status = None;
                apply_text_key(&mut self.prefix, key);
                None
            }
        }
    }

    /// Switch the active source mode. Share-code sources have no archive
    /// entries to filter, so filter inputs are cleared when switching to them
    /// (the filter rows are hidden in that mode).
    fn switch_source_mode(&mut self, mode: SourceMode) {
        self.source_mode = mode;
        if mode == SourceMode::ShareCode {
            self.include_filters_input = TextInput::new();
            self.exclude_filters_input = TextInput::new();
        }
    }

    /// Option rows visible for the current source mode, in display order.
    pub fn option_rows(&self) -> &[OptionRow] {
        match self.source_mode {
            SourceMode::Archive => &OPTION_ROWS_ARCHIVE,
            SourceMode::Torrent => &OPTION_ROWS_TORRENT,
            SourceMode::ShareCode => &OPTION_ROWS_SHARE,
        }
    }

    /// Current peer-list input text (whitespace-separated `host:port`).
    pub fn peers_text(&self) -> String {
        self.peers_input.text()
    }

    /// Current value text of an option row (empty for checkbox rows).
    pub fn option_text(&self, row: OptionRow) -> String {
        self.option_input(row).map(|i| i.text()).unwrap_or_default()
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
        self.reset_network_inputs();
    }

    fn reset_network_inputs(&mut self) {
        let d = self.network_defaults;
        self.download_limit_input = TextInput::from_text(&d.download_limit_kib.to_string());
        self.upload_limit_input = TextInput::from_text(&d.upload_limit_kib.to_string());
        self.max_connections_input = TextInput::from_text(&d.max_connections.to_string());
        self.listen_port_input = TextInput::from_text(&d.listen_port.to_string());
    }

    fn option_input(&self, row: OptionRow) -> Option<&TextInput> {
        match row {
            OptionRow::Peers => Some(&self.peers_input),
            OptionRow::DownloadLimit => Some(&self.download_limit_input),
            OptionRow::UploadLimit => Some(&self.upload_limit_input),
            OptionRow::MaxConnections => Some(&self.max_connections_input),
            OptionRow::ListenPort => Some(&self.listen_port_input),
            OptionRow::IncludeFilters => Some(&self.include_filters_input),
            OptionRow::ExcludeFilters => Some(&self.exclude_filters_input),
            _ => None,
        }
    }

    fn option_input_mut(&mut self, row: OptionRow) -> Option<&mut TextInput> {
        match row {
            OptionRow::Peers => Some(&mut self.peers_input),
            OptionRow::DownloadLimit => Some(&mut self.download_limit_input),
            OptionRow::UploadLimit => Some(&mut self.upload_limit_input),
            OptionRow::MaxConnections => Some(&mut self.max_connections_input),
            OptionRow::ListenPort => Some(&mut self.listen_port_input),
            OptionRow::IncludeFilters => Some(&mut self.include_filters_input),
            OptionRow::ExcludeFilters => Some(&mut self.exclude_filters_input),
            _ => None,
        }
    }

    fn parse_network_options(&self) -> Result<(u32, u32, u32, u16), String> {
        let download = parse_u32_input(&self.download_limit_input, "download limit")?;
        let upload = parse_u32_input(&self.upload_limit_input, "upload limit")?;
        let connections = parse_u32_input(&self.max_connections_input, "max connections")?;
        let port_text = self.listen_port_input.text();
        let port_trimmed = port_text.trim();
        let port = if port_trimmed.is_empty() {
            0
        } else {
            port_trimmed
                .parse::<u16>()
                .map_err(|_| "listen port must be an integer from 0 to 65535".to_string())?
        };
        Ok((download, upload, connections, port))
    }

    fn options_key(&mut self, key: KeyEvent) -> Option<Command> {
        let rows = self.option_rows();
        let row = rows.get(self.options_selection).copied();
        let on_text_row = row.is_some_and(OptionRow::is_text);
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Prefix;
                None
            }
            KeyCode::Up => {
                self.options_selection = self.options_selection.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                self.options_selection = (self.options_selection + 1).min(rows.len() - 1);
                None
            }
            KeyCode::Enter => self.start_plan_or_check(),
            KeyCode::Char(' ') if !on_text_row => {
                if let Some(row) = row {
                    self.toggle_option(row);
                }
                None
            }
            KeyCode::Char('k') if !on_text_row => {
                self.options_selection = self.options_selection.saturating_sub(1);
                None
            }
            KeyCode::Char('j') if !on_text_row => {
                self.options_selection = (self.options_selection + 1).min(rows.len() - 1);
                None
            }
            code if on_text_row => {
                // Text rows edit their own field; peers accepts text, numeric
                // fields accept digits and editing keys only.
                if let Some(row) = row
                    && let Some(input) = self.option_input_mut(row)
                {
                    let event = KeyEvent::new(code, key.modifiers);
                    if matches!(
                        row,
                        OptionRow::Peers | OptionRow::IncludeFilters | OptionRow::ExcludeFilters
                    ) {
                        apply_text_key(input, event);
                    } else {
                        apply_digit_key(input, event);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn toggle_option(&mut self, row: OptionRow) {
        match row {
            OptionRow::ForceReinstall => {
                self.options.force_reinstall = !self.options.force_reinstall
            }
            OptionRow::Manifest => self.options.manifest = !self.options.manifest,
            OptionRow::History => self.options.history = !self.options.history,
            OptionRow::DeleteOrphans => self.options.delete_orphans = !self.options.delete_orphans,
            OptionRow::LowSpace => {
                if self.options.low_space {
                    self.options.low_space = false;
                } else {
                    // Enabling requires acknowledging the non-atomic risk.
                    self.confirm = Some(Confirm::LowSpaceRisk);
                }
            }
            OptionRow::Dht
                if matches!(
                    self.source_mode,
                    SourceMode::Torrent | SourceMode::ShareCode
                ) =>
            {
                self.options.dht = !self.options.dht
            }
            OptionRow::Lsd
                if matches!(
                    self.source_mode,
                    SourceMode::Torrent | SourceMode::ShareCode
                ) =>
            {
                self.options.lsd = !self.options.lsd
            }
            _ => {}
        }
    }

    fn start_plan_or_check(&mut self) -> Option<Command> {
        if matches!(
            self.source_mode,
            SourceMode::Torrent | SourceMode::ShareCode
        ) && let Err(message) = self.parse_network_options()
        {
            self.status = Some(message);
            return None;
        }
        self.work_data = matches!(
            self.source_mode,
            SourceMode::Torrent | SourceMode::ShareCode
        );
        if self.action == Some(Action::Install) {
            let req = self.build_run_request(false);
            Some(Command::TargetCheck { target: req.target })
        } else if self.action == Some(Action::Verify) {
            self.begin_verify()
        } else {
            self.begin_plan()
        }
    }

    fn build_run_request(&self, confirm_delete: bool) -> RunRequest {
        let prefix = self.prefix.text();
        let (download_limit_kib, upload_limit_kib, max_connections, listen_port) = if matches!(
            self.source_mode,
            SourceMode::Torrent | SourceMode::ShareCode
        ) {
            self.parse_network_options().unwrap_or_default()
        } else {
            (0, 0, 0, 0)
        };
        RunRequest {
            action: self.action.unwrap_or(Action::Update),
            source_mode: self.source_mode,
            source: self.source.text(),
            target: PathBuf::from(self.target.text()),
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
            keep_files: self.keep.clone(),
            dht: self.options.dht,
            lsd: self.options.lsd,
            peers: self
                .peers_input
                .text()
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            download_limit_kib,
            upload_limit_kib,
            max_connections,
            listen_port,
            include_filters: self
                .include_filters_input
                .text()
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            exclude_filters: self
                .exclude_filters_input
                .text()
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            expected_sha256: None,
        }
    }

    fn reset_form(&mut self) {
        self.source_mode = SourceMode::Archive;
        self.source = TextInput::new();
        self.target = TextInput::new();
        self.prefix = TextInput::new();
        self.options = OptionsState {
            delete_orphans: true,
            ..Default::default()
        };
        self.options_selection = 0;
        self.peers_input = TextInput::new();
        self.include_filters_input = TextInput::new();
        self.exclude_filters_input = TextInput::new();
        self.reset_network_inputs();
        self.confirm = None;
        self.status = None;
        self.verify_report = None;
        self.verify_repaired = false;
    }

    fn main_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.main_selection = (self.main_selection + 1) % MENU_ITEMS.len();
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.main_selection = if self.main_selection == 0 {
                    MENU_ITEMS.len() - 1
                } else {
                    self.main_selection - 1
                };
                None
            }
            KeyCode::Char('q') => Some(Command::Quit),
            KeyCode::Enter => self.activate_main(),
            _ => None,
        }
    }

    fn activate_main(&mut self) -> Option<Command> {
        match self.main_selection {
            0..=2 => {
                self.action = Some(match self.main_selection {
                    0 => Action::Update,
                    1 => Action::Install,
                    _ => Action::Verify,
                });
                self.reset_form();
                self.screen = Screen::Source;
                None
            }
            3 => {
                self.profile_selection = 0;
                self.status = None;
                self.screen = Screen::Profiles;
                Some(Command::LoadProfiles)
            }
            4 => {
                self.share_folder = TextInput::new();
                self.share_entries.clear();
                self.share_excluded.clear();
                self.share_selection = 0;
                self.share_scroll = 0;
                self.share_info = None;
                self.share_status = None;
                self.status = None;
                self.screen = Screen::ShareFolder;
                None
            }
            5 => {
                self.screen = Screen::Cleanup;
                Some(Command::LoadCleanup)
            }
            6 => {
                self.screen = Screen::Help;
                None
            }
            _ => Some(Command::Quit),
        }
    }
}

/// Single-line text input with a cursor, safe for multi-byte Unicode
/// (characters are stored as `char`s).
#[derive(Debug, Clone, Default)]
struct TextInput {
    chars: Vec<char>,
    cursor: usize,
}

/// Apply a text-editing key to `input`; navigation keys (Esc/Enter/Tab) are
/// handled by the caller before this runs. Ctrl/Alt-modified characters are
/// ignored so shortcuts never leak into text.
fn apply_text_key(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            input.insert(ch)
        }
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.left(),
        KeyCode::Right => input.right(),
        KeyCode::Home => input.home(),
        KeyCode::End => input.end(),
        _ => {}
    }
}

/// Place a text-input cursor from a click column inside `rect`.
fn click_cursor(input: &mut TextInput, rect: &Rect, column: u16) {
    input.set_cursor(column.saturating_sub(rect.x) as usize);
}

/// Display width before the peers text inside its option row: the selection
/// prefix plus the row label (including its ": " suffix). The view caret and
/// the click-to-cursor mapping both derive it from here, so the rendered
/// caret and the click position always agree.
pub fn peers_text_column() -> usize {
    option_text_column(OptionRow::Peers)
}

/// Display width before a text option row's value (selection prefix, row
/// label, and ": ").
pub fn option_text_column(row: OptionRow) -> usize {
    2 + row.label().chars().count() + ": ".chars().count()
}

fn parse_u32_input(input: &TextInput, name: &str) -> Result<u32, String> {
    let text = input.text();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(0)
    } else {
        trimmed
            .parse::<u32>()
            .map_err(|_| format!("{name} must be a non-negative integer"))
    }
}

fn apply_digit_key(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char(ch)
            if ch.is_ascii_digit()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            input.insert(ch)
        }
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.left(),
        KeyCode::Right => input.right(),
        KeyCode::Home => input.home(),
        KeyCode::End => input.end(),
        _ => {}
    }
}

/// Synthetic Enter key event: clicking a form/button that stands for Enter
/// must behave exactly like pressing it.
fn enter_key() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

/// Synthetic Esc key event, for the same reason as [`enter_key`].
fn esc_key() -> KeyEvent {
    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

impl TextInput {
    fn new() -> Self {
        Self::default()
    }

    fn from_text(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let cursor = chars.len();
        Self { chars, cursor }
    }

    fn insert(&mut self, ch: char) {
        self.chars.insert(self.cursor, ch);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    fn home(&mut self) {
        self.cursor = 0;
    }

    fn end(&mut self) {
        self.cursor = self.chars.len();
    }

    /// Move the cursor to `pos`, clamped to the text length (mouse clicks).
    fn set_cursor(&mut self, pos: usize) {
        self.cursor = pos.min(self.chars.len());
    }

    fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    fn text(&self) -> String {
        self.chars.iter().collect()
    }
}
