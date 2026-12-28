//! Mouse event handling against the shared hit regions.

use super::input::{click_cursor, enter_key, esc_key};
use super::*;

impl Model {
    /// Handle one mouse event (hit regions come from the shared layout).
    /// A click is a left-button press; the wheel scrolls lists.
    pub fn handle_mouse(&mut self, mouse: &MouseEvent) -> Option<Command> {
        let clicked = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        let at = Position {
            x: mouse.column,
            y: mouse.row,
        };
        let regions = self.regions();
        if self.confirm.is_some() {
            // The open modal intercepts every click: its Yes/No buttons
            // answer the dialog, anything else is ignored.
            if clicked && regions.confirm_yes.contains(at) {
                return self.resolve_confirm(true);
            }
            if clicked && regions.confirm_no.contains(at) {
                return self.resolve_confirm(false);
            }
            return None;
        }
        let picker_visible = self.picker_visible_rows();
        if let Some(picker) = self.picker.as_mut() {
            let visible = picker_visible;
            let modal_w = self.size.width.saturating_sub(6).min(76);
            let modal_h = self.size.height.saturating_sub(4).min(20);
            let mx = self.size.width.saturating_sub(modal_w) / 2;
            let my = self.size.height.saturating_sub(modal_h) / 2;
            let list_top = my + 4;
            let list_bottom = my + modal_h.saturating_sub(3);
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    picker.move_selection(-1);
                    picker.ensure_visible(visible);
                }
                MouseEventKind::ScrollDown => {
                    picker.move_selection(1);
                    picker.ensure_visible(visible);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if at.y >= list_top
                        && at.y < list_bottom
                        && at.x > mx
                        && at.x < mx + modal_w.saturating_sub(1)
                    {
                        let idx = picker.scroll() + (at.y - list_top) as usize;
                        if idx < picker.entries().len() {
                            let same = idx == picker.selected();
                            picker.select_index(idx);
                            if same && let Some(path) = picker.activate_selected() {
                                self.apply_picked_path(path);
                            }
                        }
                    } else if at.y == my + modal_h.saturating_sub(2) {
                        let btn_right = mx + modal_w.saturating_sub(2);
                        let cancel_rect = Rect::new(btn_right.saturating_sub(10), at.y, 10, 1);
                        let select_rect = Rect::new(btn_right.saturating_sub(24), at.y, 12, 1);
                        if cancel_rect.contains(at) {
                            self.picker = None;
                        } else if picker.mode().is_directory() && select_rect.contains(at) {
                            let path = picker.select_current_dir();
                            self.apply_picked_path(path);
                        }
                    }
                }
                _ => {}
            }
            return None;
        }
        match self.screen {
            Screen::Main if clicked => {
                if let Some(item) = regions.menu.iter().position(|r| r.contains(at)) {
                    self.main_selection = item;
                    return self.activate_main();
                }
                None
            }
            Screen::Source => {
                if clicked {
                    if regions.source_tabs[0].contains(at) {
                        self.switch_source_mode(SourceMode::Archive);
                    } else if regions.source_tabs[1].contains(at) {
                        self.switch_source_mode(SourceMode::Torrent);
                    } else if regions.source_tabs[2].contains(at) {
                        self.switch_source_mode(SourceMode::ShareCode);
                    } else if regions.browse.contains(at)
                        && self.source_mode != SourceMode::ShareCode
                    {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        click_cursor(&mut self.source, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.source_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.source_key(esc_key());
                    }
                }
                None
            }
            Screen::Target | Screen::Prefix => {
                if clicked {
                    if self.screen == Screen::Target && regions.browse.contains(at) {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        let input = if self.screen == Screen::Target {
                            &mut self.target
                        } else {
                            &mut self.prefix
                        };
                        click_cursor(input, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.form_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.form_key(esc_key());
                    }
                }
                None
            }
            Screen::Profiles => {
                if clicked {
                    if let Some(row) = regions.profile_rows.iter().position(|r| r.contains(at)) {
                        self.profile_selection = row;
                        return self.activate_profile(Action::Update);
                    } else if regions.secondary.contains(at) {
                        self.profiles_key(esc_key());
                    }
                }
                None
            }
            Screen::Options => {
                if clicked {
                    if let Some(row) = regions.option_rows.iter().position(|r| r.contains(at)) {
                        self.options_selection = row;
                        // Region rows and option rows are built from the same
                        // list, so the index is always valid.
                        let option = self.option_rows()[row];
                        if option.is_checkbox() {
                            self.toggle_option(option);
                        } else if let Some(input) = self.option_input_mut(option) {
                            // The text starts after the selection prefix and
                            // the row label.
                            click_cursor(
                                input,
                                &regions.option_rows[row],
                                mouse
                                    .column
                                    .saturating_sub(option_text_column(option) as u16),
                            );
                        }
                    } else if regions.primary.contains(at) {
                        return self.start_plan_or_check();
                    } else if regions.secondary.contains(at) {
                        return self.options_key(esc_key());
                    }
                }
                None
            }
            Screen::ShareFolder => {
                if clicked {
                    if regions.browse.contains(at) {
                        self.open_picker();
                    } else if regions.input.contains(at) {
                        click_cursor(&mut self.share_folder, &regions.input, mouse.column);
                    } else if regions.primary.contains(at) {
                        return self.share_folder_key(enter_key());
                    } else if regions.secondary.contains(at) {
                        return self.share_folder_key(esc_key());
                    }
                }
                None
            }
            Screen::ShareTree => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    self.share_scroll = (self.share_scroll + 1).min(self.max_share_scroll());
                    None
                }
                MouseEventKind::ScrollUp => {
                    self.share_scroll = self.share_scroll.saturating_sub(1);
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(row) = regions.share_rows.iter().position(|r| r.contains(at)) {
                        let index = self.share_scroll + row;
                        if index < self.share_entries.len() {
                            self.share_selection = index;
                            self.toggle_share_entry(index);
                        }
                        None
                    } else if regions.primary.contains(at) {
                        self.share_tree_key(enter_key())
                    } else if regions.secondary.contains(at) {
                        self.share_tree_key(esc_key())
                    } else {
                        None
                    }
                }
                _ => None,
            },
            Screen::ShareStatus => {
                if clicked && regions.secondary.contains(at) {
                    return self.share_status_key(esc_key());
                }
                None
            }
            Screen::Plan => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    if let Some(view) = &mut self.plan {
                        view.scroll += 1;
                    }
                    None
                }
                MouseEventKind::ScrollUp => {
                    if let Some(view) = &mut self.plan {
                        view.scroll = view.scroll.saturating_sub(1);
                    }
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if regions.plan_changes.contains(at) {
                        // The first row of the region is the section header.
                        if mouse.row > regions.plan_changes.y {
                            let row = self.plan_click_row(
                                regions.plan_changes,
                                mouse.row,
                                PlanSection::Changes,
                            );
                            if let Some(view) = &mut self.plan {
                                view.section = PlanSection::Changes;
                                view.selection = row;
                            }
                        }
                        None
                    } else if regions.plan_deletes.contains(at) {
                        if mouse.row > regions.plan_deletes.y {
                            let row = self.plan_click_row(
                                regions.plan_deletes,
                                mouse.row,
                                PlanSection::Deletions,
                            );
                            if let Some(view) = &mut self.plan {
                                view.section = PlanSection::Deletions;
                                view.selection = row;
                            }
                            self.toggle_keep_row(row);
                        }
                        None
                    } else if regions.primary.contains(at) {
                        self.start_run_or_confirm_deletion()
                    } else if regions.secondary.contains(at) {
                        self.screen = Screen::Options;
                        None
                    } else {
                        None
                    }
                }
                _ => None,
            },
            Screen::VerifyResult => {
                if clicked && regions.primary.contains(at) {
                    self.verify_result_key(enter_key())
                } else if clicked && regions.secondary.contains(at) {
                    self.verify_result_key(esc_key())
                } else {
                    None
                }
            }
            Screen::Result => {
                if clicked && regions.primary.contains(at) {
                    self.dismiss_result();
                }
                None
            }
            Screen::CompletionPrompt => {
                if clicked && regions.primary.contains(at) {
                    Some(Command::CleanWorkNow)
                } else if clicked && regions.secondary.contains(at) {
                    Some(Command::DeferWork)
                } else {
                    None
                }
            }
            Screen::Cleanup => {
                if clicked && regions.primary.contains(at) {
                    self.cleanup_confirm()
                } else if clicked && regions.secondary.contains(at) {
                    self.screen = Screen::Main;
                    None
                } else {
                    None
                }
            }
            Screen::Help => match mouse.kind {
                MouseEventKind::ScrollDown => {
                    self.help_scroll += 1;
                    None
                }
                MouseEventKind::ScrollUp => {
                    self.help_scroll = self.help_scroll.saturating_sub(1);
                    None
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if regions.secondary.contains(at) {
                        self.screen = Screen::Main;
                    }
                    None
                }
                _ => None,
            },
            Screen::Error => {
                if clicked && regions.primary.contains(at) {
                    self.error = None;
                    self.finish_flow();
                }
                None
            }
            _ => None,
        }
    }
}
