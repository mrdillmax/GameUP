//! Options rows, network inputs, and option-screen key handling.

use super::input::{apply_digit_key, apply_text_key, parse_u32_input};
use super::*;

/// Update/install options shown as toggle rows on the options screen.
#[derive(Debug, Clone, Default)]
pub struct OptionsState {
    pub force_reinstall: bool,
    pub manifest: bool,
    pub history: bool,
    pub delete_orphans: bool,
    pub low_space: bool,
    pub dht: bool,
    pub lsd: bool,
}

/// Option rows on the options screen, in display order. The peers row is a
/// text input; all others are checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionRow {
    ForceReinstall,
    Manifest,
    History,
    DeleteOrphans,
    LowSpace,
    Dht,
    Lsd,
    Peers,
    DownloadLimit,
    UploadLimit,
    MaxConnections,
    ListenPort,
    IncludeFilters,
    ExcludeFilters,
}

/// Default network values loaded from persisted settings.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NetworkDefaults {
    pub(super) download_limit_kib: u32,
    pub(super) upload_limit_kib: u32,
    pub(super) max_connections: u32,
    pub(super) listen_port: u16,
}

/// Rows shown in archive mode.
pub(super) const OPTION_ROWS_ARCHIVE: [OptionRow; 7] = [
    OptionRow::ForceReinstall,
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::IncludeFilters,
    OptionRow::ExcludeFilters,
];

/// Rows shown in share-code mode (folder shares have no prefix/reinstall,
/// but still accept DHT/LSD/extra peers for VPN or internet shares).
pub(super) const OPTION_ROWS_SHARE: [OptionRow; 11] = [
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::Dht,
    OptionRow::Lsd,
    OptionRow::Peers,
    OptionRow::DownloadLimit,
    OptionRow::UploadLimit,
    OptionRow::MaxConnections,
    OptionRow::ListenPort,
];

/// Rows shown in torrent mode (everything, including DHT/LSD/peers/network).
pub(super) const OPTION_ROWS_TORRENT: [OptionRow; 14] = [
    OptionRow::ForceReinstall,
    OptionRow::Manifest,
    OptionRow::History,
    OptionRow::DeleteOrphans,
    OptionRow::LowSpace,
    OptionRow::IncludeFilters,
    OptionRow::ExcludeFilters,
    OptionRow::Dht,
    OptionRow::Lsd,
    OptionRow::Peers,
    OptionRow::DownloadLimit,
    OptionRow::UploadLimit,
    OptionRow::MaxConnections,
    OptionRow::ListenPort,
];

impl OptionRow {
    /// Human-readable label shown on the options screen.
    pub fn label(self) -> &'static str {
        match self {
            OptionRow::ForceReinstall => "Force full reinstall",
            OptionRow::Manifest => "Record manifest (.gameup-manifest)",
            OptionRow::History => "Keep rollback history (opt-in)",
            OptionRow::DeleteOrphans => "Delete files missing from the archive",
            OptionRow::LowSpace => "Low-space mode (non-atomic)",
            OptionRow::Dht => "Enable DHT",
            OptionRow::Lsd => "Enable local peer discovery",
            OptionRow::Peers => "Peers (host:port, space-separated)",
            OptionRow::DownloadLimit => "Download limit (KiB/s, 0 = unlimited)",
            OptionRow::UploadLimit => "Upload limit (KiB/s, 0 = unlimited)",
            OptionRow::MaxConnections => "Max connections (0 = default)",
            OptionRow::ListenPort => "Listen port (0 = auto)",
            OptionRow::IncludeFilters => "Include filters (space-separated globs, opt-in)",
            OptionRow::ExcludeFilters => "Exclude filters (space-separated globs, opt-in)",
        }
    }

    /// Checkbox rows toggle with Space; text rows edit their input.
    pub fn is_checkbox(self) -> bool {
        matches!(
            self,
            OptionRow::ForceReinstall
                | OptionRow::Manifest
                | OptionRow::History
                | OptionRow::DeleteOrphans
                | OptionRow::LowSpace
                | OptionRow::Dht
                | OptionRow::Lsd
        )
    }

    /// Whether this row edits a text field.
    pub fn is_text(self) -> bool {
        !self.is_checkbox()
    }
}

impl Model {
    /// Option rows visible for the current source mode, in display order.
    pub fn option_rows(&self) -> &[OptionRow] {
        match self.source_mode {
            SourceMode::Archive => &OPTION_ROWS_ARCHIVE,
            SourceMode::Torrent => &OPTION_ROWS_TORRENT,
            SourceMode::ShareCode => &OPTION_ROWS_SHARE,
        }
    }

    /// Current peer-list input text (whitespace-separated `host:port`).
    pub fn peers_text(&self) -> String {
        self.peers_input.text()
    }

    /// Current value text of an option row (empty for checkbox rows).
    pub fn option_text(&self, row: OptionRow) -> String {
        self.option_input(row).map(|i| i.text()).unwrap_or_default()
    }

    /// Load persisted network defaults into the options form.
    pub fn set_network_options(
        &mut self,
        download_limit_kib: u32,
        upload_limit_kib: u32,
        max_connections: u32,
        listen_port: u16,
    ) {
        self.network_defaults = NetworkDefaults {
            download_limit_kib,
            upload_limit_kib,
            max_connections,
            listen_port,
        };
        self.reset_network_inputs();
    }

    pub(super) fn reset_network_inputs(&mut self) {
        let d = self.network_defaults;
        self.download_limit_input = TextInput::from_text(&d.download_limit_kib.to_string());
        self.upload_limit_input = TextInput::from_text(&d.upload_limit_kib.to_string());
        self.max_connections_input = TextInput::from_text(&d.max_connections.to_string());
        self.listen_port_input = TextInput::from_text(&d.listen_port.to_string());
    }

    pub(super) fn option_input(&self, row: OptionRow) -> Option<&TextInput> {
        match row {
            OptionRow::Peers => Some(&self.peers_input),
            OptionRow::DownloadLimit => Some(&self.download_limit_input),
            OptionRow::UploadLimit => Some(&self.upload_limit_input),
            OptionRow::MaxConnections => Some(&self.max_connections_input),
            OptionRow::ListenPort => Some(&self.listen_port_input),
            OptionRow::IncludeFilters => Some(&self.include_filters_input),
            OptionRow::ExcludeFilters => Some(&self.exclude_filters_input),
            _ => None,
        }
    }

    pub(super) fn option_input_mut(&mut self, row: OptionRow) -> Option<&mut TextInput> {
        match row {
            OptionRow::Peers => Some(&mut self.peers_input),
            OptionRow::DownloadLimit => Some(&mut self.download_limit_input),
            OptionRow::UploadLimit => Some(&mut self.upload_limit_input),
            OptionRow::MaxConnections => Some(&mut self.max_connections_input),
            OptionRow::ListenPort => Some(&mut self.listen_port_input),
            OptionRow::IncludeFilters => Some(&mut self.include_filters_input),
            OptionRow::ExcludeFilters => Some(&mut self.exclude_filters_input),
            _ => None,
        }
    }

    pub(super) fn parse_network_options(&self) -> Result<(u32, u32, u32, u16), String> {
        let download = parse_u32_input(&self.download_limit_input, "download limit")?;
        let upload = parse_u32_input(&self.upload_limit_input, "upload limit")?;
        let connections = parse_u32_input(&self.max_connections_input, "max connections")?;
        let port_text = self.listen_port_input.text();
        let port_trimmed = port_text.trim();
        let port = if port_trimmed.is_empty() {
            0
        } else {
            port_trimmed
                .parse::<u16>()
                .map_err(|_| "listen port must be an integer from 0 to 65535".to_string())?
        };
        Ok((download, upload, connections, port))
    }

    pub(super) fn options_key(&mut self, key: KeyEvent) -> Option<Command> {
        let rows = self.option_rows();
        let row = rows.get(self.options_selection).copied();
        let on_text_row = row.is_some_and(OptionRow::is_text);
        match key.code {
            KeyCode::Esc => {
                self.screen = Screen::Prefix;
                None
            }
            KeyCode::Up => {
                self.options_selection = self.options_selection.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                self.options_selection = (self.options_selection + 1).min(rows.len() - 1);
                None
            }
            KeyCode::Enter => self.start_plan_or_check(),
            KeyCode::Char(' ') if !on_text_row => {
                if let Some(row) = row {
                    self.toggle_option(row);
                }
                None
            }
            KeyCode::Char('k') if !on_text_row => {
                self.options_selection = self.options_selection.saturating_sub(1);
                None
            }
            KeyCode::Char('j') if !on_text_row => {
                self.options_selection = (self.options_selection + 1).min(rows.len() - 1);
                None
            }
            code if on_text_row => {
                // Text rows edit their own field; peers accepts text, numeric
                // fields accept digits and editing keys only.
                if let Some(row) = row
                    && let Some(input) = self.option_input_mut(row)
                {
                    let event = KeyEvent::new(code, key.modifiers);
                    if matches!(
                        row,
                        OptionRow::Peers | OptionRow::IncludeFilters | OptionRow::ExcludeFilters
                    ) {
                        apply_text_key(input, event);
                    } else {
                        apply_digit_key(input, event);
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(super) fn toggle_option(&mut self, row: OptionRow) {
        match row {
            OptionRow::ForceReinstall => {
                self.options.force_reinstall = !self.options.force_reinstall
            }
            OptionRow::Manifest => self.options.manifest = !self.options.manifest,
            OptionRow::History => self.options.history = !self.options.history,
            OptionRow::DeleteOrphans => self.options.delete_orphans = !self.options.delete_orphans,
            OptionRow::LowSpace => {
                if self.options.low_space {
                    self.options.low_space = false;
                } else {
                    // Enabling requires acknowledging the non-atomic risk.
                    self.confirm = Some(Confirm::LowSpaceRisk);
                }
            }
            OptionRow::Dht
                if matches!(
                    self.source_mode,
                    SourceMode::Torrent | SourceMode::ShareCode
                ) =>
            {
                self.options.dht = !self.options.dht
            }
            OptionRow::Lsd
                if matches!(
                    self.source_mode,
                    SourceMode::Torrent | SourceMode::ShareCode
                ) =>
            {
                self.options.lsd = !self.options.lsd
            }
            _ => {}
        }
    }
}

/// Display width before the peers text inside its option row: the selection
/// prefix plus the row label (including its ": " suffix). The view caret and
/// the click-to-cursor mapping both derive it from here, so the rendered
/// caret and the click position always agree.
pub fn peers_text_column() -> usize {
    option_text_column(OptionRow::Peers)
}

/// Display width before a text option row's value (selection prefix, row
/// label, and ": ").
pub fn option_text_column(row: OptionRow) -> usize {
    2 + row.label().chars().count() + ": ".chars().count()
}
