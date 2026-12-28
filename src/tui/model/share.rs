//! Folder-share selection tree, status screen, and share state updates.

use super::input::apply_text_key;
use super::*;

impl Model {
    /// Number of share-tree rows that fit on screen given the current size.
    pub(super) fn share_visible_rows(&self) -> usize {
        self.size.height.saturating_sub(6) as usize
    }

    /// Largest valid scroll offset for the share exclusion tree.
    pub(super) fn max_share_scroll(&self) -> usize {
        self.share_entries
            .len()
            .saturating_sub(self.share_visible_rows())
    }

    pub fn share_entries(&self) -> &[ShareEntry] {
        &self.share_entries
    }

    /// Entries the user unchecked (excluded from the share).
    pub fn share_excluded(&self) -> &BTreeSet<PathBuf> {
        &self.share_excluded
    }

    pub fn share_selection(&self) -> usize {
        self.share_selection
    }

    pub fn share_scroll(&self) -> usize {
        self.share_scroll
    }

    pub fn share_info(&self) -> Option<&ShareInfo> {
        self.share_info.as_ref()
    }

    pub fn share_status(&self) -> Option<&ShareStatus> {
        self.share_status.as_ref()
    }

    /// Entry path under the tree cursor, if any.
    pub fn share_selected_entry(&self) -> Option<&ShareEntry> {
        self.share_entries.get(self.share_selection)
    }

    /// Enter/Esc on the share folder form; shared by keys and button clicks.
    pub(super) fn share_folder_key(&mut self, key: KeyEvent) -> Option<Command> {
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
            KeyCode::Enter => {
                let folder = self.share_folder.text();
                if folder.trim().is_empty() {
                    self.status = Some("Folder path is required".into());
                    return None;
                }
                self.status = Some("Listing folder...".into());
                Some(Command::ListShare(PathBuf::from(folder.trim())))
            }
            _ => {
                self.status = None;
                apply_text_key(&mut self.share_folder, key);
                None
            }
        }
    }

    pub(super) fn share_tree_key(&mut self, key: KeyEvent) -> Option<Command> {
        let len = self.share_entries.len();
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::ShareFolder;
                self.status = None;
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.share_selection = self.share_selection.saturating_sub(1);
                self.scroll_share_to_selection();
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.share_selection = (self.share_selection + 1).min(len - 1);
                }
                self.scroll_share_to_selection();
                None
            }
            KeyCode::Char(' ') => {
                let row = self.share_selection;
                self.toggle_share_entry(row);
                None
            }
            KeyCode::PageDown => {
                self.share_scroll = (self.share_scroll + 1).min(self.max_share_scroll());
                None
            }
            KeyCode::PageUp => {
                self.share_scroll = self.share_scroll.saturating_sub(1);
                None
            }
            KeyCode::Enter => {
                if len == 0 {
                    self.status = Some("Folder has no files to share".into());
                    return None;
                }
                let defaults = self.network_defaults;
                let req = ShareRequest {
                    folder: PathBuf::from(self.share_folder.text().trim()),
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
                self.screen = Screen::ShareStatus;
                self.status = Some("Preparing share...".into());
                Some(Command::Share(req))
            }
            _ => None,
        }
    }

    /// Keep the selected share-tree entry inside the visible rows.
    pub(super) fn scroll_share_to_selection(&mut self) {
        let visible = self.share_visible_rows();
        if visible == 0 {
            return;
        }
        if self.share_selection < self.share_scroll {
            self.share_scroll = self.share_selection;
        } else if self.share_selection >= self.share_scroll + visible {
            self.share_scroll = self.share_selection + 1 - visible;
        }
        self.share_scroll = self.share_scroll.min(self.max_share_scroll());
    }

    /// Toggle one share-tree entry; excluding a directory excludes its whole
    /// subtree because the torrent walk skips excluded directories.
    pub(super) fn toggle_share_entry(&mut self, row: usize) {
        let Some(entry) = self.share_entries.get(row) else {
            return;
        };
        let path = PathBuf::from(&entry.path);
        if !self.share_excluded.remove(&path) {
            self.share_excluded.insert(path);
        }
    }

    pub(super) fn share_status_key(&mut self, key: KeyEvent) -> Option<Command> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.status = None;
                self.screen = Screen::Main;
                Some(Command::StopShare)
            }
            KeyCode::Char('c') => {
                if let Some(info) = &self.share_info {
                    self.status = Some("Share code copied (OSC 52).".into());
                    Some(Command::CopyShareCode(info.code.clone()))
                } else {
                    self.status = Some("Share is not ready yet".into());
                    None
                }
            }
            _ => None,
        }
    }

    /// Feed the folder scan for the share exclusion tree.
    pub fn apply_share_entries(&mut self, result: Result<Vec<ShareEntry>, String>) {
        match result {
            Ok(entries) => {
                if entries.is_empty() {
                    self.fail("Folder has no files to share".into());
                    return;
                }
                self.share_entries = entries;
                self.share_excluded.clear();
                self.share_selection = 0;
                self.share_scroll = 0;
                self.status = None;
                self.screen = Screen::ShareTree;
            }
            Err(message) => self.fail(message),
        }
    }

    /// Feed the ready share identity (code/fingerprint) from the share worker.
    pub fn apply_share_ready(&mut self, info: ShareInfo) {
        self.share_info = Some(info);
        self.share_status = Some(ShareStatus::default());
        if self.screen == Screen::ShareStatus {
            self.status = Some("Seeding. Press c to copy the share code, Esc to stop.".into());
        }
    }

    /// Feed one periodic seeding status update.
    pub fn apply_share_status(&mut self, status: ShareStatus) {
        self.share_status = Some(status);
    }
}
