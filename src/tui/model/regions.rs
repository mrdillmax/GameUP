//! Terminal geometry and model-derived mouse hit regions.

use super::*;

impl Model {
    /// Mouse hit-test regions for the current screen and terminal size.
    pub fn regions(&self) -> Regions {
        let w = self.size.width;
        let h = self.size.height;
        let body_w = w.saturating_sub(4);
        let filtered = self
            .plan
            .as_ref()
            .and_then(|view| view.outcome.plan())
            .is_some_and(|plan| plan.filters.is_active());
        let has_sha256 = self
            .plan
            .as_ref()
            .and_then(|view| view.outcome.sha256())
            .is_some();
        let plan_top = 3u16 + if filtered { 2 } else { 0 } + if has_sha256 { 1 } else { 0 };
        let plan_h = h.saturating_sub(2).saturating_sub(plan_top);
        let plan_half = plan_h / 2;
        let mx = w.saturating_sub(40) / 2;
        let my = h.saturating_sub(7) / 2;
        Regions {
            menu: (0..MENU_ITEMS.len())
                .map(|i| Rect::new(2, 3 + i as u16, body_w, 1))
                .collect(),
            source_tabs: [
                Rect::new(2, 1, 12, 1),
                Rect::new(15, 1, 12, 1),
                Rect::new(28, 1, 12, 1),
            ],
            input: Rect::new(2, 3, body_w, 1),
            browse: Rect::new(w.saturating_sub(13), 3, 11, 1),
            option_rows: (0..self.option_rows().len() as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            share_rows: (0..self.share_visible_rows().min(self.share_entries.len()) as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            profile_rows: (0..self
                .profiles
                .len()
                .min(self.size.height.saturating_sub(5) as usize)
                as u16)
                .map(|i| Rect::new(2, 3 + i, body_w, 1))
                .collect(),
            plan_changes: Rect::new(2, plan_top, body_w, plan_half),
            plan_deletes: Rect::new(2, plan_top + plan_half, body_w, plan_h - plan_half),
            primary: Rect::new(w.saturating_sub(12), h.saturating_sub(2), 10, 1),
            secondary: Rect::new(w.saturating_sub(24), h.saturating_sub(2), 10, 1),
            confirm_yes: Rect::new(mx + 6, my + 4, 12, 1),
            confirm_no: Rect::new(mx + 22, my + 4, 12, 1),
        }
    }

    /// Cursor position of the text input the current screen edits, so the
    /// view can draw the caret. 0 when the screen has no active text input.
    pub fn text_cursor(&self) -> usize {
        match self.screen {
            Screen::Source => self.source.cursor,
            Screen::Target => self.target.cursor,
            Screen::Prefix => self.prefix.cursor,
            Screen::ShareFolder => self.share_folder.cursor,
            Screen::Options => {
                let rows = self.option_rows();
                rows.get(self.options_selection)
                    .and_then(|row| self.option_input(*row))
                    .map_or(0, |input| input.cursor)
            }
            _ => 0,
        }
    }
}
