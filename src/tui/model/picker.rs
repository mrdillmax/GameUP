//! Built-in file/folder picker overlay state.

use super::*;

impl Model {
    /// Active file/folder picker overlay, if open.
    pub fn picker(&self) -> Option<&PickerState> {
        self.picker.as_ref()
    }

    /// Open the built-in file/folder picker for the current form screen.
    pub fn open_picker(&mut self) {
        let mode_and_hint = match self.screen {
            Screen::Source => match self.source_mode {
                SourceMode::Archive => Some((PickerMode::Archive, self.source.text())),
                SourceMode::Torrent => Some((PickerMode::Torrent, self.source.text())),
                SourceMode::ShareCode => None,
            },
            Screen::Target => Some((PickerMode::Directory, self.target.text())),
            Screen::ShareFolder => Some((PickerMode::Directory, self.share_folder.text())),
            _ => None,
        };
        if let Some((mode, hint)) = mode_and_hint {
            self.picker = Some(PickerState::open(mode, &hint));
            self.status = None;
        }
    }

    /// Apply a path picked from the built-in picker into the current screen.
    pub(super) fn apply_picked_path(&mut self, path: PathBuf) {
        let text = path.to_string_lossy().into_owned();
        match self.screen {
            Screen::Source => self.source = TextInput::from_text(&text),
            Screen::Target => self.target = TextInput::from_text(&text),
            Screen::ShareFolder => self.share_folder = TextInput::from_text(&text),
            _ => {}
        }
        self.picker = None;
        self.status = None;
    }

    /// Visible row count inside the centered TUI picker overlay.
    pub fn picker_visible_rows(&self) -> usize {
        self.size.height.saturating_sub(11).max(3) as usize
    }

    pub(super) fn picker_key(&mut self, key: KeyEvent) -> Option<Command> {
        let visible = self.picker_visible_rows();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let mut chosen = None;
        let mut close = false;
        if let Some(picker) = self.picker.as_mut() {
            match key.code {
                KeyCode::Esc => close = true,
                KeyCode::Up => {
                    picker.move_selection(-1);
                    picker.ensure_visible(visible);
                }
                KeyCode::Down => {
                    picker.move_selection(1);
                    picker.ensure_visible(visible);
                }
                KeyCode::PageUp => {
                    picker.move_selection(-8);
                    picker.ensure_visible(visible);
                }
                KeyCode::PageDown => {
                    picker.move_selection(8);
                    picker.ensure_visible(visible);
                }
                KeyCode::Enter => {
                    chosen = picker.activate_selected();
                    picker.ensure_visible(visible);
                }
                KeyCode::Char('s') if ctrl && picker.mode().is_directory() => {
                    chosen = Some(picker.select_current_dir());
                }
                KeyCode::Char('h') if ctrl => {
                    picker.toggle_hidden();
                }
                KeyCode::Backspace => {
                    if picker.filter().is_empty() {
                        picker.go_parent();
                    } else {
                        picker.pop_filter();
                    }
                    picker.ensure_visible(visible);
                }
                KeyCode::Char(ch) if !ctrl && !alt => {
                    picker.push_filter(ch);
                    picker.ensure_visible(visible);
                }
                _ => {}
            }
        }
        if let Some(path) = chosen {
            self.apply_picked_path(path);
        } else if close {
            self.picker = None;
        }
        None
    }
}
