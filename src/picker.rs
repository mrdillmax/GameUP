//! Built-in pure-Rust interactive file and folder picker (SPEC C22).
//!
//! Designed in the spirit of `fzf` / `ncdu` / `gdu`: directories-first sorted
//! listing with file sizes, instant case-insensitive substring filtering, parent
//! navigation, and zero external dependencies. Shared by both the TUI and GUI.

use std::fs;
use std::path::{Path, PathBuf};

/// What kind of path the picker is selecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    /// Local archive files (`.zip`, `.7z`, `.rar`, `.001`, `.z01`).
    Archive,
    /// `.torrent` files.
    Torrent,
    /// Target or share directories.
    Directory,
}

impl PickerMode {
    pub fn title(self) -> &'static str {
        match self {
            PickerMode::Archive => "Select archive",
            PickerMode::Torrent => "Select torrent",
            PickerMode::Directory => "Select folder",
        }
    }

    pub fn is_directory(self) -> bool {
        self == PickerMode::Directory
    }

    fn matches_file(self, path: &Path) -> bool {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            PickerMode::Archive => {
                name.ends_with(".zip")
                    || name.ends_with(".7z")
                    || name.ends_with(".rar")
                    || is_numbered_archive_volume(&name)
            }
            PickerMode::Torrent => name.ends_with(".torrent"),
            PickerMode::Directory => false,
        }
    }
}

fn is_numbered_archive_volume(name: &str) -> bool {
    if name.ends_with(".001") {
        return true;
    }

    if let Some((archive, volume)) = name.rsplit_once('.')
        && !volume.is_empty()
        && volume.bytes().all(|byte| byte.is_ascii_digit())
        && [".zip", ".7z", ".rar"]
            .iter()
            .any(|extension| archive.ends_with(extension))
    {
        return true;
    }

    name.rsplit_once(".z")
        .is_some_and(|(_, volume)| !volume.is_empty() && volume.bytes().all(|b| b.is_ascii_digit()))
}

/// One row shown inside the picker list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub is_parent: bool,
}

/// UI-independent state for an open file/folder picker.
#[derive(Debug, Clone)]
pub struct PickerState {
    mode: PickerMode,
    dir: PathBuf,
    filter: String,
    show_hidden: bool,
    all_entries: Vec<PickerEntry>,
    visible: Vec<PickerEntry>,
    selected: usize,
    scroll: usize,
    error: Option<String>,
}

impl PickerState {
    /// Open the picker starting near `hint` (existing directory, parent of
    /// existing file, `$HOME`, or current working directory).
    pub fn open(mode: PickerMode, hint: &str) -> Self {
        let dir = resolve_initial_dir(hint);
        let mut state = Self {
            mode,
            dir,
            filter: String::new(),
            show_hidden: false,
            all_entries: Vec::new(),
            visible: Vec::new(),
            selected: 0,
            scroll: 0,
            error: None,
        };
        state.reload();
        state
    }

    pub fn mode(&self) -> PickerMode {
        self.mode
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn entries(&self) -> &[PickerEntry] {
        &self.visible
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn scroll(&self) -> usize {
        self.scroll
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Re-read the current directory from disk and re-apply the filter.
    pub fn reload(&mut self) {
        self.all_entries.clear();
        self.error = None;

        if let Some(parent) = self.dir.parent()
            && parent != self.dir
        {
            self.all_entries.push(PickerEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
                size: 0,
                is_parent: true,
            });
        }

        let read = match fs::read_dir(&self.dir) {
            Ok(read) => read,
            Err(err) => {
                self.error = Some(format!("Cannot read {}: {err}", self.dir.display()));
                self.apply_filter();
                return;
            }
        };

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for item in read.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if !self.show_hidden && name.starts_with('.') {
                continue;
            }
            let meta = fs::metadata(&path).ok();
            let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
            if is_dir {
                dirs.push(PickerEntry {
                    name,
                    path,
                    is_dir: true,
                    size: 0,
                    is_parent: false,
                });
            } else if self.mode.matches_file(&path) {
                let size = meta.as_ref().map_or(0, |m| m.len());
                files.push(PickerEntry {
                    name,
                    path,
                    is_dir: false,
                    size,
                    is_parent: false,
                });
            }
        }

        dirs.sort_by_key(|e| e.name.to_ascii_lowercase());
        files.sort_by_key(|e| e.name.to_ascii_lowercase());
        self.all_entries.extend(dirs);
        self.all_entries.extend(files);
        self.apply_filter();
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.selected = 0;
        self.scroll = 0;
        self.apply_filter();
    }

    pub fn push_filter(&mut self, ch: char) {
        self.filter.push(ch);
        self.selected = 0;
        self.scroll = 0;
        self.apply_filter();
    }

    pub fn pop_filter(&mut self) {
        if self.filter.pop().is_some() {
            self.selected = 0;
            self.scroll = 0;
            self.apply_filter();
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.reload();
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.visible.len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, len as isize - 1) as usize;
        self.selected = next;
    }

    pub fn ensure_visible(&mut self, viewport_rows: usize) {
        if viewport_rows == 0 {
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + viewport_rows {
            self.scroll = self.selected + 1 - viewport_rows;
        }
    }

    pub fn select_index(&mut self, index: usize) {
        if index < self.visible.len() {
            self.selected = index;
        }
    }

    /// Navigate to the parent directory and clear the active filter.
    pub fn go_parent(&mut self) {
        if let Some(parent) = self.dir.parent().map(Path::to_path_buf)
            && parent != self.dir
        {
            self.dir = parent;
            self.filter.clear();
            self.selected = 0;
            self.scroll = 0;
            self.reload();
        }
    }

    /// Activate the currently highlighted entry.
    ///
    /// Returns `Some(path)` when a file is chosen; returns `None` when
    /// descending into a directory or moving up to `..`.
    pub fn activate_selected(&mut self) -> Option<PathBuf> {
        let entry = self.visible.get(self.selected)?.clone();
        if entry.is_dir {
            self.dir = entry.path;
            self.filter.clear();
            self.selected = 0;
            self.scroll = 0;
            self.reload();
            None
        } else {
            Some(entry.path)
        }
    }

    /// Explicitly choose the current directory (used in [`PickerMode::Directory`]).
    pub fn select_current_dir(&self) -> PathBuf {
        self.dir.clone()
    }

    fn apply_filter(&mut self) {
        let needle = self.filter.trim().to_ascii_lowercase();
        if needle.is_empty() {
            self.visible = self.all_entries.clone();
        } else {
            self.visible = self
                .all_entries
                .iter()
                .filter(|entry| entry.is_parent || substring_match(&entry.name, &needle))
                .cloned()
                .collect();
        }
        if self.selected >= self.visible.len() {
            self.selected = self.visible.len().saturating_sub(1);
        }
    }
}

fn substring_match(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_ascii_lowercase().contains(needle_lower)
}

fn resolve_initial_dir(hint: &str) -> PathBuf {
    let trimmed = hint.trim();
    if !trimmed.is_empty() {
        let path = Path::new(trimmed);
        if path.is_dir() {
            return path.to_path_buf();
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && home.is_dir()
    {
        return home;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("gameup_picker_{name}_{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn filter_matches_case_insensitive_substrings_only() {
        assert!(substring_match("Crime-Simulator.zip", "sim"));
        assert!(!substring_match("Crime-Simulator.zip", "csz"));
        assert!(!substring_match("Crime-Simulator.zip", "zsc"));
    }

    #[test]
    fn archive_mode_sorts_dirs_first_and_filters_extensions() {
        let root = temp_dir("archive");
        fs::create_dir(root.join("beta")).unwrap();
        fs::create_dir(root.join("alpha")).unwrap();
        fs::write(root.join("game.zip"), b"12345").unwrap();
        fs::write(root.join("patch.7z"), b"12").unwrap();
        fs::write(root.join("readme.txt"), b"ignored").unwrap();
        fs::write(root.join(".hidden.zip"), b"hidden").unwrap();

        let mut picker = PickerState::open(PickerMode::Archive, root.to_str().unwrap());
        let names: Vec<&str> = picker.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["..", "alpha", "beta", "game.zip", "patch.7z"]);

        picker.set_filter("game".into());
        let filtered: Vec<&str> = picker.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(filtered, vec!["..", "game.zip"]);

        picker.set_filter(String::new());
        picker.toggle_hidden();
        assert!(picker.entries().iter().any(|e| e.name == ".hidden.zip"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_mode_includes_numbered_volume_hints() {
        let root = temp_dir("volumes");
        for name in ["pack.zip.002", "pack.7z.003", "pack.rar.004", "split.z01"] {
            fs::write(root.join(name), b"volume").unwrap();
        }

        let picker = PickerState::open(PickerMode::Archive, root.to_str().unwrap());
        let mut names: Vec<&str> = picker
            .entries()
            .iter()
            .filter(|entry| !entry.is_parent)
            .map(|entry| entry.name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["pack.7z.003", "pack.rar.004", "pack.zip.002", "split.z01"]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn torrent_and_directory_modes_filter_correctly() {
        let root = temp_dir("modes");
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("pack.torrent"), b"abc").unwrap();
        fs::write(root.join("pack.zip"), b"abc").unwrap();

        let torrent = PickerState::open(PickerMode::Torrent, root.to_str().unwrap());
        let t_names: Vec<&str> = torrent.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(t_names, vec!["..", "sub", "pack.torrent"]);

        let mut dirs = PickerState::open(PickerMode::Directory, root.to_str().unwrap());
        let d_names: Vec<&str> = dirs.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(d_names, vec!["..", "sub"]);
        assert_eq!(
            dirs.entries()[1].size,
            0,
            "directory sizes are not computed"
        );
        assert_eq!(dirs.select_current_dir(), root);

        dirs.select_index(1);
        assert_eq!(dirs.activate_selected(), None);
        assert_eq!(dirs.dir(), root.join("sub"));

        dirs.go_parent();
        assert_eq!(dirs.dir(), root);

        let _ = fs::remove_dir_all(&root);
    }
}
