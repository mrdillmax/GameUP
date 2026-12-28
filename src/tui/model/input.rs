//! Single-line text input state and key-editing helpers.

use super::*;

/// Single-line text input with a cursor, safe for multi-byte Unicode
/// (characters are stored as `char`s).
#[derive(Debug, Clone, Default)]
pub(super) struct TextInput {
    pub(super) chars: Vec<char>,
    pub(super) cursor: usize,
}

/// Apply a text-editing key to `input`; navigation keys (Esc/Enter/Tab) are
/// handled by the caller before this runs. Ctrl/Alt-modified characters are
/// ignored so shortcuts never leak into text.
pub(super) fn apply_text_key(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            input.insert(ch)
        }
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.left(),
        KeyCode::Right => input.right(),
        KeyCode::Home => input.home(),
        KeyCode::End => input.end(),
        _ => {}
    }
}

/// Place a text-input cursor from a click column inside `rect`.
pub(super) fn click_cursor(input: &mut TextInput, rect: &Rect, column: u16) {
    input.set_cursor(column.saturating_sub(rect.x) as usize);
}

pub(super) fn parse_u32_input(input: &TextInput, name: &str) -> Result<u32, String> {
    let text = input.text();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(0)
    } else {
        trimmed
            .parse::<u32>()
            .map_err(|_| format!("{name} must be a non-negative integer"))
    }
}

pub(super) fn apply_digit_key(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char(ch)
            if ch.is_ascii_digit()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            input.insert(ch)
        }
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.left(),
        KeyCode::Right => input.right(),
        KeyCode::Home => input.home(),
        KeyCode::End => input.end(),
        _ => {}
    }
}

/// Synthetic Enter key event: clicking a form/button that stands for Enter
/// must behave exactly like pressing it.
pub(super) fn enter_key() -> KeyEvent {
    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

/// Synthetic Esc key event, for the same reason as [`enter_key`].
pub(super) fn esc_key() -> KeyEvent {
    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

impl TextInput {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn from_text(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let cursor = chars.len();
        Self { chars, cursor }
    }

    pub(super) fn insert(&mut self, ch: char) {
        self.chars.insert(self.cursor, ch);
        self.cursor += 1;
    }

    pub(super) fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub(super) fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    pub(super) fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub(super) fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub(super) fn home(&mut self) {
        self.cursor = 0;
    }

    pub(super) fn end(&mut self) {
        self.cursor = self.chars.len();
    }

    /// Move the cursor to `pos`, clamped to the text length (mouse clicks).
    pub(super) fn set_cursor(&mut self, pos: usize) {
        self.cursor = pos.min(self.chars.len());
    }

    pub(super) fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub(super) fn text(&self) -> String {
        self.chars.iter().collect()
    }
}
