//! Top-level screen dispatch, confirmations, cleanup, and worker results.

use super::*;

impl Model {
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
    pub(super) fn working_key(&mut self, key: KeyEvent) -> Option<Command> {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
            self.status = Some("Operation in progress; please wait...".into());
        }
        None
    }

    /// Enter/Esc on the Target or Prefix form, shared by key presses and by
    /// the Continue/Back button clicks.
    pub(super) fn form_key(&mut self, key: KeyEvent) -> Option<Command> {
        if self.screen == Screen::Target {
            self.target_key(key)
        } else {
            self.prefix_key(key)
        }
    }

    pub(super) fn completion_prompt_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => Some(Command::CleanWorkNow),
            // Enter is the safe "no", like in the confirmation dialogs.
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Enter => {
                Some(Command::DeferWork)
            }
            _ => None,
        }
    }

    pub(super) fn cleanup_key(&mut self, key: KeyEvent) -> Option<Command> {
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
    pub(super) fn cleanup_confirm(&mut self) -> Option<Command> {
        if self.cleanup.is_empty() {
            self.status = Some("No deferred cleanup data.".into());
            None
        } else {
            let count = self.cleanup.len();
            self.confirm = Some(Confirm::Cleanup { count });
            None
        }
    }

    pub(super) fn dismiss_result(&mut self) {
        self.result = None;
        if self.completion_prompt && self.work_data {
            self.screen = Screen::CompletionPrompt;
        } else {
            self.finish_flow();
        }
    }

    pub(super) fn finish_flow(&mut self) {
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

    pub(super) fn confirm_key(&mut self, key: KeyEvent) -> Option<Command> {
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
    pub(super) fn resolve_confirm(&mut self, yes: bool) -> Option<Command> {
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

    /// Apply one progress event from a plan/run worker to the working state.
    pub fn apply_event(&mut self, event: &UpdateEvent) {
        self.working.apply_event(event);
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

    pub(super) fn fail(&mut self, message: String) {
        self.error = Some(message);
        self.screen = Screen::Error;
        self.confirm = None;
    }

    pub(super) fn start_plan_or_check(&mut self) -> Option<Command> {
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
}
