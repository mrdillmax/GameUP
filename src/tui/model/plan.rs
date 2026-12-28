//! Plan screen transitions, deletion keep-selection, and run request building.

use super::*;

impl Model {
    pub(super) fn plan_key(&mut self, key: KeyEvent) -> Option<Command> {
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
    pub(super) fn toggle_keep_selected(&mut self) {
        let row = match &self.plan {
            Some(view) if view.section == PlanSection::Deletions => view.selection,
            _ => return,
        };
        self.toggle_keep_row(row);
    }

    /// Keep/delete toggle for one deletion row; shared by the Space key and
    /// mouse clicks on the deletions list.
    pub(super) fn toggle_keep_row(&mut self, row: usize) {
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

    pub(super) fn start_run_or_confirm_deletion(&mut self) -> Option<Command> {
        let pending = self.pending_deletions();
        if pending > 0 {
            self.confirm = Some(Confirm::Deletion { count: pending });
            None
        } else {
            self.begin_run(false)
        }
    }

    /// Deletions not covered by the keep selection.
    pub(super) fn pending_deletions(&self) -> usize {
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

    pub(super) fn begin_run(&mut self, confirm_delete: bool) -> Option<Command> {
        self.working.reset(WorkPhase::Running);
        self.screen = Screen::Working;
        Some(Command::Run(self.build_run_request(confirm_delete)))
    }

    pub(super) fn begin_plan(&mut self) -> Option<Command> {
        self.working.reset(WorkPhase::Planning);
        self.screen = Screen::Working;
        Some(Command::Plan(self.build_run_request(false)))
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

    /// Plan-list row under a click at `row`, offset by the current scroll and
    /// clamped to the section length. The region's first row is the section
    /// header, so data rows start one row below `rect.y` (callers guard
    /// against header clicks).
    pub(super) fn plan_click_row(&self, rect: Rect, row: u16, section: PlanSection) -> usize {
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

    pub(super) fn build_run_request(&self, confirm_delete: bool) -> RunRequest {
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
}
