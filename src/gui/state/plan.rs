//! Planning, running, deletion selection, and request building.

use super::*;

impl GuiState {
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

    pub(super) fn pending_deletions(&self) -> usize {
        let Some(view) = &self.plan else {
            return 0;
        };
        view.outcome
            .delete_files()
            .iter()
            .filter(|file| !view.keep.contains(*file))
            .count()
    }

    pub(super) fn begin_run(&mut self, confirm_delete: bool) -> Option<GuiCommand> {
        self.working.reset(WorkPhase::Running);
        self.screen = GuiScreen::Working;
        Some(GuiCommand::Run(self.build_run_request(confirm_delete)))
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

    pub(super) fn begin_plan(&mut self) -> Option<GuiCommand> {
        let req = self.build_run_request(false);
        self.begin_plan_with(req)
    }

    pub(super) fn begin_plan_with(&mut self, req: RunRequest) -> Option<GuiCommand> {
        self.work_data = matches!(
            self.source_mode,
            SourceMode::Torrent | SourceMode::ShareCode
        );
        self.working.reset(WorkPhase::Planning);
        self.screen = GuiScreen::Working;
        Some(GuiCommand::Plan(req))
    }

    pub(super) fn build_run_request(&self, confirm_delete: bool) -> RunRequest {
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
}
