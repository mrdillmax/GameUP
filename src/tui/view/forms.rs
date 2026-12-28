//! TUI rendering for menu, forms, options, profiles, and share folder screens.

use super::*;

pub(super) fn draw_main(
    model: &Model,
    frame: &mut Frame<'_>,
    regions: &Regions,
    width: u16,
    height: u16,
) {
    // Subtle hairline framing below the menu area without overlapping hit regions.
    let divider_y = 3 + MENU_ITEMS.len() as u16 + 1;
    if divider_y + 1 < height.saturating_sub(2) {
        let rule = "─".repeat(width.saturating_sub(4) as usize);
        render_row(
            frame,
            Rect::new(2, divider_y, width.saturating_sub(4), 1),
            &rule,
            theme::BORDER_LINE,
        );
        render_centered_row(
            frame,
            Rect::new(2, divider_y + 1, width.saturating_sub(4), 1),
            "Selective ZIP updates · clean 7z/RAR reinstall · direct P2P folder sharing",
            theme::MUTED,
        );
    }

    render_centered_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        "Actions",
        theme::MUTED,
    );

    for (i, item) in MENU_ITEMS.iter().enumerate() {
        let selected = i == model.main_selection();
        let style = if selected {
            theme::SELECT
        } else {
            theme::SECONDARY
        };
        let text = if selected {
            format!("> {item}")
        } else {
            format!("  {item}")
        };
        render_centered_row(frame, regions.menu[i], &text, style);
    }
}

pub(super) fn draw_source(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let tabs = [
        ("[Archive]", model.source_mode() == SourceMode::Archive),
        ("[Torrent]", model.source_mode() == SourceMode::Torrent),
        ("[Share code]", model.source_mode() == SourceMode::ShareCode),
    ];
    for (i, (label, active)) in tabs.into_iter().enumerate() {
        let style = if active {
            theme::TAB_ACTIVE
        } else {
            theme::TAB_INACTIVE
        };
        frame.render_widget(
            Paragraph::new(label)
                .style(style)
                .alignment(Alignment::Center),
            regions.source_tabs[i],
        );
    }
    let description = match model.source_mode() {
        SourceMode::Archive => "Source: local archive (.zip, .7z, .rar)",
        SourceMode::Torrent => "Source: .torrent file or magnet URI",
        SourceMode::ShareCode => "Source: copyable share code (gameup://share/1/...)",
    };
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        description,
        theme::SECONDARY,
    );
    let browse = model.source_mode() != SourceMode::ShareCode;
    let input = form_input_area(regions, browse);
    render_row(frame, input, &model.source_text(), theme::INPUT);
    if browse {
        draw_browse_button(frame, regions);
    }
    place_cursor(frame, input, model.text_cursor(), width);
}

pub(super) fn draw_profiles(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Enter: open for update  ·  v: verify  ·  Esc: back",
        theme::MUTED,
    );
    if model.profiles().is_empty() {
        render_row(
            frame,
            Rect::new(2, 3, body_width, 1),
            "No saved profiles. Save one with `gameup profile save ...`.",
            theme::MUTED,
        );
        return;
    }
    for (i, profile) in model
        .profiles()
        .iter()
        .take(regions.profile_rows.len())
        .enumerate()
    {
        let selected = i == model.profile_selection();
        let prefix = if selected { "> " } else { "  " };
        let text = format!(
            "{prefix}{}  {}  →  {}",
            profile.name,
            profile.source.text(),
            profile.target_dir.display()
        );
        render_row(
            frame,
            regions.profile_rows[i],
            &text,
            if selected {
                theme::SELECT
            } else {
                theme::PLAIN
            },
        );
    }
}

pub(super) fn draw_input_form(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let label = if model.screen() == Screen::Target {
        "Target: directory to install into or update"
    } else {
        "Prefix (optional): keep only entries under this prefix"
    };
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        label,
        theme::SECONDARY,
    );
    let text = if model.screen() == Screen::Target {
        model.target_text()
    } else {
        model.prefix_text()
    };
    let browse = model.screen() == Screen::Target;
    let input = form_input_area(regions, browse);
    render_row(frame, input, &text, theme::INPUT);
    if browse {
        draw_browse_button(frame, regions);
    }
    place_cursor(frame, input, model.text_cursor(), width);
}

pub(super) fn option_checked(options: &OptionsState, row: OptionRow) -> bool {
    match row {
        OptionRow::ForceReinstall => options.force_reinstall,
        OptionRow::Manifest => options.manifest,
        OptionRow::History => options.history,
        OptionRow::DeleteOrphans => options.delete_orphans,
        OptionRow::LowSpace => options.low_space,
        OptionRow::Dht => options.dht,
        OptionRow::Lsd => options.lsd,
        _ => false,
    }
}

pub(super) fn draw_options(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let rows = model.option_rows();
    let filter_active = !model
        .option_text(OptionRow::IncludeFilters)
        .trim()
        .is_empty()
        || !model
            .option_text(OptionRow::ExcludeFilters)
            .trim()
            .is_empty();
    if filter_active {
        render_row(
            frame,
            Rect::new(2, 2, width.saturating_sub(4), 1),
            &format!("Warning: {}", crate::filter::PARTIAL_WARNING),
            theme::BADGE_WARN,
        );
    } else {
        render_row(
            frame,
            Rect::new(2, 2, width.saturating_sub(4), 1),
            "Options",
            theme::MUTED,
        );
    }
    for (i, row) in rows.iter().enumerate() {
        let selected = i == model.options_selection();
        let prefix = if selected { "> " } else { "  " };
        let row_style = if selected {
            theme::SELECT
        } else {
            theme::PLAIN
        };
        let area = regions.option_rows[i];
        if row.is_checkbox() {
            let checked = option_checked(model.options(), *row);
            let mark = if checked { "[x]" } else { "[ ]" };
            let mark_style = if selected {
                theme::SELECT
            } else if checked {
                theme::BADGE_OK
            } else {
                theme::MUTED
            };
            let line = Line::from(vec![
                Span::styled(prefix, row_style),
                Span::styled(mark, mark_style),
                Span::styled(format!(" {}", row.label()), row_style),
            ]);
            frame.render_widget(Paragraph::new(line).style(row_style), area);
        } else {
            let value = model.option_text(*row);
            let value_style = if selected {
                theme::SELECT
            } else {
                theme::INPUT
            };
            let line = Line::from(vec![
                Span::styled(format!("{prefix}{}: ", row.label()), row_style),
                Span::styled(value, value_style),
            ]);
            frame.render_widget(Paragraph::new(line).style(row_style), area);
        }
    }
    // Text rows edit a field: show the caret where the value starts.
    if let Some(row) = rows
        .get(model.options_selection())
        .filter(|row| row.is_text())
    {
        let input = regions.option_rows[model.options_selection()];
        let column = option_text_column(*row) + model.text_cursor();
        place_cursor(frame, input, column, width);
    }
}

pub(super) fn draw_share_folder(
    model: &Model,
    frame: &mut Frame<'_>,
    regions: &Regions,
    width: u16,
) {
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        "Folder to share directly (no temporary copy is made)",
        theme::SECONDARY,
    );
    let input = form_input_area(regions, true);
    render_row(frame, input, &model.share_folder_text(), theme::INPUT);
    draw_browse_button(frame, regions);
    place_cursor(frame, input, model.text_cursor(), width);
}
