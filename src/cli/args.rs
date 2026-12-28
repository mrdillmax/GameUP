use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "gameup",
    version,
    about = "Selective BitTorrent folder updater: updates any folder from an archive \
             transferring only the pieces with changed files. 7z/RAR archives fall back to a \
             clean full reinstall (old folder removed, archive fully unpacked)."
)]
pub(super) struct Cli {
    /// Interactive terminal UI (the default with no subcommand)
    #[command(subcommand)]
    pub(super) command: Option<Command>,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Show which files would change (does not modify anything)
    Plan(PlanArgs),
    /// Apply an update: selective for ZIP, full clean reinstall for 7z/RAR
    Update(UpdateArgs),
    /// Install an archive into a (new or empty) directory
    Install(InstallArgs),
    /// Create a .torrent for a single-file archive
    CreateTorrent(CreateTorrentArgs),
    /// Seed an archive to peers (long-running; Ctrl+C to stop)
    Seed(SeedArgs),
    /// Verify an installed target against an archive, torrent, or share code
    /// and optionally repair missing/modified files
    Verify(VerifyArgs),
    /// Share a folder with another person (prints a copyable share code)
    Share(ShareArgs),
    /// Clean temporary work data deferred by a previous operation
    Cleanup,
    /// Show disk usage of stored rollback history, or remove it with --clear
    History(HistoryArgs),
    /// Restore the previous version saved by an update run with --history
    Rollback(RollbackArgs),
    /// Save, list, remove, and launch named profiles (remembered target,
    /// source, prefix, and options)
    Profile(ProfileArgs),
    /// Diagnose the local environment for 7-Zip, permissions, disk, and network
    Doctor(DoctorArgs),
}

#[derive(Args)]
pub(super) struct DoctorArgs {
    /// Write an opt-in readable diagnostic log to this path
    #[arg(long = "log", value_name = "FILE")]
    pub(super) log: Option<PathBuf>,

    /// Check that a local archive is readable
    #[arg(long = "archive", value_name = "PATH")]
    pub(super) archive: Option<PathBuf>,
}

#[derive(Args)]
pub(super) struct HistoryArgs {
    /// Target directory to inspect/clear (omit to show or clear all targets)
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    pub(super) target_dir: Option<PathBuf>,

    /// Delete stored rollback history instead of listing it
    #[arg(long)]
    pub(super) clear: bool,
}

#[derive(Args)]
pub(super) struct RollbackArgs {
    /// Installed target directory to restore from rollback history
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    pub(super) target_dir: PathBuf,
}

#[derive(Args, Clone, Copy, Default)]
pub(super) struct NetworkArgs {
    /// Torrent download limit in KiB/s (0 = unlimited; default from settings)
    #[arg(long, value_name = "KIB_PER_SEC")]
    pub(super) download_limit: Option<u32>,

    /// Torrent upload limit in KiB/s (0 = unlimited; default from settings)
    #[arg(long, value_name = "KIB_PER_SEC")]
    pub(super) upload_limit: Option<u32>,

    /// Maximum torrent peer connections (0 = libtorrent default)
    #[arg(long, value_name = "N")]
    pub(super) max_connections: Option<u32>,

    /// TCP listen port for torrent sessions (0 = pick a free local port)
    #[arg(long, value_name = "PORT")]
    pub(super) listen_port: Option<u16>,
}

#[derive(Args, Clone)]
pub(super) struct TargetArgs {
    /// Installed target directory to update
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    pub(super) target_dir: PathBuf,

    /// Local archive (.zip, .7z or .rar)
    #[arg(long, value_name = "PATH", conflicts_with = "torrent")]
    pub(super) archive: Option<PathBuf>,

    /// Torrent file (.torrent) or magnet URI
    #[arg(long, value_name = "FILE|MAGNET", conflicts_with = "archive")]
    pub(super) torrent: Option<String>,

    /// Copyable share code from a GameUP folder share
    /// (`gameup://share/1/...`)
    #[arg(long = "share-code", value_name = "CODE", conflicts_with_all = ["archive", "torrent"])]
    pub(super) share_code: Option<String>,

    /// Only use archive entries under this prefix and strip it when mapping to
    /// local paths (e.g. "Crime Simulator/")
    #[arg(long, value_name = "PREFIX")]
    pub(super) prefix: Option<String>,

    /// Explicitly confirm deletion of local files absent from the new archive.
    #[arg(long)]
    pub(super) confirm_delete: bool,

    /// Keep this local file instead of deleting it (repeatable relative path).
    #[arg(long = "keep", value_name = "PATH")]
    pub(super) keep_files: Vec<PathBuf>,

    /// Record/update the optional `.gameup-manifest` for installed files.
    #[arg(long)]
    pub(super) manifest: bool,

    /// Keep previous replaced/deleted files for `gameup rollback` (opt-in;
    /// history is also cleaned up by `gameup history --clear`)
    #[arg(long)]
    pub(super) history: bool,

    /// Extra peer address for torrent mode, e.g. 127.0.0.1:6881 (repeatable)
    #[arg(long = "peer", value_name = "HOST:PORT")]
    pub(super) peers: Vec<String>,

    /// Enable DHT in torrent mode (useful for magnet links)
    #[arg(long)]
    pub(super) dht: bool,

    /// Enable local peer discovery in torrent mode
    #[arg(long)]
    pub(super) lsd: bool,

    /// Timeout in seconds for torrent metadata / piece waits
    #[arg(long, default_value_t = 600)]
    pub(super) timeout: u64,

    /// Force full reinstall even when the archive is a ZIP
    #[arg(long)]
    pub(super) force_reinstall: bool,

    /// Directory for temporary download work files (default: ~/.cache/gameup)
    #[arg(long, value_name = "DIR")]
    pub(super) work_dir: Option<PathBuf>,

    /// Path to the 7z executable used for 7z/RAR listing and extraction
    #[arg(long, value_name = "PATH")]
    pub(super) seven_zip: Option<PathBuf>,

    /// Non-atomic low-space mode: removes old files before writing new ones
    /// so only roughly the net change in disk space is required (requires
    /// --confirm-low-space-risk)
    #[arg(long)]
    pub(super) low_space: bool,

    /// Acknowledge that --low-space is non-atomic and interruption can
    /// corrupt or lose replaced files
    #[arg(long)]
    pub(super) confirm_low_space_risk: bool,

    /// Only install/update archive entries matching this glob (repeatable;
    /// patterns match installed relative paths; opt-in partial install)
    #[arg(long = "include", value_name = "GLOB")]
    pub(super) include_filters: Vec<String>,

    /// Skip archive entries matching this glob (repeatable; exclude wins over
    /// include; opt-in partial install)
    #[arg(long = "exclude", value_name = "GLOB")]
    pub(super) exclude_filters: Vec<String>,

    /// Expected SHA-256 fingerprint of the local archive (or share code info
    /// dictionary); fails loudly before changing the target on mismatch
    #[arg(long = "sha256", value_name = "HEX")]
    pub(super) expected_sha256: Option<String>,

    #[command(flatten)]
    pub(super) network: NetworkArgs,
}

#[derive(Args, Clone, Copy, Default)]
pub(super) struct ResumeArgs {
    /// Persist partial torrent downloads so an interrupted update can resume
    #[arg(long, conflicts_with = "discard_resume")]
    pub(super) resume: bool,

    /// Discard saved torrent resume data for this source before starting
    #[arg(long)]
    pub(super) discard_resume: bool,
}

#[derive(Args)]
pub(super) struct PlanArgs {
    #[command(flatten)]
    pub(super) target: TargetArgs,
}

#[derive(Args)]
pub(super) struct UpdateArgs {
    #[command(flatten)]
    pub(super) target: TargetArgs,

    #[command(flatten)]
    pub(super) resume: ResumeArgs,

    /// Simulate: show planned changes but do not touch the target directory
    #[arg(long)]
    pub(super) dry_run: bool,
}

#[derive(Args)]
pub(super) struct InstallArgs {
    #[command(flatten)]
    pub(super) target: TargetArgs,

    #[command(flatten)]
    pub(super) resume: ResumeArgs,

    /// Replace an existing non-empty target directory
    #[arg(long)]
    pub(super) force: bool,
}

#[derive(Args)]
pub(super) struct VerifyArgs {
    #[command(flatten)]
    pub(super) target: TargetArgs,

    /// Repair detected missing/modified files through the existing
    /// selective/fallback pipeline, then verify again
    #[arg(long)]
    pub(super) repair: bool,
}

#[derive(Args)]
pub(super) struct CreateTorrentArgs {
    /// Single-file archive to share (e.g. game.zip)
    pub(super) archive: PathBuf,

    /// Output .torrent path (default: <archive>.torrent)
    #[arg(short, long)]
    pub(super) output: Option<PathBuf>,

    /// Torrent piece size in KiB (0 = choose automatically)
    #[arg(long, default_value_t = 0)]
    pub(super) piece_size_kib: u32,
}

#[derive(Args)]
pub(super) struct ShareArgs {
    /// Folder to share directly (no temporary archive copy is made)
    pub(super) folder: PathBuf,

    /// Exclude a file or folder relative to the shared folder (repeatable;
    /// excluding a folder omits its whole subtree)
    #[arg(long = "exclude", value_name = "PATH")]
    pub(super) exclude: Vec<PathBuf>,

    /// Torrent piece size in KiB (0 = choose automatically)
    #[arg(long, default_value_t = 0)]
    pub(super) piece_size_kib: u32,

    /// TCP port to listen on for incoming peers (default: settings listen_port
    /// or 6881)
    #[arg(short, long)]
    pub(super) port: Option<u16>,

    #[command(flatten)]
    pub(super) network: NetworkArgs,

    /// Enable DHT (public internet peers; optional)
    #[arg(long)]
    pub(super) dht: bool,

    /// Enable local peer discovery
    #[arg(long)]
    pub(super) lsd: bool,

    /// IP address written into the share code (default: auto-detected local
    /// IPv4; use your ZeroTier/LAN address for a VPN share)
    #[arg(long, value_name = "IP")]
    pub(super) peer_ip: Option<String>,

    /// Build the torrent and print the share code/fingerprint without seeding
    #[arg(long)]
    pub(super) no_seed: bool,

    /// Also save the generated .torrent to this path
    #[arg(long, value_name = "FILE")]
    pub(super) output: Option<PathBuf>,
}

#[derive(Args)]
pub(super) struct ProfileArgs {
    #[command(subcommand)]
    pub(super) command: ProfileCommand,
}

#[derive(Subcommand)]
pub(super) enum ProfileCommand {
    /// Save or replace a named profile
    Save(Box<ProfileSaveArgs>),
    /// List saved profiles and warn about missing paths
    List,
    /// Remove a saved profile by name
    Remove(ProfileNameArgs),
    /// Show the update plan for a saved profile (does not modify anything)
    Plan(ProfileNameArgs),
    /// Apply the update described by a saved profile
    Update(ProfileNameArgs),
    /// Verify the target of a saved profile (and optionally repair it)
    Verify(ProfileVerifyArgs),
}

#[derive(Args)]
pub(super) struct ProfileNameArgs {
    /// Profile name
    pub(super) name: String,
}

#[derive(Args)]
pub(super) struct ProfileVerifyArgs {
    /// Profile name
    pub(super) name: String,

    /// Repair detected missing/modified files through the update pipeline
    #[arg(long)]
    pub(super) repair: bool,
}

#[derive(Args)]
pub(super) struct ProfileSaveArgs {
    /// Profile name
    pub(super) name: String,

    /// Installed target directory to update/verify
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    pub(super) target_dir: PathBuf,

    /// Local archive (.zip, .7z or .rar)
    #[arg(long, value_name = "PATH", conflicts_with_all = ["torrent", "share_code"])]
    pub(super) archive: Option<PathBuf>,

    /// Torrent file (.torrent) or magnet URI
    #[arg(long, value_name = "FILE|MAGNET", conflicts_with_all = ["archive", "share_code"])]
    pub(super) torrent: Option<String>,

    /// Copyable share code (`gameup://share/1/...`)
    #[arg(long = "share-code", value_name = "CODE", conflicts_with_all = ["archive", "torrent"])]
    pub(super) share_code: Option<String>,

    /// Only use archive entries under this prefix and strip it
    #[arg(long, value_name = "PREFIX")]
    pub(super) prefix: Option<String>,

    /// Force full reinstall even for ZIP archives
    #[arg(long)]
    pub(super) force_reinstall: bool,

    /// Record/update the optional `.gameup-manifest`
    #[arg(long)]
    pub(super) manifest: bool,

    /// Save opt-in rollback history (--history) in the profile
    #[arg(long)]
    pub(super) history: bool,

    /// Use non-atomic low-space mode (requires --confirm-low-space-risk)
    #[arg(long)]
    pub(super) low_space: bool,

    /// Acknowledge that --low-space is non-atomic
    #[arg(long)]
    pub(super) confirm_low_space_risk: bool,

    /// Save include filter globs in the profile (repeatable)
    #[arg(long = "include", value_name = "GLOB")]
    pub(super) include_filters: Vec<String>,

    /// Save exclude filter globs in the profile (repeatable)
    #[arg(long = "exclude", value_name = "GLOB")]
    pub(super) exclude_filters: Vec<String>,

    /// Extra peer address for torrent mode (repeatable)
    #[arg(long = "peer", value_name = "HOST:PORT")]
    pub(super) peers: Vec<String>,

    /// Enable DHT in torrent mode
    #[arg(long)]
    pub(super) dht: bool,

    /// Enable local peer discovery in torrent mode
    #[arg(long)]
    pub(super) lsd: bool,

    #[command(flatten)]
    pub(super) network: NetworkArgs,
}

#[derive(Args)]
pub(super) struct SeedArgs {
    /// Single-file archive to seed
    pub(super) archive: PathBuf,

    /// Existing .torrent for the archive (default: <archive>.torrent, created
    /// if missing)
    #[arg(long)]
    pub(super) torrent: Option<PathBuf>,

    /// Torrent piece size in KiB when creating the .torrent (0 = auto)
    #[arg(long, default_value_t = 0)]
    pub(super) piece_size_kib: u32,

    /// TCP port to listen on (default: settings listen_port or 6881)
    #[arg(short, long)]
    pub(super) port: Option<u16>,

    #[command(flatten)]
    pub(super) network: NetworkArgs,

    /// Enable DHT while seeding
    #[arg(long)]
    pub(super) dht: bool,
}
