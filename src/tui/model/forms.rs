//! Main menu, profiles, and source/target/prefix/share-folder forms.

use super::input::apply_text_key;
use super::*;

impl Model {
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

    pub(super) fn profiles_key(&mut self, key: KeyEvent) -> Option<Command> {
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

    pub(super) fn activate_profile(&mut self, action: Action) -> Option<Command> {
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

    pub(super) fn source_key(&mut self, key: KeyEvent) -> Option<Command> {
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

    pub(super) fn target_key(&mut self, key: KeyEvent) -> Option<Command> {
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

    pub(super) fn prefix_key(&mut self, key: KeyEvent) -> Option<Command> {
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
    pub(super) fn switch_source_mode(&mut self, mode: SourceMode) {
        self.source_mode = mode;
        if mode == SourceMode::ShareCode {
            self.include_filters_input = TextInput::new();
            self.exclude_filters_input = TextInput::new();
        }
    }

    pub(super) fn reset_form(&mut self) {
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

    pub(super) fn main_key(&mut self, key: KeyEvent) -> Option<Command> {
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

    pub(super) fn activate_main(&mut self) -> Option<Command> {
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
