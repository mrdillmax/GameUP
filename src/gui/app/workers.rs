//! Worker-thread spawning for GUI commands.

use super::*;

impl GuiApp {
    /// A progress callback cloning every event into the loop's channel.
    pub(super) fn progress(&self) -> Progress {
        let tx = self.tx.clone();
        Progress::new(move |event: &UpdateEvent| {
            let _ = tx.send(WorkerMsg::Event(event.clone()));
        })
    }

    pub(super) fn pending_guard(&self) -> PendingGuard {
        self.pending.fetch_add(1, Ordering::SeqCst);
        PendingGuard(self.pending.clone())
    }

    pub(super) fn spawn_plan(&mut self, req: RunRequest) {
        // Torrent plans need a work directory as the torrent save dir; it
        // lives until the run's completion choice. Archive plans need none.
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode) {
            // Replace any stale work directory from an abandoned flow.
            drop(self.work.take());
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.state
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work.as_ref().map(|work| work.path().to_path_buf());
        let progress = self.progress();
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || plan_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::Plan(result));
            },
        );
    }

    pub(super) fn spawn_run(&mut self, req: RunRequest) {
        // The plan phase normally created the work directory; recreate it
        // defensively if the flow somehow reaches a run without one.
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.state
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work.as_ref().map(|work| work.path().to_path_buf());
        let progress = self.progress();
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || run_work(&req, save_dir.as_deref(), &progress).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::Run(result));
            },
        );
    }

    pub(super) fn spawn_verify(&mut self, req: RunRequest, repair: bool) {
        if matches!(req.source_mode, SourceMode::Torrent | SourceMode::ShareCode)
            && self.work.is_none()
        {
            match WorkDir::create_default() {
                Ok(work) => self.work = Some(work),
                Err(err) => {
                    self.state
                        .apply_error(format!("cannot create work directory: {err}"));
                    return;
                }
            }
        }
        let save_dir = self.work.as_ref().map(|work| work.path().to_path_buf());
        let progress = self.progress();
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                let result = if repair {
                    repair_verify_work(&req, save_dir.as_deref(), &progress)
                } else {
                    verify_work(&req, save_dir.as_deref(), &progress)
                };
                result.map_err(|err| err.to_string())
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(if repair {
                    WorkerMsg::VerifyRepair(result)
                } else {
                    WorkerMsg::Verify(result)
                });
            },
        );
    }

    pub(super) fn spawn_share_list(&self, folder: PathBuf) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || share::list_folder_entries(&folder).map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::ShareList(result));
            },
        );
    }

    pub(super) fn spawn_share(&mut self, req: ShareRequest) {
        self.stop_share();
        let stopping = Arc::new(AtomicBool::new(false));
        self.share_stop = Some(stopping.clone());
        let tx = self.tx.clone();
        let tx_handler = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                let prepared = flow::prepare_share(&req).map_err(|err| err.to_string())?;
                flow::run_share(&prepared, &req, &stopping, |event| match event {
                    ShareSessionEvent::Ready(info) => {
                        let _ = tx.send(WorkerMsg::ShareReady(Ok(info)));
                    }
                    ShareSessionEvent::Status(status) => {
                        let _ = tx.send(WorkerMsg::ShareStatus(status));
                    }
                })
                .map_err(|err| err.to_string())?;
                Ok(())
            },
            move |result: Result<(), String>| {
                let _guard = guard;
                if let Err(message) = result {
                    let _ = tx_handler.send(WorkerMsg::ShareReady(Err(message)));
                }
            },
        );
    }

    pub(super) fn spawn_cleanup_list(&self) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            || lifecycle::load_cleanup_items().map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::CleanupList(result));
            },
        );
    }

    pub(super) fn spawn_cleanup_now(&self) {
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            || lifecycle::cleanup_deferred().map_err(|err| err.to_string()),
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::CleanupDone(result));
            },
        );
    }

    pub(super) fn spawn_clean_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.state
                .apply_error("no temporary work data to clean".into());
            return;
        };
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                work.cleanup_now()
                    .map(|bytes| format!("Cleaned temporary work data ({bytes} bytes)."))
                    .map_err(|err| format!("failed to clean temporary work data: {err}"))
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::WorkDone(result));
            },
        );
    }

    pub(super) fn spawn_defer_work(&mut self) {
        let Some(mut work) = self.work.take() else {
            self.state
                .apply_error("no temporary work data to defer".into());
            return;
        };
        let tx = self.tx.clone();
        let guard = self.pending_guard();
        spawn_worker(
            move || {
                // On any failure the work guard is dropped and its directory
                // is removed with it; say so instead of leaving the user
                // thinking the data is still around.
                lifecycle::defer_work(&mut work)
                    .map(|()| "Temporary work data kept for later cleanup.".to_string())
                    .map_err(|err| format!("{err} (the temporary work data was removed)"))
            },
            move |result| {
                let _guard = guard;
                let _ = tx.send(WorkerMsg::WorkDone(result));
            },
        );
    }
}

/// Run a worker body on a thread and hand its result to `handler`. A
/// panicking body becomes an error result carrying the panic message.
pub fn spawn_worker<T, F, G>(body: F, handler: G)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
    G: FnOnce(Result<T, String>) + Send + 'static,
{
    std::thread::spawn(move || handler(guard_worker(body)));
}
