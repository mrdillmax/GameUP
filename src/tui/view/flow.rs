//! TUI rendering for working, plan, result, verify, share, cleanup, help, picker, and errors.

use super::*;

pub(super) fn draw_working(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_plan(
    model: &Model,
    frame: &mut Frame<'_>,
    regions: &Regions,
    width: u16,
    height: u16,
) {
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
pub(super) fn render_styled_list(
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

pub(super) fn draw_share_tree(model: &Model, frame: &mut Frame<'_>, regions: &Regions, width: u16) {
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

pub(super) fn draw_share_status(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_verify_result(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_result(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_completion_prompt(frame: &mut Frame<'_>, width: u16) {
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

pub(super) fn draw_cleanup(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_help(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

pub(super) fn draw_error(model: &Model, frame: &mut Frame<'_>, width: u16, height: u16) {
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

/// File/folder picker overlay. Its row and footer geometry matches the mouse
/// hit-testing in `Model::handle_mouse`.
pub(super) fn draw_picker(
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
