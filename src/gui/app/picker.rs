//! Built-in picker overlay state and destination routing.

use super::*;

impl GuiApp {
    pub fn picker(&self) -> Option<&PickerState> {
        self.picker.as_ref().map(|active| &active.state)
    }

    pub fn open_picker(&mut self, mode: PickerMode, hint: &str, destination: PickerDestination) {
        self.picker = Some(ActivePicker {
            state: PickerState::open(mode, hint),
            destination,
        });
    }

    pub fn cancel_picker(&mut self) {
        self.picker = None;
    }

    pub fn set_picker_filter(&mut self, filter: String) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.set_filter(filter);
        }
    }

    pub fn select_picker_index(&mut self, index: usize) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.select_index(index);
        }
    }

    pub fn move_picker_selection(&mut self, delta: isize) {
        if let Some(picker) = self.picker.as_mut() {
            picker.state.move_selection(delta);
        }
    }

    pub fn activate_picker_selection(&mut self) {
        let picked = self
            .picker
            .as_mut()
            .and_then(|picker| picker.state.activate_selected());
        if let Some(path) = picked {
            self.apply_picker_path(path);
        }
    }

    pub fn choose_picker_path(&mut self, path: PathBuf) {
        self.apply_picker_path(path);
    }

    pub fn choose_picker_directory(&mut self) {
        let path = self.picker.as_ref().and_then(|picker| {
            picker
                .state
                .mode()
                .is_directory()
                .then(|| picker.state.select_current_dir())
        });
        if let Some(path) = path {
            self.apply_picker_path(path);
        }
    }

    fn apply_picker_path(&mut self, path: PathBuf) {
        let Some(active) = self.picker.take() else {
            return;
        };
        let text = path.to_string_lossy().into_owned();
        match active.destination {
            PickerDestination::Source => self.state.set_source_text(text),
            PickerDestination::Target => self.state.set_target_text(text),
            PickerDestination::ShareFolder => self.state.set_share_folder_text(text),
        }
    }
}
