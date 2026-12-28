//! Menu, setup form, profiles, options, confirmations, and navigation transitions.

use super::*;

impl GuiState {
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

    pub(super) fn reset_form(&mut self) {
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
