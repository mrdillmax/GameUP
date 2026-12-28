//! Worker-thread spawning and progress plumbing for the interactive TUI.

use super::*;

impl App {
    /// A progress callback cloning every event into the loop's channel.
    pub(super) fn progress(&self) -> Progress {
        let tx = self.tx.clone();
        Progress::new(move |event: &UpdateEvent| {
            let _ = tx.send(WorkerMsg::Event(event.clone()));
        })
    }

    pub(super) fn spawn_plan(&mut self, req: &RunRequest) {
        // Torrent plans need a work directory as the torrent save dir; it
        // lives until the run's completion choice. Archive plans need none.
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode) {
            // Replace any stale work directory from an abandoned flow.
            drop(self.work.take());
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.model
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work_dir_path();
        let progress = self.progress();
        let tx = self.tx.clone();
        let req = req.clone();
        thread::spawn(move || {
            let result = guard_worker(|| {
                plan_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string())
            });
            let _ = tx.send(WorkerMsg::Plan(result));
        });
    }

    pub(super) fn spawn_run(&mut self, req: &RunRequest) {
        // The plan phase normally created the work directory; recreate it
        // defensively if the flow somehow reaches a run without one.
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.model
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work_dir_path();
        let progress = self.progress();
        let tx = self.tx.clone();
        let req = req.clone();
        thread::spawn(move || {
            let result = guard_worker(|| {
                run_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string())
            });
            let _ = tx.send(WorkerMsg::Run(result));
        });
    }

    pub(super) fn spawn_verify(&mut self, req: &RunRequest, repair: bool) {
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.model
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work_dir_path();
        let progress = self.progress();
        let tx = self.tx.clone();
        let req = req.clone();
        thread::spawn(move || {
            let result = guard_worker(|| {
                let report = if repair {
                    repair_verify_work(&req, save_dir.as_deref(), &progress)
                } else {
                    verify_work(&req, save_dir.as_deref(), &progress)
                };
                report.map_err(|err| err.to_string())
            });
            let _ = tx.send(if repair {
                WorkerMsg::VerifyRepair(result)
            } else {
                WorkerMsg::Verify(result)
            });
        });
    }

    pub(super) fn spawn_share_list(&self, folder: PathBuf) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result =
                guard_worker(|| share::list_folder_entries(&folder).map_err(|err| err.to_string()));
            let _ = tx.send(WorkerMsg::ShareList(result));
        });
    }

    pub(super) fn spawn_share(&mut self, req: ShareRequest) {
        self.stop_share();
        let stopping = Arc::new(AtomicBool::new(false));
        self.share_stop = Some(stopping.clone());
        let tx = self.tx.clone();
        thread::spawn(move || {
            let prepared =
                match guard_worker(|| flow::prepare_share(&req).map_err(|err| err.to_string())) {
                    Ok(prepared) => prepared,
                    Err(message) => {
                        let _ = tx.send(WorkerMsg::ShareReady(Err(message)));
                        return;
                    }
                };
            let events_tx = tx.clone();
            let result = guard_worker(|| {
                flow::run_share(&prepared, &req, &stopping, |event| match event {
                    ShareSessionEvent::Ready(info) => {
                        let _ = events_tx.send(WorkerMsg::ShareReady(Ok(info)));
                    }
                    ShareSessionEvent::Status(status) => {
                        let _ = events_tx.send(WorkerMsg::ShareStatus(status));
                    }
                })
                .map_err(|err| err.to_string())
            });
            if let Err(message) = result {
                let _ = tx.send(WorkerMsg::ShareReady(Err(message)));
            }
        });
    }

    pub(super) fn work_dir_path(&self) -> Option<PathBuf> {
        self.work.as_ref().map(|work| work.path().to_path_buf())
    }

    pub(super) fn spawn_cleanup_list(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = lifecycle::load_cleanup_items().map_err(|err| err.to_string());
            let _ = tx.send(WorkerMsg::CleanupList(result));
        });
    }

    pub(super) fn spawn_cleanup_now(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = lifecycle::cleanup_deferred().map_err(|err| err.to_string());
            let _ = tx.send(WorkerMsg::CleanupDone(result));
        });
    }

    pub(super) fn spawn_clean_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.model
                .apply_error("no temporary work data to clean".into());
            return;
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = work
                .cleanup_now()
                .map(|bytes| format!("Cleaned temporary work data ({bytes} bytes)."))
                .map_err(|err| format!("failed to clean temporary work data: {err}"));
            let _ = tx.send(WorkerMsg::WorkDone(result));
        });
    }

    pub(super) fn spawn_defer_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.model
                .apply_error("no temporary work data to defer".into());
            return;
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = lifecycle::defer_work(&mut work)
                .map(|()| "Temporary work data kept for later cleanup.".to_string())
                // On any failure the work guard is dropped and its directory
                // is removed with it; say so instead of leaving the user
                // thinking the data is still around.
                .map_err(|err| format!("{err} (the temporary work data was removed)"));
            let _ = tx.send(WorkerMsg::WorkDone(result));
        });
    }
}
