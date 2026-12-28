//! Folder-share state transitions.

use super::*;

impl GuiState {
    pub fn share_folder_text(&self) -> &str {
        &self.share_folder_text
    }

    pub fn set_share_folder_text(&mut self, text: impl Into<String>) {
        self.share_folder_text = text.into();
        self.status = None;
    }

    pub fn share_entries(&self) -> &[ShareEntry] {
        &self.share_entries
    }

    pub fn share_excluded(&self) -> &BTreeSet<PathBuf> {
        &self.share_excluded
    }

    pub fn is_share_excluded(&self, path: &str) -> bool {
        self.share_excluded.contains(std::path::Path::new(path))
    }

    /// Check or uncheck one share-tree entry (unchecked means excluded).
    pub fn set_share_excluded(&mut self, path: &str, excluded: bool) {
        let path = PathBuf::from(path);
        if excluded {
            self.share_excluded.insert(path);
        } else {
            self.share_excluded.remove(&path);
        }
    }

    pub fn share_info(&self) -> Option<&ShareInfo> {
        self.share_info.as_ref()
    }

    pub fn share_status(&self) -> Option<&ShareStatus> {
        self.share_status.as_ref()
    }

    /// Scan the typed folder for the share exclusion tree.
    pub fn request_share_list(&mut self) -> Option<GuiCommand> {
        let folder = self.share_folder_text.trim();
        if folder.is_empty() {
            self.status = Some("Folder path is required".into());
            return None;
        }
        self.status = Some("Listing folder...".into());
        Some(GuiCommand::ListShareEntries {
            folder: PathBuf::from(folder),
        })
    }

    /// Feed the folder scan for the share exclusion tree.
    pub fn apply_share_list(&mut self, result: Result<Vec<ShareEntry>, String>) {
        match result {
            Ok(entries) => {
                if entries.is_empty() {
                    self.fail("Folder has no files to share".into());
                    return;
                }
                self.share_entries = entries;
                self.share_excluded.clear();
                self.status = None;
                self.screen = GuiScreen::ShareTree;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Start sharing the folder with the selected exclusions.
    pub fn request_share(&mut self) -> Option<GuiCommand> {
        if self.share_entries.is_empty() {
            self.status = Some("Folder has no files to share".into());
            return None;
        }
        let defaults = self.network_defaults;
        let req = ShareRequest {
            folder: PathBuf::from(self.share_folder_text.trim()),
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
        self.status = Some("Preparing share...".into());
        self.screen = GuiScreen::ShareStatus;
        Some(GuiCommand::Share(req))
    }

    /// Stop sharing and return to the main menu.
    pub fn request_stop_share(&mut self) -> Option<GuiCommand> {
        if self.screen != GuiScreen::ShareStatus {
            return None;
        }
        self.screen = GuiScreen::Main;
        self.share_info = None;
        self.share_status = None;
        self.status = None;
        Some(GuiCommand::StopShare)
    }

    /// Feed the ready share identity (code/fingerprint) from the share worker.
    pub fn apply_share_ready(&mut self, info: ShareInfo) {
        self.share_info = Some(info);
        self.share_status = Some(ShareStatus::default());
        if self.screen == GuiScreen::ShareStatus {
            self.status = Some("Seeding - give the other person the share code.".into());
        }
    }

    /// Feed one periodic seeding status update.
    pub fn apply_share_status(&mut self, status: ShareStatus) {
        self.share_status = Some(status);
    }
}
