//! Verification report state and repair flow transitions.

use super::*;

impl Model {
    pub fn verify_report(&self) -> Option<&VerificationReport> {
        self.verify_report.as_ref()
    }

    pub fn verify_repaired(&self) -> bool {
        self.verify_repaired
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

    pub(super) fn begin_verify(&mut self) -> Option<Command> {
        self.working.reset(WorkPhase::Planning);
        self.verify_report = None;
        self.verify_repaired = false;
        self.status = None;
        self.screen = Screen::Working;
        Some(Command::Verify(self.build_run_request(false)))
    }

    /// Enter on the verify report starts repair when needed; Esc/Enter on a
    /// clean (or repaired) report returns to the menu.
    pub(super) fn verify_result_key(&mut self, key: KeyEvent) -> Option<Command> {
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
}
