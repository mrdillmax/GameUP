//! Menu, setup, profiles, and options pages.

use super::*;

/// The main shell: quiet left sidebar navigation + calm overview panel.
pub(super) fn menu_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let available = ui.available_size();
    let sidebar_w = if available.x < 720.0 { 172.0 } else { 208.0 };
    let selection = app.state().menu_selection();

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        // Left sidebar
        egui::Frame::new()
            .fill(theme::SURFACE)
            .inner_margin(Margin::symmetric(12, 16))
            .show(ui, |ui| {
                ui.set_min_width(sidebar_w - 24.0);
                ui.set_max_width(sidebar_w - 24.0);
                ui.set_min_height((available.y - 32.0).max(200.0));

                ui.vertical(|ui| {
                    // Brand wordmark
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("▌").size(18.0).strong().color(theme::ACCENT));
                        ui.label(
                            RichText::new("GameUP")
                                .size(18.0)
                                .strong()
                                .color(theme::TEXT),
                        );
                    });
                    ui.label(
                        RichText::new("Selective updater")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(16.0);

                    ui.label(RichText::new("Actions").size(11.0).color(theme::TEXT_MUTED));
                    ui.add_space(4.0);

                    for (index, item) in MENU_ITEMS.iter().enumerate() {
                        let selected = index == selection;
                        let fill = if selected {
                            theme::ACCENT_BG
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        let text_color = if selected {
                            theme::ACCENT
                        } else {
                            theme::TEXT_SECONDARY
                        };
                        let frame = egui::Frame::new()
                            .fill(fill)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 7));

                        let resp = frame
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let rect = ui.available_rect_before_wrap();
                                if selected {
                                    let rail = egui::Rect::from_min_size(
                                        egui::pos2(rect.left() - 10.0, rect.top() + 1.0),
                                        egui::vec2(3.0, (rect.height() - 2.0).max(14.0)),
                                    );
                                    ui.painter().rect_filled(rail, 2.0, theme::ACCENT);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(item.label())
                                            .size(13.0)
                                            .strong()
                                            .color(text_color),
                                    )
                                    .selectable(false)
                                    .sense(egui::Sense::click()),
                                )
                            })
                            .inner;
                        if resp.clicked() {
                            app.state_mut().select(index);
                            if let Some(cmd) = app.state_mut().activate() {
                                app.execute(cmd);
                            }
                        }
                        ui.add_space(2.0);
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });

        // Vertical hairline divider
        let (sep_rect, _) = ui.allocate_exact_size(
            egui::vec2(1.0, available.y.max(200.0)),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(sep_rect, 0.0, theme::BORDER);

        // Right workspace overview
        egui::Frame::new()
            .fill(theme::BG)
            .inner_margin(Margin::symmetric(24, 24))
            .show(ui, |ui| {
                ui.set_width((available.x - sidebar_w - 49.0).max(200.0));
                ui.set_height((available.y - 48.0).max(200.0));

                ui.vertical(|ui| {
                    ui.add_space((ui.available_height() - 260.0).max(0.0) / 2.0);
                    theme::page_title(
                        ui,
                        "Install, update, and share folders",
                        Some(
                            "Download only changed files from archives, torrents, or direct peers.",
                        ),
                    );
                    ui.add_space(12.0);

                    theme::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::section_title(ui, "Selective ZIP updates");
                        ui.label(
                            RichText::new(
                                "Reads the archive directory, hashes local files, and fetches only \
                             the pieces that actually changed.",
                            )
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                    });
                    ui.add_space(8.0);

                    theme::card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::section_title(ui, "Clean reinstall & direct P2P");
                        ui.label(
                        RichText::new(
                            "Uses staging swaps for 7z/RAR archives and shares folders directly \
                             over BitTorrent with a copyable share code.",
                        )
                        .size(12.5)
                        .color(theme::TEXT_SECONDARY),
                    );
                    });

                    if let Some(status) = app.state().status() {
                        ui.add_space(12.0);
                        theme::tile().show(ui, |ui| {
                            ui.label(RichText::new(status).size(12.5).color(theme::ACCENT));
                        });
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("↑↓ move selection · Enter open · Tab focus · Esc back")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });
    });
}

/// Source/target/prefix setup form.
pub(super) fn setup_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    let (title, subtitle) = match app.state().action() {
        Some(GuiAction::Install) => (
            "Install",
            "Choose a source archive, torrent, or share code and an empty target directory.",
        ),
        Some(GuiAction::Verify) => (
            "Verify",
            "Compare an installed folder against its source and repair only mismatches.",
        ),
        _ => (
            "Update",
            "Select the new source and the existing folder you want to update.",
        ),
    };
    theme::page_title(ui, title, Some(subtitle));

    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mode = app.state().source_mode();
        let mut new_mode = mode;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Source type").color(theme::TEXT_SECONDARY));
            ui.selectable_value(&mut new_mode, SourceMode::Archive, "Local archive");
            ui.selectable_value(&mut new_mode, SourceMode::Torrent, "Torrent");
            ui.selectable_value(&mut new_mode, SourceMode::ShareCode, "Share code");
        });
        if new_mode != mode {
            app.state_mut().set_source_mode(new_mode);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new(match app.state().source_mode() {
                SourceMode::Archive => "Archive path (.zip, .7z, .rar)",
                SourceMode::Torrent => "Torrent file or magnet URI",
                SourceMode::ShareCode => "Copyable share code (gameup://share/1/...)",
            })
            .size(12.5)
            .color(theme::TEXT_SECONDARY),
        );
        let source_mode = app.state().source_mode();
        let mut source = app.state().source_text().to_owned();
        let mut browse_source = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 92.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut source).desired_width(width));
            if source_mode != SourceMode::ShareCode
                && ui.add(theme::secondary_button("Browse source")).clicked()
            {
                browse_source = true;
            }
        });
        if app.state().source_text() != source {
            app.state_mut().set_source_text(source);
        }
        if browse_source {
            let mode = if source_mode == SourceMode::Torrent {
                PickerMode::Torrent
            } else {
                PickerMode::Archive
            };
            let hint = app.state().source_text().to_owned();
            app.open_picker(mode, &hint, PickerDestination::Source);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Target directory (to install into or update)")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        let mut target = app.state().target_text().to_owned();
        let mut browse_target = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 92.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut target).desired_width(width));
            browse_target = ui.add(theme::secondary_button("Browse target")).clicked();
        });
        if app.state().target_text() != target {
            app.state_mut().set_target_text(target);
        }
        if browse_target {
            let hint = app.state().target_text().to_owned();
            app.open_picker(PickerMode::Directory, &hint, PickerDestination::Target);
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Prefix (optional: keep only entries under this prefix)")
                .size(12.5)
                .color(theme::TEXT_SECONDARY),
        );
        let mut prefix = app.state().prefix_text().to_owned();
        if ui
            .add(egui::TextEdit::singleline(&mut prefix).desired_width(f32::INFINITY))
            .changed()
        {
            app.state_mut().set_prefix_text(prefix);
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui.add(theme::primary_button("Next: Options")).clicked() {
            app.state_mut().open_options();
        }
    });
}

/// Saved profiles page: list rows, open the selected profile for update or
/// verify, and go back.
pub(super) fn profiles_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Profiles",
        Some("Saved targets, sources, and preferred options."),
    );
    let profiles = app.state().profiles().to_vec();
    let selected = app.state().profile_selection();
    theme::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if profiles.is_empty() {
            ui.label(
                RichText::new("No saved profiles. Save one with `gameup profile save ...`.")
                    .color(theme::TEXT_MUTED),
            );
        } else {
            scrollable(ui, "profiles_list", 280.0, |ui| {
                for (index, profile) in profiles.iter().enumerate() {
                    let text = format!(
                        "{}  ·  {} → {}",
                        profile.name,
                        profile.source.text(),
                        profile.target_dir.display()
                    );
                    if ui.selectable_label(index == selected, text).clicked() {
                        app.state_mut().select_profile(index);
                    }
                }
            });
        }
    });
    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::WARN, status);
    }
    ui.add_space(12.0);
    let has_profiles = !profiles.is_empty();
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        if ui
            .add_enabled(has_profiles, theme::primary_button("Open for update"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Update);
            run_command(app, command);
        }
        if ui
            .add_enabled(has_profiles, theme::secondary_button("Verify"))
            .clicked()
        {
            let command = app.state_mut().activate_profile(Action::Verify);
            run_command(app, command);
        }
    });
}

pub(super) fn options_page(ui: &mut egui::Ui, app: &mut GuiApp) {
    theme::page_title(
        ui,
        "Options",
        Some("Configure update behavior, optional filters, and transfer limits."),
    );
    let torrent = matches!(
        app.state().source_mode(),
        SourceMode::Torrent | SourceMode::ShareCode
    );
    let share_code = app.state().source_mode() == SourceMode::ShareCode;
    let verify = app.state().action() == Some(GuiAction::Verify);

    let render_behavior = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Update behavior");
            {
                let options = app.state_mut().options_mut();
                if !share_code {
                    ui.checkbox(&mut options.force_reinstall, "Force full reinstall");
                }
                ui.checkbox(&mut options.manifest, "Record .gameup-manifest");
                ui.checkbox(
                    &mut options.history,
                    "Keep rollback history (opt-in, stores old files)",
                );
                ui.checkbox(
                    &mut options.delete_orphans,
                    "Delete local files absent from the new archive",
                );
            }
            let mut low_space = app.state().options().low_space;
            if ui
                .checkbox(&mut low_space, "Low-space mode (non-atomic)")
                .changed()
            {
                app.state_mut().request_low_space(low_space);
            }
            if app.state().options().low_space {
                ui.label(
                    RichText::new(
                        "Warning: old files are removed before new ones are written; an \
                         interruption can corrupt or lose them.",
                    )
                    .size(11.5)
                    .color(theme::WARN),
                );
            }
        });
    };

    let render_filters = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Filters (opt-in)");
            let options = app.state_mut().options_mut();
            ui.label(
                RichText::new("Include filters (whitespace-separated globs, opt-in)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut options.include_filters_text)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Exclude filters (whitespace-separated globs, opt-in)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut options.exclude_filters_text)
                    .desired_width(f32::INFINITY),
            );
            if !options.include_filters_text.trim().is_empty()
                || !options.exclude_filters_text.trim().is_empty()
            {
                ui.label(
                    RichText::new(format!("Warning: {}", crate::filter::PARTIAL_WARNING))
                        .size(11.5)
                        .color(theme::WARN),
                );
            }
        });
    };

    let render_network = |ui: &mut egui::Ui, app: &mut GuiApp| {
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, "Network & BitTorrent");
            {
                let options = app.state_mut().options_mut();
                ui.checkbox(&mut options.dht, "Enable DHT");
                ui.checkbox(&mut options.lsd, "Enable local peer discovery");
                ui.horizontal(|ui| {
                    ui.label("Download limit (KiB/s, 0 = unlimited)");
                    ui.add(egui::DragValue::new(&mut options.download_limit_kib));
                });
                ui.horizontal(|ui| {
                    ui.label("Upload limit (KiB/s, 0 = unlimited)");
                    ui.add(egui::DragValue::new(&mut options.upload_limit_kib));
                });
                ui.horizontal(|ui| {
                    ui.label("Max connections (0 = default)");
                    ui.add(egui::DragValue::new(&mut options.max_connections));
                });
                ui.horizontal(|ui| {
                    ui.label("Listen port (0 = auto)");
                    ui.add(egui::DragValue::new(&mut options.listen_port).range(0..=65535));
                });
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new("Extra peer addresses (whitespace-separated HOST:PORT)")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            let mut peers = app.state().options().peers_text.clone();
            if ui
                .add(egui::TextEdit::singleline(&mut peers).desired_width(f32::INFINITY))
                .changed()
            {
                app.state_mut().set_peers_text(peers);
            }
        });
    };

    if torrent {
        ui.columns(2, |cols| {
            if !verify {
                render_behavior(&mut cols[0], app);
                cols[0].add_space(6.0);
            }
            if !share_code {
                render_filters(&mut cols[0], app);
            }
            render_network(&mut cols[1], app);
        });
    } else {
        if !verify {
            render_behavior(ui, app);
            ui.add_space(6.0);
        }
        if !share_code {
            render_filters(ui, app);
        }
    }

    if let Some(status) = app.state().status() {
        ui.add_space(6.0);
        ui.colored_label(theme::ERR, status);
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.add(theme::secondary_button("Back")).clicked() {
            app.state_mut().back();
        }
        let label = match app.state().action() {
            Some(GuiAction::Install) => "Check target and plan",
            Some(GuiAction::Verify) => "Verify target",
            _ => "Plan",
        };
        if ui.add(theme::primary_button(label)).clicked() {
            let command = if verify {
                app.state_mut().request_verify()
            } else {
                app.state_mut().request_plan()
            };
            run_command(app, command);
        }
    });
}

