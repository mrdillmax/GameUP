//! ratatui rendering of the TUI model (SPEC C6).
//!
//! Geometry comes exclusively from [`Model::regions`], the same regions the
//! model hit-tests mouse clicks against, so what the user sees is exactly
//! what is clickable. This module draws; it never changes state.

use crate::diff::ChangeReason;
use crate::format::{human, human_signed};
use crate::tui::model::{
    Action, Confirm, HELP_LINES, MENU_ITEMS, Model, OptionRow, OptionsState, PlanOutcome,
    PlanSection, Regions, Screen, SourceMode, WorkPhase, option_text_column,
};
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

const TITLE_STYLE: Style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
const SELECT_STYLE: Style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
const HEADER_STYLE: Style = Style::new().add_modifier(Modifier::BOLD);
const BUTTON_STYLE: Style = Style::new().add_modifier(Modifier::BOLD);
const ERROR_STYLE: Style = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
const MODAL_STYLE: Style = Style::new().fg(Color::Yellow);
const PLAIN: Style = Style::new();

/// Draw one frame of `model`.
pub fn draw(model: &Model, frame: &mut Frame<'_>) {
    let regions = model.regions();
    let width = frame.area().width;
    let height = frame.area().height;

    frame.render_widget(
        Paragraph::new(title(model)).style(TITLE_STYLE),
        Rect::new(0, 0, width, 1),
    );

    match model.screen() {
        Screen::Main => draw_main(model, frame, &regions),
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
}

fn title(model: &Model) -> String {
    let action = match model.action() {
        Some(Action::Update) => "Update",
        Some(Action::Install) => "Install",
        Some(Action::Verify) => "Verify",
        None => "",
    };
    let screen = match model.screen() {
        Screen::Main => return "GameUP".to_string(),
        Screen::Source => "Source",
        Screen::Profiles => "Profiles",
        Screen::Target => "Target",
        Screen::Prefix => "Prefix",
        Screen::Options => {
            return if action.is_empty() {
                "GameUP - Options".to_string()
            } else {
                format!("GameUP - Options ({action})")
            };
        }
        Screen::Working => "Working",
        Screen::Plan => "Plan",
        Screen::Result => "Result",
        Screen::CompletionPrompt => "Work data",
        Screen::Cleanup => "Cleanup",
        Screen::Help => "Help",
        Screen::ShareFolder => "Share folder",
        Screen::ShareTree => "Share folder - exclusions",
        Screen::ShareStatus => "Share status",
        Screen::VerifyResult => "Verify result",
        Screen::Error => "Error",
    };
    format!("GameUP - {screen}")
}

/// Render one text row at `area`, clipped to it.
fn render_row(frame: &mut Frame<'_>, area: Rect, text: &str, style: Style) {
    frame.render_widget(Paragraph::new(text.to_string()).style(style), area);
}

fn render_button(frame: &mut Frame<'_>, area: Rect, label: &str, primary: bool) {
    let style = if primary { BUTTON_STYLE } else { PLAIN };
    frame.render_widget(
        Paragraph::new(label.to_string())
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

fn draw_main(model: &Model, frame: &mut Frame<'_>, regions: &Regions) {
    for (i, item) in MENU_ITEMS.iter().enumerate() {
        let selected = i == model.main_selection();
        let text = if selected {
            format!("> {item}")
        } else {
            format!("  {item}")
        };
        render_row(
            frame,
            regions.menu[i],
            &text,
            if selected { SELECT_STYLE } else { PLAIN },
        );
    }
}

fn draw_source(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let tabs = [
        ("[Archive]", model.source_mode() == SourceMode::Archive),
        ("[Torrent]", model.source_mode() == SourceMode::Torrent),
        ("[Share code]", model.source_mode() == SourceMode::ShareCode),
    ];
    for (i, (label, active)) in tabs.into_iter().enumerate() {
        render_row(
            frame,
            regions.source_tabs[i],
            label,
            if active { SELECT_STYLE } else { PLAIN },
        );
    }
    let description = match model.source_mode() {
        SourceMode::Archive => "Source: local archive (.zip/.7z/.rar)",
        SourceMode::Torrent => "Source: .torrent file or magnet URI",
        SourceMode::ShareCode => "Source: copyable share code (gameup://share/1/...)",
    };
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        description,
        PLAIN,
    );
    render_row(frame, regions.input, &model.source_text(), PLAIN);
    place_cursor(frame, regions.input, model.text_cursor(), width);
}

fn draw_profiles(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Enter: open for update | v: verify | Esc: back",
        HEADER_STYLE,
    );
    if model.profiles().is_empty() {
        render_row(
            frame,
            Rect::new(2, 3, body_width, 1),
            "No saved profiles. Save one with `gameup profile save ...`.",
            PLAIN,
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
            "{prefix}{}  {} -> {}",
            profile.name,
            profile.source.text(),
            profile.target_dir.display()
        );
        render_row(
            frame,
            regions.profile_rows[i],
            &text,
            if selected { SELECT_STYLE } else { PLAIN },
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
        PLAIN,
    );
    let text = if model.screen() == Screen::Target {
        model.target_text()
    } else {
        model.prefix_text()
    };
    render_row(frame, regions.input, &text, PLAIN);
    place_cursor(frame, regions.input, model.text_cursor(), width);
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
    let filter_active = !model.option_text(OptionRow::IncludeFilters).trim().is_empty()
        || !model.option_text(OptionRow::ExcludeFilters).trim().is_empty();
    if filter_active {
        render_row(
            frame,
            Rect::new(2, 2, width.saturating_sub(4), 1),
            &format!("Warning: {}", crate::filter::PARTIAL_WARNING),
            MODAL_STYLE,
        );
    }
    for (i, row) in rows.iter().enumerate() {
        let selected = i == model.options_selection();
        let prefix = if selected { "> " } else { "  " };
        let text = if row.is_checkbox() {
            let mark = if option_checked(model.options(), *row) {
                "[x]"
            } else {
                "[ ]"
            };
            format!("{prefix}{mark} {}", row.label())
        } else {
            format!("{prefix}{}: {}", row.label(), model.option_text(*row))
        };
        render_row(
            frame,
            regions.option_rows[i],
            &text,
            if selected { SELECT_STYLE } else { PLAIN },
        );
    }
    // Text rows edit a field: show the caret where the value starts.
    if let Some(row) = rows.get(model.options_selection()).filter(|row| row.is_text()) {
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
        PLAIN,
    );

    // Progress label + bar.
    let label = working.progress_label();
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        &label,
        PLAIN,
    );
    let bar_width = width.saturating_sub(4).min(60) as usize;
    let ratio = working.ratio();
    let filled = ((ratio * bar_width as f64) as usize).min(bar_width);
    let bar = format!("{}{}", "#".repeat(filled), ".".repeat(bar_width - filled));
    render_row(
        frame,
        Rect::new(2, 3, width.saturating_sub(4), 1),
        &bar,
        PLAIN,
    );

    if let Some(current) = &working.current_file {
        render_row(
            frame,
            Rect::new(2, 4, width.saturating_sub(4), 1),
            &format!("current: {current}"),
            PLAIN,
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
            PLAIN,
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
                Paragraph::new(message.clone()).wrap(Wrap { trim: false }),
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
                HEADER_STYLE,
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
                PLAIN,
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
                PLAIN,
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
            render_row(frame, Rect::new(2, 2, body_width, 1), &disk, PLAIN);
            render_row(
                frame,
                Rect::new(2, 3, body_width, 1),
                &format!("SHA-256 fingerprint: {}", share.meta.sha256),
                PLAIN,
            );

            let changes: Vec<String> = share
                .changed
                .iter()
                .map(|change| {
                    let tag = match change.reason {
                        crate::share::ShareChangeReason::Missing => "NEW",
                        _ => "MODIFIED",
                    };
                    format!("{tag} {} ({})", change.path.display(), human(change.size))
                })
                .collect();
            let changes_selected = (view.section == PlanSection::Changes)
                .then_some(view.selection)
                .filter(|&i| i < changes.len());
            render_list(
                frame,
                regions.plan_changes,
                &format!("Changes ({}) - Tab: switch to deletions", changes.len()),
                &changes,
                changes_selected,
                view.scroll,
            );
            let deletes: Vec<String> = share
                .delete_list
                .files
                .iter()
                .map(|path| {
                    let mark = if model.keep_selection().contains(path) {
                        "[x]"
                    } else {
                        "[ ]"
                    };
                    format!("{mark} {}", path.display())
                })
                .collect();
            let deletes_selected = (view.section == PlanSection::Deletions)
                .then_some(view.selection)
                .filter(|&i| i < deletes.len());
            render_list(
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
                PLAIN,
            );
            render_row(
                frame,
                Rect::new(2, 3, body_width, 1),
                &format!("Warning: {}", crate::filter::PARTIAL_WARNING),
                MODAL_STYLE,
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
        render_row(frame, Rect::new(2, disk_row, body_width, 1), &disk, PLAIN);
        if let Some(sha256) = plan.archive_sha256.as_deref() {
            render_row(
                frame,
                Rect::new(2, disk_row + 1, body_width, 1),
                &format!("SHA-256 fingerprint: {sha256}"),
                PLAIN,
            );
        }
    }

    let plan = match view.outcome.plan() {
        Some(plan) => plan,
        None => return,
    };

    // Changes list (top half).
    let changes: Vec<String> = plan
        .changed
        .iter()
        .map(|change| {
            let tag = match change.reason {
                ChangeReason::Missing => "NEW",
                _ => "MODIFIED",
            };
            format!(
                "{tag} {} ({})",
                change.path.display(),
                human(change.uncompressed_size)
            )
        })
        .collect();
    let changes_selected = (view.section == PlanSection::Changes)
        .then_some(view.selection)
        .filter(|&i| i < changes.len());
    render_list(
        frame,
        regions.plan_changes,
        &format!("Changes ({}) - Tab: switch to deletions", changes.len()),
        &changes,
        changes_selected,
        view.scroll,
    );

    // Deletions list (bottom half) with keep marks.
    let deletes: Vec<String> = plan
        .delete_files
        .iter()
        .map(|path| {
            let mark = if model.keep_selection().contains(path) {
                "[x]"
            } else {
                "[ ]"
            };
            format!("{mark} {}", path.display())
        })
        .collect();
    let deletes_selected = (view.section == PlanSection::Deletions)
        .then_some(view.selection)
        .filter(|&i| i < deletes.len());
    render_list(
        frame,
        regions.plan_deletes,
        &format!("Deletions ({}) - Space: keep", deletes.len()),
        &deletes,
        deletes_selected,
        view.scroll,
    );
}

/// Render a header row plus a scrolled, selectable list of pre-formatted rows.
fn render_list(
    frame: &mut Frame<'_>,
    area: Rect,
    header: &str,
    rows: &[String],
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
        HEADER_STYLE,
    );
    let body_height = area.height.saturating_sub(1) as usize;
    let start = scroll.min(rows.len().saturating_sub(body_height));
    for (i, row) in rows.iter().enumerate().skip(start).take(body_height) {
        let is_selected = selected == Some(i);
        let text = if is_selected {
            format!("> {row}")
        } else {
            format!("  {row}")
        };
        render_row(
            frame,
            Rect::new(area.x, area.y + 1 + (i - start) as u16, area.width, 1),
            &text,
            if is_selected { SELECT_STYLE } else { PLAIN },
        );
    }
}

fn draw_share_folder(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    render_row(
        frame,
        Rect::new(2, 2, width.saturating_sub(4), 1),
        "Folder to share directly (no temporary copy is made)",
        PLAIN,
    );
    render_row(frame, regions.input, &model.share_folder_text(), PLAIN);
    place_cursor(frame, regions.input, model.text_cursor(), width);
}

fn draw_share_tree(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Everything is selected by default. Space unchecks an entry to exclude it from the share.",
        PLAIN,
    );
    render_row(
        frame,
        Rect::new(2, 2, body_width, 1),
        &format!(
            "{} entr(ies), {} excluded",
            model.share_entries().len(),
            model.share_excluded().len()
        ),
        PLAIN,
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
        let prefix = if selected { "> " } else { "  " };
        render_row(
            frame,
            regions.share_rows[offset],
            &format!("{prefix}{mark} {kind} {}{size}", entry.path),
            if selected { SELECT_STYLE } else { PLAIN },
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
            PLAIN,
        );
        return;
    };
    let rows = [
        format!("Share name: {}", info.name),
        format!("Share code: {}", info.code),
        format!("Info-hash: {}", info.info_hash),
        format!("Peer address: {}", info.peer),
        format!("SHA-256 fingerprint: {}", info.sha256),
        format!(
            "Content: {} file(s), {} ({} pieces x {})",
            info.files,
            human(info.total_size),
            info.num_pieces,
            human(info.piece_length)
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
        .iter()
        .enumerate()
        .map(|(i, row)| Line::styled(row.clone(), if i == 1 { HEADER_STYLE } else { PLAIN }))
        .collect();
    lines.push(Line::raw(""));
    lines.push(Line::styled(status_line, PLAIN));
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Give the other person the one-line share code (press c to copy it).",
        PLAIN,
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
    let header = if report.is_clean() {
        if model.verify_repaired() {
            format!(
                "Repaired: {} file(s) verified, target is clean.",
                report.checked_files
            )
        } else {
            format!(
                "OK: {} file(s) verified, target is clean.",
                report.checked_files
            )
        }
    } else if model.verify_repaired() {
        format!(
            "Repair left {} problem(s) in {} checked file(s):",
            report.problem_count(),
            report.checked_files
        )
    } else {
        format!(
            "Verification found {} problem(s) in {} checked file(s):",
            report.problem_count(),
            report.checked_files
        )
    };
    render_row(frame, Rect::new(2, 1, body_width, 1), &header, HEADER_STYLE);
    let problems: Vec<String> = report
        .problems
        .iter()
        .map(|problem| {
            format!(
                "{:<7} {} ({})",
                problem.label(),
                problem.path().display(),
                problem.detail()
            )
        })
        .collect();
    render_list(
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
        HEADER_STYLE,
    );
    frame.render_widget(
        Paragraph::new(result.lines.join("\n")).wrap(Wrap { trim: false }),
        Rect::new(2, 3, width.saturating_sub(4), height.saturating_sub(5)),
    );
}

fn draw_completion_prompt(frame: &mut Frame<'_>, width: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Temporary work data from this run:",
        PLAIN,
    );
    render_row(
        frame,
        Rect::new(2, 2, body_width, 1),
        "Clean it now, or keep it for later cleanup?",
        PLAIN,
    );
    render_row(
        frame,
        Rect::new(2, 3, body_width, 1),
        "y = clean now   n = keep for later",
        PLAIN,
    );
}

fn draw_cleanup(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let body_width = width.saturating_sub(4);
    render_row(
        frame,
        Rect::new(2, 1, body_width, 1),
        "Deferred cleanup items:",
        HEADER_STYLE,
    );
    let items = model.cleanup_items();
    if items.is_empty() {
        render_row(
            frame,
            Rect::new(2, 3, body_width, 1),
            "No deferred cleanup data.",
            PLAIN,
        );
        return;
    }
    let visible = height.saturating_sub(5) as usize;
    for (i, item) in items.iter().take(visible).enumerate() {
        render_row(
            frame,
            Rect::new(2, 3 + i as u16, body_width, 1),
            &format!("  {}", item.display()),
            PLAIN,
        );
    }
}

fn draw_help(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    let visible = height.saturating_sub(3) as usize;
    let start = model
        .help_scroll()
        .min(HELP_LINES.len().saturating_sub(visible));
    for (i, line) in HELP_LINES.iter().skip(start).take(visible).enumerate() {
        render_row(
            frame,
            Rect::new(2, 1 + i as u16, width.saturating_sub(4), 1),
            line,
            PLAIN,
        );
    }
}

fn draw_error(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
    render_row(
        frame,
        Rect::new(2, 1, width.saturating_sub(4), 1),
        "Error",
        ERROR_STYLE,
    );
    if let Some(message) = model.error_text() {
        frame.render_widget(
            Paragraph::new(message.to_string()).wrap(Wrap { trim: false }),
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
    let text = model
        .status()
        .unwrap_or_else(|| hint(model.screen(), model.verify_can_repair()));
    render_row(frame, Rect::new(0, height - 1, width, 1), text, PLAIN);
}

fn hint(screen: Screen, verify_can_repair: bool) -> &'static str {
    match screen {
        Screen::Main => "Enter: open   q: quit   Up/Down or j/k: move   mouse: click a row",
        Screen::Source => "Enter: continue   Esc: back   Tab: mode   mouse: click tabs/input",
        Screen::Target | Screen::Prefix => "Enter: continue   Esc: back",
        Screen::Profiles => "Enter: open for update   v: verify   Esc: back",
        Screen::Options => "Space: toggle   Enter: start   Esc: back   mouse: click rows",
        Screen::Working => "Operation in progress - please wait (Ctrl+C is ignored)",
        Screen::Plan => "Tab: section   Space: keep   Enter: start   Esc: back   wheel: scroll",
        Screen::Result => "Enter/Esc/q: close",
        Screen::CompletionPrompt => "y: clean now   n: keep for later",
        Screen::Cleanup => "Enter: clean now   Esc: back",
        Screen::Help => "PageUp/PageDown or wheel: scroll   Esc: back",
        Screen::ShareFolder => "Enter: list files   Esc: back",
        Screen::ShareTree => "Space: exclude/include   Enter: start sharing   Esc: back",
        Screen::ShareStatus => "c: copy share code   Esc: stop sharing",
        Screen::VerifyResult if verify_can_repair => {
            "Enter/r: repair   Esc: back   mouse: click buttons"
        }
        Screen::VerifyResult => "Enter/Esc: close   mouse: click button",
        Screen::Error => "Enter/Esc/q: close",
    }
}

/// Confirmation modal: cleared 40x7 box centred on the terminal, with the
/// warning text and the Yes/No buttons exactly on the model's hit regions.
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
        Block::bordered()
            .title(format!(" {title} "))
            .style(MODAL_STYLE),
        modal,
    );
    frame.render_widget(
        Paragraph::new(body).wrap(Wrap { trim: false }),
        Rect::new(mx + 2, my + 2, 36, 2),
    );
    render_button(frame, regions.confirm_yes, "Yes", true);
    render_button(frame, regions.confirm_no, "No", false);
}
