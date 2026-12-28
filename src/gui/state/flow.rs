//! Working/result/verify/cleanup/error transitions.

use super::*;

impl GuiState {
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

    pub(super) fn finish_flow(&mut self) {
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

    pub(super) fn fail(&mut self, message: String) {
        self.error = Some(message);
        self.screen = GuiScreen::Error;
        self.confirm = None;
    }
}
