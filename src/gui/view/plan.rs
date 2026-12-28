//! Working, plan, verify, result, completion, cleanup, and error pages.

use super::*;

pub(super) fn working_page(ui: &mut egui::Ui, state: &GuiState) {
    let working = state.working();
    let phase = match working.phase {
        WorkPhase::Planning => "Planning...",
        WorkPhase::Running => "Running...",
    };
    theme::page_title(ui, "Working...", None);

    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spinner();
            let status = match &working.status_line {
                Some(line) => format!("{phase} - {line}"),
                None => phase.to_string(),
            };
            ui.label(RichText::new(status).strong().color(theme::TEXT));
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new(working.progress_label())
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add(
            egui::ProgressBar::new(working.ratio() as f32)
                .fill(theme::ACCENT)
                .corner_radius(CornerRadius::same(4))
                .show_percentage(),
        );
        if let Some(current) = &working.current_file {
            ui.label(
                RichText::new(format!("current: {current}"))
                    .size(11.5)
                    .monospace()
                    .color(theme::TEXT_MUTED),
            );
        }
        if let Some(status) = state.status() {
            ui.label(RichText::new(status).color(theme::ACCENT));
        }
    });

    ui.add_space(8.0);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_title(ui, "Activity");
        scrollable(ui, "working_log", 260.0, |ui| {
            for line in &working.log {
                ui.label(
                    RichText::new(line)
                        .size(11.5)
                        .monospace()
                        .color(theme::TEXT_SECONDARY),
                );
            }
        });
    });
}

/// Plan review: summary, disk impact, changes, deletion keep-selection, and
/// the run button.
pub(super) fn plan_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(view) = app.state().plan_view().cloned() else {
        ui.label("No plan available.");
        return;
    };
    theme::page_title(
        ui,
        "Plan",
        Some("Review changes and disk impact before writing."),
    );

    if let Some(sha256) = view.outcome.sha256() {
        theme::tile().show(ui, |ui| {
            ui.set_width(ui.available_width());
            copyable_field(ui, "SHA-256 fingerprint", sha256);
        });
        ui.add_space(8.0);
    }

    match &view.outcome {
        PlanOutcome::TorrentNonZip { message } => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(message).color(theme::TEXT_SECONDARY));
            });
        }
        PlanOutcome::Reinstall {
            plan,
            format,
            reason,
        } => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::badge(ui, "REINSTALL", theme::WARN);
                    ui.strong(format!("Full reinstall ({format}): {reason}"));
                });
                if plan.filters.is_active() {
                    ui.label(
                        RichText::new(format!(
                            "Effective filter: {} | Warning: {}",
                            plan.filters.describe(),
                            crate::filter::PARTIAL_WARNING
                        ))
                        .size(12.0)
                        .color(theme::WARN),
                    );
                }
            });
            ui.add_space(8.0);
        }
        PlanOutcome::Selective { .. } => {
            if let Some(plan) = view.outcome.plan() {
                theme::card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!(
                            "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
                            plan.new_files(),
                            plan.modified_files(),
                            plan.delete_files.len(),
                            plan.unchanged_count,
                            plan.total_archive_entries,
                            human(plan.archive_size)
                        ))
                        .strong()
                        .color(theme::TEXT),
                    );
                    if plan.filters.is_active() {
                        ui.label(
                            RichText::new(format!(
                                "Effective filter: {} | Warning: {}",
                                plan.filters.describe(),
                                crate::filter::PARTIAL_WARNING
                            ))
                            .size(12.0)
                            .color(theme::WARN),
                        );
                    }
                });
                ui.add_space(8.0);
            }
        }
        PlanOutcome::Share(share) => {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "Share {}: {} file(s) to write, {} deleted, {} unchanged ({} file(s), {})",
                        share.meta.name,
                        share.changed.len(),
                        share.delete_list.files.len(),
                        share.unchanged_count,
                        share.meta.files.len(),
                        human(share.meta.total_size)
                    ))
                    .strong()
                    .color(theme::TEXT),
                );
            });
            ui.add_space(8.0);
            disk_impact_card(
                ui,
                share.disk_accounting.net_change_bytes,
                share.disk_accounting.temporary_peak_bytes,
                share.history_enabled.then_some(share.history_bytes),
                share.free_disk_bytes,
                share.disk_total_bytes,
                Some(format!(
                    "{} piece(s) to download ({}), {} reused",
                    share.pieces_needed.len(),
                    human(share.bytes_to_download),
                    share.pieces_reused
                )),
            );
            ui.add_space(8.0);

            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_title(ui, &format!("Changes ({})", share.changed.len()));
                ui.push_id("plan_changes", |ui| {
                    scrollable(ui, "changes_list", 100.0, |ui| {
                        for change in &share.changed {
                            let (tag, color) = match change.reason {
                                ShareChangeReason::Missing => ("NEW", theme::OK),
                                _ => ("MODIFIED", theme::WARN),
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{tag} {} ({})",
                                    change.path.display(),
                                    human(change.size)
                                ))
                                .color(color),
                            );
                        }
                    });
                });
            });

            ui.add_space(8.0);
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_title(
                    ui,
                    &format!(
                        "Files to delete - check ones to keep ({})",
                        share.delete_list.files.len()
                    ),
                );
                let mut toggles = Vec::new();
                ui.push_id("plan_deletions", |ui| {
                    scrollable(ui, "deletions_list", 88.0, |ui| {
                        for (row, path) in share.delete_list.files.iter().enumerate() {
                            let mut keep = view.keep.contains(path);
                            if ui.checkbox(&mut keep, path.display().to_string()).changed() {
                                toggles.push(row);
                            }
                        }
                    });
                });
                for row in toggles {
                    app.state_mut().toggle_keep(row);
                }
            });
        }
    }

    if let Some(plan) = view.outcome.plan() {
        disk_impact_card(
            ui,
            plan.disk_accounting.net_change_bytes,
            plan.disk_accounting.temporary_peak_bytes,
            plan.history_enabled.then_some(plan.history_bytes),
            plan.free_disk_bytes,
            plan.disk_total_bytes,
            None,
        );
        ui.add_space(8.0);

        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, &format!("Changes ({})", plan.changed.len()));
            ui.push_id("plan_changes", |ui| {
                scrollable(ui, "changes_list", 100.0, |ui| {
                    for change in &plan.changed {
                        let (tag, color) = match change.reason {
                            ChangeReason::Missing => ("NEW", theme::OK),
                            _ => ("MODIFIED", theme::WARN),
                        };
                        ui.label(
                            RichText::new(format!(
                                "{tag} {} ({})",
                                change.path.display(),
                                human(change.uncompressed_size)
                            ))
                            .color(color),
                        );
                    }
                });
            });
        });

        ui.add_space(8.0);
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(
                ui,
                &format!(
                    "Files to delete - check ones to keep ({})",
                    plan.delete_files.len()
                ),
            );
            let mut toggles = Vec::new();
            ui.push_id("plan_deletions", |ui| {
                scrollable(ui, "deletions_list", 88.0, |ui| {
                    for (row, path) in plan.delete_files.iter().enumerate() {
                        let mut keep = view.keep.contains(path);
                        if ui.checkbox(&mut keep, path.display().to_string()).changed() {
                            toggles.push(row);
                        }
                    }
                });
            });
            for row in toggles {
                app.state_mut().toggle_keep(row);
            }
        });
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Run install",
            _ => "Run update",
        };
        if ui.add(theme::primary_button(label)).clicked() {
            let command = app.state_mut().request_run();
            run_command(app, command);
        }
    });
}

pub(super) fn verify_result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(report) = app.state().verify_report().cloned() else {
        ui.label("No verification report available.");
        return;
    };
    theme::page_title(ui, "Verification", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if report.is_clean() {
            let prefix = if app.state().verify_repaired() {
                "Repaired"
            } else {
                "OK"
            };
            ui.horizontal(|ui| {
                theme::badge(ui, "CLEAN", theme::OK);
                ui.strong(format!(
                    "{prefix}: {} file(s) verified, target is clean.",
                    report.checked_files
                ));
            });
        } else {
            let prefix = if app.state().verify_repaired() {
                "Repair left"
            } else {
                "Verification found"
            };
            ui.horizontal(|ui| {
                theme::badge(ui, "MISMATCH", theme::WARN);
                ui.strong(format!(
                    "{prefix} {} problem(s) in {} checked file(s):",
                    report.problem_count(),
                    report.checked_files
                ));
            });
            ui.add_space(6.0);
            scrollable(ui, "verify_problems", 240.0, |ui| {
                for problem in &report.problems {
                    ui.label(
                        RichText::new(format!(
                            "{:<7} {} ({})",
                            problem.label(),
                            problem.path().display(),
                            problem.detail()
                        ))
                        .color(theme::ERR),
                    );
                }
            });
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if app.state().verify_can_repair() {
            if ui.add(theme::secondary_button("Back")).clicked() {
                app.state_mut().dismiss_verify_result();
            }
            if ui.add(theme::primary_button("Repair")).clicked() {
                let command = app.state_mut().request_repair_verify();
                run_command(app, command);
            }
        } else if ui.add(theme::primary_button("OK")).clicked() {
            app.state_mut().dismiss_verify_result();
        }
    });
}

pub(super) fn result_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let Some(result) = app.state().result().cloned() else {
        ui.label("No result available.");
        return;
    };
    theme::page_title(ui, &result.title, None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for line in &result.lines {
            ui.label(RichText::new(line).color(theme::TEXT_SECONDARY));
        }
    });
    ui.add_space(12.0);
    if ui.add(theme::primary_button("OK")).clicked() {
        app.state_mut().dismiss_result();
    }
}

pub(super) fn completion_prompt_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(ui, "Work data", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Temporary work data from this run:").strong());
        ui.label(
            RichText::new("Clean it now, or keep it for later cleanup?")
                .color(theme::TEXT_SECONDARY),
        );
    });
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, theme::primary_button("Clean now"))
            .clicked()
        {
            let command = app.state_mut().request_clean_work();
            run_command(app, command);
        }
        if ui
            .add_enabled(!busy, theme::secondary_button("Keep for later"))
            .clicked()
        {
            let command = app.state_mut().request_defer_work();
            run_command(app, command);
        }
    });
}

pub(super) fn cleanup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Cleanup",
        Some("Remove temporary work directories kept for later."),
    );
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_title(ui, "Deferred cleanup items:");
        let items = app.state().cleanup_items().to_vec();
        if items.is_empty() {
            ui.label(RichText::new("No deferred cleanup data.").color(theme::TEXT_MUTED));
        } else {
            scrollable(ui, "cleanup_items", 260.0, |ui| {
                for item in &items {
                    ui.label(
                        RichText::new(item.display().to_string())
                            .monospace()
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                }
            });
        }
    });
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::ACCENT, status);
    }
    ui.add_space(12.0);
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(!busy, theme::primary_button("Clean now"))
            .clicked()
        {
            app.state_mut().request_cleanup();
        }
    });
}

pub(super) fn error_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(ui, "Error", None);
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::badge(ui, "ERROR", theme::ERR);
            ui.label(
                RichText::new(app.state().error_text().unwrap_or("Unknown error"))
                    .color(theme::TEXT),
            );
        });
    });
    ui.add_space(12.0);
    if ui.add(theme::secondary_button("Back")).clicked() {
        app.state_mut().back();
    }
}

