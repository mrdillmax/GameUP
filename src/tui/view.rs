//! ratatui rendering of the TUI model (SPEC C6).
//!
//! Geometry comes exclusively from [`Model::regions`], the same regions the
//! model hit-tests mouse clicks against, so what the user sees is exactly
//! what is clickable. This module draws; it never changes state.

use crate::diff::ChangeReason;
use crate::format::{human, human_signed};
use crate::picker::PickerState;
use crate::share::ShareChangeReason;
use crate::tui::model::{
    Action, Confirm, HELP_LINES, MENU_ITEMS, Model, OptionRow, OptionsState, PlanOutcome,
    PlanSection, Regions, Screen, SourceMode, WorkPhase, option_text_column,
};
use crate::tui::theme;
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

/// Draw one frame of `model`.
pub fn draw(model: &Model, frame: &mut Frame<'_>) {
    let area = frame.area();
    let width = area.width;
    let height = area.height;
    let regions = model.regions();

    // Paint a unified graphite canvas behind every screen.
    frame.render_widget(Block::new().style(theme::BASE), area);
    draw_header(model, frame, width);

    match model.screen() {
        Screen::Main => draw_main(model, frame, &regions, width, height),
        Screen::Source => draw_source(model, frame, &regions, width),
        Screen::Profiles => draw_profiles(model, frame, &regions, width),
        Screen::Target | Screen::Prefix => draw_input_form(model, frame, &regions, width),
        Screen::Options => draw_options(model, frame, &regions, width),
        Screen::Working => draw_working(model, frame, width, height),
        Screen::Plan => draw_plan(model, frame, &regions, width, height),
        Screen::Result => draw_result(model, frame, width, height),
        Screen::CompletionPrompt => draw_completion_prompt(frame, width),
        Screen::Cleanup => draw_cleanup(model, frame, width, height),
        Screen::Help => draw_help(model, frame, width, height),
        Screen::ShareFolder => draw_share_folder(model, frame, &regions, width),
        Screen::ShareTree => draw_share_tree(model, frame, &regions, width),
        Screen::ShareStatus => draw_share_status(model, frame, width, height),
        Screen::VerifyResult => draw_verify_result(model, frame, width, height),
        Screen::Error => draw_error(model, frame, width, height),
    }

    draw_buttons(model, frame, &regions);
    draw_status(model, frame, width, height);

    if let Some(confirm) = model.confirm() {
        draw_confirm(confirm, frame, &regions);
    }
    if let Some(picker) = model.picker() {
        draw_picker(picker, model.picker_visible_rows(), frame, width, height);
    }
}

fn screen_label(model: &Model) -> Option<String> {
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

fn draw_header(model: &Model, frame: &mut Frame<'_>, width: u16) {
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
fn render_row(frame: &mut Frame<'_>, area: Rect, text: &str, style: Style) {
    frame.render_widget(Paragraph::new(text.to_string()).style(style), area);
}

fn render_centered_row(frame: &mut Frame<'_>, area: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(text.to_string())
            .style(style)
            .alignment(Alignment::Center),
        area,
    );
}

fn render_button(frame: &mut Frame<'_>, area: Rect, label: &str, primary: bool) {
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
fn place_cursor(frame: &mut Frame<'_>, input: Rect, column: usize, width: u16) {
    let x = (input.x + column as u16).min(width.saturating_sub(1));
    frame.set_cursor_position((x, input.y));
}

fn draw_browse_button(frame: &mut Frame<'_>, regions: &Regions) {
    render_button(frame, regions.browse, "Browse", false);
}

fn form_input_area(regions: &Regions, browse: bool) -> Rect {
    let mut input = regions.input;
    if browse {
        input.width = input.width.saturating_sub(regions.browse.width + 1);
    }
    input
}

fn draw_main(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16, height: u16) {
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

fn draw_source(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

fn draw_profiles(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

fn draw_input_form(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

fn option_checked(options: &OptionsState, row: OptionRow) -> bool {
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

fn draw_options(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

fn draw_working(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let working = model.working();
    let phase = match working.phase {
        WorkPhase::Planning => "Planning...",
        WorkPhase::Running => "Running...",
    };
    let status = match &working.status_line {
        Some(line) => format!("{phase} - {line}"),
        None => phase.to_string(),
    };
    render_row(
        frame,
        Rect::new(2, 1, width.saturating_sub(4), 1),
        &status,
        theme::HEADER,
    );

    let label = working.progress_label();
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        &label,
        theme::SECONDARY,
    );

    // Smooth amber gauge bar.
    let bar_width = width.saturating_sub(4).min(64) as usize;
    let ratio = working.ratio();
    let filled = ((ratio * bar_width as f64) as usize).min(bar_width);
    let bar_line = Line::from(vec![
        Span::styled("━".repeat(filled), theme::GAUGE_FILLED),
        Span::styled("─".repeat(bar_width - filled), theme::GAUGE_EMPTY),
    ]);
    frame.render_widget(
        Paragraph::new(bar_line),
        Rect::new(2, 3, width.saturating_sub(4), 1),
    );

    if let Some(current) = &working.current_file {
        render_row(
            frame,
            Rect::new(2, 4, width.saturating_sub(4), 1),
            &format!("current: {current}"),
            theme::MUTED,
        );
    }

    // Bounded event log, newest lines at the bottom.
    let log_top = 6u16;
    let log_height = height.saturating_sub(log_top + 2);
    let lines: Vec<&String> = working.log.iter().collect();
    let start = lines.len().saturating_sub(log_height as usize);
    for (i, line) in lines[start..].iter().enumerate() {
        render_row(
            frame,
            Rect::new(2, log_top + i as u16, width.saturating_sub(4), 1),
            line,
            theme::SECONDARY,
        );
    }
}

fn draw_plan(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16, height: u16) {
    let Some(view) = model.plan_view() else {
        return;
    };
    let body_width = width.saturating_sub(4);

    match &view.outcome {
        PlanOutcome::TorrentNonZip { message } => {
            frame.render_widget(
                Paragraph::new(message.clone())
                    .style(theme::SECONDARY)
                    .wrap(Wrap { trim: false }),
                Rect::new(2, 1, body_width, height.saturating_sub(3)),
            );
            return;
        }
        PlanOutcome::Reinstall {
            plan: _,
            format,
            reason,
        } => {
            render_row(
                frame,
                Rect::new(2, 1, body_width, 1),
                &format!("Full reinstall ({format}): {reason}"),
                theme::HEADER,
            );
        }
        PlanOutcome::Selective { .. } => {
            let plan = view.outcome.plan().expect("selective plan");
            render_row(
                frame,
                Rect::new(2, 1, body_width, 1),
                &format!(
                    "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
                    plan.new_files(),
                    plan.modified_files(),
                    plan.delete_files.len(),
                    plan.unchanged_count,
                    plan.total_archive_entries,
                    human(plan.archive_size)
                ),
                theme::HEADER,
            );
        }
        PlanOutcome::Share(share) => {
            render_row(
                frame,
                Rect::new(2, 1, body_width, 1),
                &format!(
                    "Share {}: {} file(s) to write, {} deleted, {} unchanged ({} file(s), {})",
                    share.meta.name,
                    share.changed.len(),
                    share.delete_list.files.len(),
                    share.unchanged_count,
                    share.meta.files.len(),
                    human(share.meta.total_size)
                ),
                theme::HEADER,
            );
            let mut disk = format!(
                "Disk impact: net {} (temporary peak {}) - {} piece(s) to download ({}), {} reused",
                human_signed(share.disk_accounting.net_change_bytes),
                human(share.disk_accounting.temporary_peak_bytes),
                share.pieces_needed.len(),
                human(share.bytes_to_download),
                share.pieces_reused
            );
            if share.history_enabled {
                disk.push_str(&format!(" - history {}", human(share.history_bytes)));
            }
            if let (Some(free), Some(total)) = (share.free_disk_bytes, share.disk_total_bytes) {
                disk.push_str(&format!(" - {free} free of {total} on target"));
            }
            render_row(
                frame,
                Rect::new(2, 2, body_width, 1),
                &disk,
                theme::SECONDARY,
            );
            render_row(
                frame,
                Rect::new(2, 3, body_width, 1),
                &format!("SHA-256 fingerprint: {}", share.meta.sha256),
                theme::MUTED,
            );

            let changes: Vec<Line<'static>> = share
                .changed
                .iter()
                .map(|change| {
                    let (tag, tag_style) = match change.reason {
                        ShareChangeReason::Missing => ("NEW", theme::BADGE_OK),
                        _ => ("MODIFIED", theme::BADGE_WARN),
                    };
                    Line::from(vec![
                        Span::styled(tag.to_string(), tag_style),
                        Span::styled(
                            format!(" {} ({})", change.path.display(), human(change.size)),
                            theme::PLAIN,
                        ),
                    ])
                })
                .collect();
            let changes_selected = (view.section == PlanSection::Changes)
                .then_some(view.selection)
                .filter(|&i| i < changes.len());
            render_styled_list(
                frame,
                regions.plan_changes,
                &format!("Changes ({}) - Tab: switch to deletions", changes.len()),
                &changes,
                changes_selected,
                view.scroll,
            );
            let deletes: Vec<Line<'static>> = share
                .delete_list
                .files
                .iter()
                .map(|path| {
                    let kept = model.keep_selection().contains(path);
                    let (mark, style) = if kept {
                        ("[x]", theme::BADGE_OK)
                    } else {
                        ("[ ]", theme::BADGE_ERR)
                    };
                    Line::from(vec![
                        Span::styled(mark.to_string(), style),
                        Span::styled(format!(" {}", path.display()), theme::PLAIN),
                    ])
                })
                .collect();
            let deletes_selected = (view.section == PlanSection::Deletions)
                .then_some(view.selection)
                .filter(|&i| i < deletes.len());
            render_styled_list(
                frame,
                regions.plan_deletes,
                &format!("Deletions ({}) - Space: keep", deletes.len()),
                &deletes,
                deletes_selected,
                view.scroll,
            );
            return;
        }
    }

    if let Some(plan) = view.outcome.plan() {
        let filtered = plan.filters.is_active();
        if filtered {
            render_row(
                frame,
                Rect::new(2, 2, body_width, 1),
                &format!("Filters: {}", plan.filters.describe()),
                theme::SECONDARY,
            );
            render_row(
                frame,
                Rect::new(2, 3, body_width, 1),
                &format!("Warning: {}", crate::filter::PARTIAL_WARNING),
                theme::BADGE_WARN,
            );
        }
        let disk_row = if filtered { 4 } else { 2 };
        let mut disk = format!(
            "Disk impact: net {} (temporary peak {})",
            human_signed(plan.disk_accounting.net_change_bytes),
            human(plan.disk_accounting.temporary_peak_bytes)
        );
        if plan.history_enabled {
            disk.push_str(&format!(" - history {}", human(plan.history_bytes)));
        }
        if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
            disk.push_str(&format!(" - {free} free of {total} on target"));
        }
        render_row(
            frame,
            Rect::new(2, disk_row, body_width, 1),
            &disk,
            theme::SECONDARY,
        );
        if let Some(sha256) = plan.archive_sha256.as_deref() {
            render_row(
                frame,
                Rect::new(2, disk_row + 1, body_width, 1),
                &format!("SHA-256 fingerprint: {sha256}"),
                theme::MUTED,
            );
        }
    }

    let plan = match view.outcome.plan() {
        Some(plan) => plan,
        None => return,
    };

    // Changes list (top half).
    let changes: Vec<Line<'static>> = plan
        .changed
        .iter()
        .map(|change| {
            let (tag, tag_style) = match change.reason {
                ChangeReason::Missing => ("NEW", theme::BADGE_OK),
                _ => ("MODIFIED", theme::BADGE_WARN),
            };
            Line::from(vec![
                Span::styled(tag.to_string(), tag_style),
                Span::styled(
                    format!(
                        " {} ({})",
                        change.path.display(),
                        human(change.uncompressed_size)
                    ),
                    theme::PLAIN,
                ),
            ])
        })
        .collect();
    let changes_selected = (view.section == PlanSection::Changes)
        .then_some(view.selection)
        .filter(|&i| i < changes.len());
    render_styled_list(
        frame,
        regions.plan_changes,
        &format!("Changes ({}) - Tab: switch to deletions", changes.len()),
        &changes,
        changes_selected,
        view.scroll,
    );

    // Deletions list (bottom half) with keep marks.
    let deletes: Vec<Line<'static>> = plan
        .delete_files
        .iter()
        .map(|path| {
            let kept = model.keep_selection().contains(path);
            let (mark, style) = if kept {
                ("[x]", theme::BADGE_OK)
            } else {
                ("[ ]", theme::BADGE_ERR)
            };
            Line::from(vec![
                Span::styled(mark.to_string(), style),
                Span::styled(format!(" {}", path.display()), theme::PLAIN),
            ])
        })
        .collect();
    let deletes_selected = (view.section == PlanSection::Deletions)
        .then_some(view.selection)
        .filter(|&i| i < deletes.len());
    render_styled_list(
        frame,
        regions.plan_deletes,
        &format!("Deletions ({}) - Space: keep", deletes.len()),
        &deletes,
        deletes_selected,
        view.scroll,
    );
}

/// Render a header row plus a scrolled, selectable list of styled lines.
fn render_styled_list(
    frame: &mut Frame<'_>,
    area: Rect,
    header: &str,
    rows: &[Line<'static>],
    selected: Option<usize>,
    scroll: usize,
) {
    if area.height == 0 {
        return;
    }
    render_row(
        frame,
        Rect::new(area.x, area.y, area.width, 1),
        header,
        theme::BAR,
    );
    let body_height = area.height.saturating_sub(1) as usize;
    let start = scroll.min(rows.len().saturating_sub(body_height));
    for (i, row) in rows.iter().enumerate().skip(start).take(body_height) {
        let is_selected = selected == Some(i);
        let row_area = Rect::new(area.x, area.y + 1 + (i - start) as u16, area.width, 1);
        if is_selected {
            let mut spans = vec![Span::styled("> ", theme::SELECT)];
            for span in &row.spans {
                spans.push(Span::styled(span.content.clone(), theme::SELECT));
            }
            frame.render_widget(
                Paragraph::new(Line::from(spans)).style(theme::SELECT),
                row_area,
            );
        } else {
            let mut spans = vec![Span::styled("  ", theme::PLAIN)];
            spans.extend(row.spans.clone());
            frame.render_widget(
                Paragraph::new(Line::from(spans)).style(theme::PLAIN),
                row_area,
            );
        }
    }
}

fn draw_share_folder(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

fn draw_share_tree(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Everything is selected by default. Space unchecks an entry to exclude it from the share.",
        theme::SECONDARY,
    );
    render_row(
        frame,
        Rect::new(2, 2, body_width, 1),
        &format!(
            "{} entr(ies), {} excluded",
            model.share_entries().len(),
            model.share_excluded().len()
        ),
        theme::MUTED,
    );
    let visible = regions.share_rows.len();
    let start = model
        .share_scroll()
        .min(model.share_entries().len().saturating_sub(visible));
    for (offset, entry) in model
        .share_entries()
        .iter()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let index = start + offset;
        let selected = index == model.share_selection();
        let excluded = model
            .share_excluded()
            .contains(std::path::Path::new(&entry.path));
        let mark = if excluded { "[ ]" } else { "[x]" };
        let kind = if entry.is_dir { "dir" } else { "file" };
        let size = if entry.is_dir {
            String::new()
        } else {
            format!(" ({})", human(entry.size))
        };
        let row_style = if selected {
            theme::SELECT
        } else {
            theme::PLAIN
        };
        let mark_style = if selected {
            theme::SELECT
        } else if excluded {
            theme::MUTED
        } else {
            theme::BADGE_OK
        };
        let prefix = if selected { "> " } else { "  " };
        let line = Line::from(vec![
            Span::styled(prefix, row_style),
            Span::styled(mark, mark_style),
            Span::styled(format!(" {kind} {}{size}", entry.path), row_style),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(row_style),
            regions.share_rows[offset],
        );
    }
}

fn draw_share_status(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let body_width = width.saturating_sub(4);
    let Some(info) = model.share_info() else {
        render_row(
            frame,
            Rect::new(2, 1, body_width, 1),
            "Preparing share...",
            theme::SECONDARY,
        );
        return;
    };
    let rows = [
        ("Share name: ", info.name.clone(), theme::PLAIN),
        ("Share code: ", info.code.clone(), theme::INPUT),
        ("Info-hash: ", info.info_hash.clone(), theme::SECONDARY),
        ("Peer address: ", info.peer.clone(), theme::SECONDARY),
        ("SHA-256 fingerprint: ", info.sha256.clone(), theme::MUTED),
        (
            "Content: ",
            format!(
                "{} file(s), {} ({} pieces x {})",
                info.files,
                human(info.total_size),
                info.num_pieces,
                human(info.piece_length)
            ),
            theme::SECONDARY,
        ),
    ];
    let status_line = match model.share_status() {
        Some(st) => format!(
            "Seeding: {} peer(s) connected | uploaded {} | state {}",
            st.peers,
            human(st.uploaded),
            st.state
        ),
        None => "Seeding: waiting for status...".into(),
    };
    let mut lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, v, style)| {
            Line::from(vec![Span::styled(k, theme::MUTED), Span::styled(v, style)])
        })
        .collect();
    lines.push(Line::raw(""));
    lines.push(Line::styled(status_line, theme::BADGE_OK));
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Give the other person the one-line share code (press c to copy it).",
        theme::MUTED,
    ));
    let area = Rect::new(2, 1, body_width, height.saturating_sub(4));
    frame.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_verify_result(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let Some(report) = model.verify_report() else {
        return;
    };
    let body_width = width.saturating_sub(4);
    let (header, header_style) = if report.is_clean() {
        let msg = if model.verify_repaired() {
            format!(
                "Repaired: {} file(s) verified, target is clean.",
                report.checked_files
            )
        } else {
            format!(
                "OK: {} file(s) verified, target is clean.",
                report.checked_files
            )
        };
        (msg, theme::BADGE_OK)
    } else if model.verify_repaired() {
        (
            format!(
                "Repair left {} problem(s) in {} checked file(s):",
                report.problem_count(),
                report.checked_files
            ),
            theme::BADGE_WARN,
        )
    } else {
        (
            format!(
                "Verification found {} problem(s) in {} checked file(s):",
                report.problem_count(),
                report.checked_files
            ),
            theme::BADGE_WARN,
        )
    };
    render_row(frame, Rect::new(2, 1, body_width, 1), &header, header_style);
    let problems: Vec<Line<'static>> = report
        .problems
        .iter()
        .map(|problem| {
            Line::from(vec![
                Span::styled(format!("{:<7}", problem.label()), theme::BADGE_ERR),
                Span::styled(
                    format!(" {} ({})", problem.path().display(), problem.detail()),
                    theme::PLAIN,
                ),
            ])
        })
        .collect();
    render_styled_list(
        frame,
        Rect::new(2, 3, body_width, height.saturating_sub(5)),
        "Problems - Enter: repair",
        &problems,
        None,
        0,
    );
}

fn draw_result(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let Some(result) = model.result() else { return };
    render_row(
        frame,
        Rect::new(2, 1, width.saturating_sub(4), 1),
        &result.title,
        theme::BADGE_OK,
    );
    frame.render_widget(
        Paragraph::new(result.lines.join("\n"))
            .style(theme::SECONDARY)
            .wrap(Wrap { trim: false }),
        Rect::new(2, 3, width.saturating_sub(4), height.saturating_sub(5)),
    );
}

fn draw_completion_prompt(frame: &mut Frame<'_>, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Temporary work data from this run:",
        theme::HEADER,
    );
    render_row(
        frame,
        Rect::new(2, 2, body_width, 1),
        "Clean it now, or keep it for later cleanup?",
        theme::SECONDARY,
    );
    render_row(
        frame,
        Rect::new(2, 3, body_width, 1),
        "y = clean now   n = keep for later",
        theme::MUTED,
    );
}

fn draw_cleanup(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Deferred cleanup items:",
        theme::HEADER,
    );
    let items = model.cleanup_items();
    if items.is_empty() {
        render_row(
            frame,
            Rect::new(2, 3, body_width, 1),
            "No deferred cleanup data.",
            theme::MUTED,
        );
        return;
    }
    let visible = height.saturating_sub(5) as usize;
    for (i, item) in items.iter().take(visible).enumerate() {
        render_row(
            frame,
            Rect::new(2, 3 + i as u16, body_width, 1),
            &format!("  {}", item.display()),
            theme::SECONDARY,
        );
    }
}

fn draw_help(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let visible = height.saturating_sub(3) as usize;
    let start = model
        .help_scroll()
        .min(HELP_LINES.len().saturating_sub(visible));
    for (i, line) in HELP_LINES.iter().skip(start).take(visible).enumerate() {
        let style = if line.ends_with(':') {
            theme::HEADER
        } else {
            theme::SECONDARY
        };
        render_row(
            frame,
            Rect::new(2, 1 + i as u16, width.saturating_sub(4), 1),
            line,
            style,
        );
    }
}

fn draw_error(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    render_row(
        frame,
        Rect::new(2, 1, width.saturating_sub(4), 1),
        "Error",
        theme::BADGE_ERR,
    );
    if let Some(message) = model.error_text() {
        frame.render_widget(
            Paragraph::new(message.to_string())
                .style(theme::SECONDARY)
                .wrap(Wrap { trim: false }),
            Rect::new(2, 3, width.saturating_sub(4), height.saturating_sub(5)),
        );
    }
}

fn draw_buttons(model: &Model, frame: &mut Frame<'_>, regions: &Regions) {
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

fn draw_status(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

fn hint(screen: Screen, verify_can_repair: bool) -> &'static str {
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

/// File/folder picker overlay. Its row and footer geometry matches the mouse
/// hit-testing in `Model::handle_mouse`.
fn draw_picker(
    picker: &PickerState,
    visible_rows: usize,
    frame: &mut Frame<'_>,
    width: u16,
    height: u16,
) {
    let modal_w = width.saturating_sub(6).min(76);
    let modal_h = height.saturating_sub(4).min(20);
    let mx = width.saturating_sub(modal_w) / 2;
    let my = height.saturating_sub(modal_h) / 2;
    let modal = Rect::new(mx, my, modal_w, modal_h);
    frame.render_widget(Clear, modal);
    frame.render_widget(
        Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(format!(" {} ", picker.mode().title()))
            .border_style(theme::MODAL_BORDER)
            .style(theme::MODAL_SURFACE),
        modal,
    );
    let inner_w = modal_w.saturating_sub(4);
    render_row(
        frame,
        Rect::new(mx + 2, my + 1, inner_w, 1),
        &picker.dir().display().to_string(),
        theme::MUTED,
    );
    render_row(
        frame,
        Rect::new(mx + 2, my + 2, inner_w, 1),
        &format!("Filter: {}  ·  Ctrl+H: hidden", picker.filter()),
        theme::INPUT,
    );
    if let Some(error) = picker.error() {
        render_row(
            frame,
            Rect::new(mx + 2, my + 3, inner_w, 1),
            error,
            theme::BADGE_WARN,
        );
    }

    let list_top = my + 4;
    let list_bottom = my + modal_h.saturating_sub(3);
    let start = picker.scroll();
    let rows = visible_rows.min(list_bottom.saturating_sub(list_top) as usize);
    for (offset, entry) in picker.entries().iter().skip(start).take(rows).enumerate() {
        let selected = start + offset == picker.selected();
        let (name, style) = if entry.is_parent {
            ("../".to_owned(), theme::SECONDARY)
        } else if entry.is_dir {
            (format!("{}/", entry.name), theme::TAB_ACTIVE)
        } else {
            (
                format!("{}  ·  {}", entry.name, human(entry.size)),
                theme::PLAIN,
            )
        };
        let style = if selected { theme::SELECT } else { style };
        let prefix = if selected { "> " } else { "  " };
        render_row(
            frame,
            Rect::new(mx + 2, list_top + offset as u16, inner_w, 1),
            &format!("{prefix}{name}"),
            style,
        );
    }

    let button_y = my + modal_h.saturating_sub(2);
    let right = mx + modal_w.saturating_sub(2);
    if picker.mode().is_directory() {
        let select = Rect::new(right.saturating_sub(24), button_y, 12, 1);
        render_button(frame, select, "Select here", true);
    }
    let cancel = Rect::new(right.saturating_sub(10), button_y, 10, 1);
    render_button(frame, cancel, "Cancel", false);
}

/// Confirmation modal: cleared 40x7 rounded card centred on the terminal, with
/// the warning text and Yes/No buttons on the model's exact hit regions.
fn draw_confirm(confirm: &Confirm, frame: &mut Frame<'_>, regions: &Regions) {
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
