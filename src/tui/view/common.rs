//! Shared TUI rendering primitives: header, rows, buttons, status, and dialogs.

use super::*;

pub(super) fn screen_label(model: &Model) -> Option<String> {
    let action = match model.action() {
        Some(Action::Update) => "Update",
        Some(Action::Install) => "Install",
        Some(Action::Verify) => "Verify",
        None => "",
    };
    let label = match model.screen() {
        Screen::Main => return None,
        Screen::Source => "Source",
        Screen::Profiles => "Profiles",
        Screen::Target => "Target",
        Screen::Prefix => "Prefix",
        Screen::Options => {
            return Some(if action.is_empty() {
                "Options".to_string()
            } else {
                format!("Options ({action})")
            });
        }
        Screen::Working => "Working",
        Screen::Plan => "Plan",
        Screen::Result => "Result",
        Screen::CompletionPrompt => "Work data",
        Screen::Cleanup => "Cleanup",
        Screen::Help => "Help",
        Screen::ShareFolder => "Share folder",
        Screen::ShareTree => "Share exclusions",
        Screen::ShareStatus => "Share status",
        Screen::VerifyResult => "Verify result",
        Screen::Error => "Error",
    };
    Some(label.to_string())
}

pub(super) fn draw_header(model: &Model, frame: &mut Frame<'_>, width: u16) {
    let bar = Rect::new(0, 0, width, 1);
    frame.render_widget(Block::new().style(theme::BAR), bar);

    let mut spans = vec![
        Span::styled("▌ ", theme::TITLE_MARK),
        Span::styled("GameUP", theme::TITLE_BRAND),
    ];
    if let Some(screen) = screen_label(model) {
        spans.push(Span::styled("  ›  ", theme::TITLE_CRUMB));
        spans.push(Span::styled(screen, theme::TITLE_SCREEN));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), bar);

    if width >= 44 && model.screen() == Screen::Main {
        let right = Rect::new(width.saturating_sub(28), 0, 26, 1);
        frame.render_widget(
            Paragraph::new("selective folder updater")
                .style(theme::TITLE_CRUMB)
                .alignment(Alignment::Right),
            right,
        );
    }
}

/// Render one text row at `area`, clipped to it.
pub(super) fn render_row(frame: &mut Frame<'_>, area: Rect, text: &str, style: Style) {
    frame.render_widget(Paragraph::new(text.to_string()).style(style), area);
}

pub(super) fn render_centered_row(frame: &mut Frame<'_>, area: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(text.to_string())
            .style(style)
            .alignment(Alignment::Center),
        area,
    );
}

pub(super) fn render_button(frame: &mut Frame<'_>, area: Rect, label: &str, primary: bool) {
    let style = if primary {
        theme::BTN_PRIMARY
    } else {
        theme::BTN_SECONDARY
    };
    let text = if label.len() + 2 <= area.width as usize {
        format!(" {label} ")
    } else {
        label.to_string()
    };
    frame.render_widget(
        Paragraph::new(text)
            .style(style)
            .alignment(Alignment::Center),
        area,
    );
}

/// Place the text cursor at `column` inside a form input, clamped to it.
pub(super) fn place_cursor(frame: &mut Frame<'_>, input: Rect, column: usize, width: u16) {
    let x = (input.x + column as u16).min(width.saturating_sub(1));
    frame.set_cursor_position((x, input.y));
}

pub(super) fn draw_browse_button(frame: &mut Frame<'_>, regions: &Regions) {
    render_button(frame, regions.browse, "Browse", false);
}

pub(super) fn form_input_area(regions: &Regions, browse: bool) -> Rect {
    let mut input = regions.input;
    if browse {
        input.width = input.width.saturating_sub(regions.browse.width + 1);
    }
    input
}

pub(super) fn draw_buttons(model: &Model, frame: &mut Frame<'_>, regions: &Regions) {
    let (primary, secondary): (Option<&str>, Option<&str>) = match model.screen() {
        Screen::Source | Screen::Target | Screen::Prefix => (Some("Continue"), Some("Back")),
        Screen::Options | Screen::Plan => (Some("Start"), Some("Back")),
        Screen::Result | Screen::Error => (Some("OK"), None),
        Screen::CompletionPrompt => (Some("Clean now"), Some("Keep")),
        Screen::Cleanup => (Some("Clean now"), Some("Back")),
        Screen::Help => (None, Some("Back")),
        Screen::ShareFolder => (Some("List files"), Some("Back")),
        Screen::ShareTree => (Some("Start sharing"), Some("Back")),
        Screen::ShareStatus => (None, Some("Stop")),
        Screen::VerifyResult => {
            if model.verify_can_repair() {
                (Some("Repair"), Some("Back"))
            } else {
                (Some("OK"), None)
            }
        }
        _ => (None, None),
    };
    if let Some(label) = primary {
        render_button(frame, regions.primary, label, true);
    }
    if let Some(label) = secondary {
        render_button(frame, regions.secondary, label, false);
    }
}

pub(super) fn draw_status(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    if height == 0 {
        return;
    }
    let bar = Rect::new(0, height - 1, width, 1);
    let (text, style) = match model.status() {
        Some(msg) => (msg, theme::STATUS_TEXT),
        None => (
            hint(model.screen(), model.verify_can_repair()),
            theme::STATUS_BAR,
        ),
    };
    frame.render_widget(Block::new().style(style), bar);
    render_row(frame, bar, &format!(" {text}"), style);
}

pub(super) fn hint(screen: Screen, verify_can_repair: bool) -> &'static str {
    match screen {
        Screen::Main => "enter open · ↑↓/jk move · q quit · click row",
        Screen::Source => "enter continue · tab mode · ctrl+o browse · esc back",
        Screen::Target => "enter continue · ctrl+o browse · esc back",
        Screen::Prefix => "enter continue · esc back",
        Screen::Profiles => "enter update · v verify · esc back",
        Screen::Options => "space toggle · enter start · esc back",
        Screen::Working => "operation in progress · please wait",
        Screen::Plan => "tab section · space keep · enter start · esc back",
        Screen::Result => "enter/esc/q close",
        Screen::CompletionPrompt => "y clean now · n keep for later",
        Screen::Cleanup => "enter clean now · esc back",
        Screen::Help => "pgup/pgdn or wheel scroll · esc back",
        Screen::ShareFolder => "enter list files · ctrl+o browse · esc back",
        Screen::ShareTree => "space exclude/include · enter share · esc back",
        Screen::ShareStatus => "c copy share code · esc stop",
        Screen::VerifyResult if verify_can_repair => "enter/r repair · esc back",
        Screen::VerifyResult => "enter/esc close",
        Screen::Error => "enter/esc/q close",
    }
}

/// Confirmation modal: cleared 40x7 rounded card centred on the terminal, with
/// the warning text and Yes/No buttons on the model's exact hit regions.
pub(super) fn draw_confirm(confirm: &Confirm, frame: &mut Frame<'_>, regions: &Regions) {
    let my = regions.confirm_yes.y.saturating_sub(4);
    let mx = regions.confirm_yes.x.saturating_sub(6);
    let modal = Rect::new(mx, my, 40, 7);
    frame.render_widget(Clear, modal);

    let (title, body) = match confirm {
        Confirm::LowSpaceRisk => (
            "Low-space mode".to_string(),
            "Low-space mode is non-atomic: old files are removed before new \
             ones are written, and an interruption can leave the target \
             broken. Enable it?"
                .to_string(),
        ),
        Confirm::InstallReplace => (
            "Replace install?".to_string(),
            "The target directory exists and is not empty. Continue and \
             replace its contents?"
                .to_string(),
        ),
        Confirm::Deletion { count } => (
            "Delete files?".to_string(),
            format!(
                "{count} local file(s) are absent from the archive and will \
                 be deleted. Continue?"
            ),
        ),
        Confirm::Cleanup { count } => (
            "Clean deferred data?".to_string(),
            format!("Remove {count} deferred cleanup item(s) now?"),
        ),
    };

    frame.render_widget(
        Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(format!(" {title} "))
            .border_style(theme::MODAL_BORDER)
            .style(theme::MODAL_SURFACE),
        modal,
    );
    frame.render_widget(
        Paragraph::new(body)
            .style(theme::MODAL_SURFACE)
            .wrap(Wrap { trim: false }),
        Rect::new(mx + 2, my + 2, 36, 2),
    );
    render_button(frame, regions.confirm_yes, "Yes", true);
    render_button(frame, regions.confirm_no, "No", false);
}
