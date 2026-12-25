use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use gameup::diff::ChangeReason;
use gameup::disk;
use gameup::doctor::{self, CheckStatus, DoctorOptions, OperationLog};
use gameup::filter::{FilterOptions, PARTIAL_WARNING};
use gameup::flow::{self, ShareRequest, ShareSessionEvent};
use gameup::format::{human, human_signed};
use gameup::history::{self, HistoryInfo};
use gameup::lifecycle::{DeferredCleanup, TemporaryGuard, deferred_cleanup_registry_path};
use gameup::profile::{Profile, ProfileOptions, ProfileStore, SourceDescriptor};
use gameup::reinstall::{self, ArchiveFormat, ReinstallOptions};
use gameup::settings::AppSettings;
use gameup::share::{
    self, ShareCode, ShareEvent, ShareInfo, ShareOptions, ShareProgress, ShareUpdateReport,
};
use gameup::lt::NetworkLimits;
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentReader, TorrentSourceSpec};
use gameup::updater::{self, PlanSummary, Progress, SelectiveOptions, UpdateEvent, UpdateReport};
use gameup::verify::{self, VerificationReport};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "gameup",
    version,
    about = "Selective BitTorrent folder updater: updates any folder from an archive \
             transferring only the pieces with changed files. 7z/RAR archives fall back to a \
             clean full reinstall (old folder removed, archive fully unpacked)."
)]
struct Cli {
    /// Write an opt-in readable operation log to FILE (no log by default)
    #[arg(long, global = true, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Interactive terminal UI (the default with no subcommand)
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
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
    /// Check environment, permissions, disk space, network port, and archive readability
    Doctor(DoctorArgs),
}

#[derive(Args)]
struct DoctorArgs {
    /// Target directory whose permissions and free space should be checked
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    target_dir: Option<PathBuf>,

    /// Archive to check for readability
    #[arg(long, value_name = "PATH")]
    archive: Option<PathBuf>,

    /// TCP listen port to test-bind (default: configured listen_port or a free port)
    #[arg(long, value_name = "PORT")]
    port: Option<u16>,

    /// Path to the 7z executable to check
    #[arg(long, value_name = "PATH")]
    seven_zip: Option<PathBuf>,
}

#[derive(Args)]
struct HistoryArgs {
    /// Target directory to inspect/clear (omit to show or clear all targets)
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    target_dir: Option<PathBuf>,

    /// Delete stored rollback history instead of listing it
    #[arg(long)]
    clear: bool,
}

#[derive(Args)]
struct RollbackArgs {
    /// Installed target directory to restore from rollback history
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    target_dir: PathBuf,
}

#[derive(Args, Clone, Copy, Default)]
struct NetworkArgs {
    /// Torrent download limit in KiB/s (0 = unlimited; default from settings)
    #[arg(long, value_name = "KIB_PER_SEC")]
    download_limit: Option<u32>,

    /// Torrent upload limit in KiB/s (0 = unlimited; default from settings)
    #[arg(long, value_name = "KIB_PER_SEC")]
    upload_limit: Option<u32>,

    /// Maximum torrent peer connections (0 = libtorrent default)
    #[arg(long, value_name = "N")]
    max_connections: Option<u32>,

    /// TCP listen port for torrent sessions (0 = pick a free local port)
    #[arg(long, value_name = "PORT")]
    listen_port: Option<u16>,
}

#[derive(Args, Clone)]
struct TargetArgs {
    /// Installed target directory to update
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    target_dir: PathBuf,

    /// Local archive (.zip, .7z or .rar)
    #[arg(long, value_name = "PATH", conflicts_with = "torrent")]
    archive: Option<PathBuf>,

    /// Torrent file (.torrent) or magnet URI
    #[arg(long, value_name = "FILE|MAGNET", conflicts_with = "archive")]
    torrent: Option<String>,

    /// Copyable share code from a GameUP folder share
    /// (`gameup://share/1/...`)
    #[arg(long = "share-code", value_name = "CODE", conflicts_with_all = ["archive", "torrent"])]
    share_code: Option<String>,

    /// Only use archive entries under this prefix and strip it when mapping to
    /// local paths (e.g. "Crime Simulator/")
    #[arg(long, value_name = "PREFIX")]
    prefix: Option<String>,

    /// Explicitly confirm deletion of local files absent from the new archive.
    #[arg(long)]
    confirm_delete: bool,

    /// Keep this local file instead of deleting it (repeatable relative path).
    #[arg(long = "keep", value_name = "PATH")]
    keep_files: Vec<PathBuf>,

    /// Record/update the optional `.gameup-manifest` for installed files.
    #[arg(long)]
    manifest: bool,

    /// Keep previous replaced/deleted files for `gameup rollback` (opt-in;
    /// history is also cleaned up by `gameup history --clear`)
    #[arg(long)]
    history: bool,

    /// Extra peer address for torrent mode, e.g. 127.0.0.1:6881 (repeatable)
    #[arg(long = "peer", value_name = "HOST:PORT")]
    peers: Vec<String>,

    /// Enable DHT in torrent mode (useful for magnet links)
    #[arg(long)]
    dht: bool,

    /// Enable local peer discovery in torrent mode
    #[arg(long)]
    lsd: bool,

    /// Timeout in seconds for torrent metadata / piece waits
    #[arg(long, default_value_t = 600)]
    timeout: u64,

    /// Force full reinstall even when the archive is a ZIP
    #[arg(long)]
    force_reinstall: bool,

    /// Directory for temporary download work files (default: ~/.cache/gameup)
    #[arg(long, value_name = "DIR")]
    work_dir: Option<PathBuf>,

    /// Path to the 7z executable used for 7z/RAR listing and extraction
    #[arg(long, value_name = "PATH")]
    seven_zip: Option<PathBuf>,

    /// Non-atomic low-space mode: removes old files before writing new ones
    /// so only roughly the net change in disk space is required (requires
    /// --confirm-low-space-risk)
    #[arg(long)]
    low_space: bool,

    /// Acknowledge that --low-space is non-atomic and interruption can
    /// corrupt or lose replaced files
    #[arg(long)]
    confirm_low_space_risk: bool,

    /// Only install/update archive entries matching this glob (repeatable;
    /// patterns match installed relative paths; opt-in partial install)
    #[arg(long = "include", value_name = "GLOB")]
    include_filters: Vec<String>,

    /// Skip archive entries matching this glob (repeatable; exclude wins over
    /// include; opt-in partial install)
    #[arg(long = "exclude", value_name = "GLOB")]
    exclude_filters: Vec<String>,

    #[command(flatten)]
    network: NetworkArgs,
}

#[derive(Args, Clone, Copy, Default)]
struct ResumeArgs {
    /// Persist partial torrent downloads so an interrupted update can resume
    #[arg(long, conflicts_with = "discard_resume")]
    resume: bool,

    /// Discard saved torrent resume data for this source before starting
    #[arg(long)]
    discard_resume: bool,
}

#[derive(Args)]
struct PlanArgs {
    #[command(flatten)]
    target: TargetArgs,
}

#[derive(Args)]
struct UpdateArgs {
    #[command(flatten)]
    target: TargetArgs,

    #[command(flatten)]
    resume: ResumeArgs,

    /// Simulate: show planned changes but do not touch the target directory
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
struct InstallArgs {
    #[command(flatten)]
    target: TargetArgs,

    #[command(flatten)]
    resume: ResumeArgs,

    /// Replace an existing non-empty target directory
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct VerifyArgs {
    #[command(flatten)]
    target: TargetArgs,

    /// Repair detected missing/modified files through the existing
    /// selective/fallback pipeline, then verify again
    #[arg(long)]
    repair: bool,
}

#[derive(Args)]
struct CreateTorrentArgs {
    /// Single-file archive to share (e.g. game.zip)
    archive: PathBuf,

    /// Output .torrent path (default: <archive>.torrent)
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Torrent piece size in KiB (0 = choose automatically)
    #[arg(long, default_value_t = 0)]
    piece_size_kib: u32,
}

#[derive(Args)]
struct ShareArgs {
    /// Folder to share directly (no temporary archive copy is made)
    folder: PathBuf,

    /// Exclude a file or folder relative to the shared folder (repeatable;
    /// excluding a folder omits its whole subtree)
    #[arg(long = "exclude", value_name = "PATH")]
    exclude: Vec<PathBuf>,

    /// Torrent piece size in KiB (0 = choose automatically)
    #[arg(long, default_value_t = 0)]
    piece_size_kib: u32,

    /// TCP port to listen on for incoming peers (default: settings listen_port
    /// or 6881)
    #[arg(short, long)]
    port: Option<u16>,

    #[command(flatten)]
    network: NetworkArgs,

    /// Enable DHT (public internet peers; optional)
    #[arg(long)]
    dht: bool,

    /// Enable local peer discovery
    #[arg(long)]
    lsd: bool,

    /// IP address written into the share code (default: auto-detected local
    /// IPv4; use your ZeroTier/LAN address for a VPN share)
    #[arg(long, value_name = "IP")]
    peer_ip: Option<String>,

    /// Build the torrent and print the share code/fingerprint without seeding
    #[arg(long)]
    no_seed: bool,

    /// Also save the generated .torrent to this path
    #[arg(long, value_name = "FILE")]
    output: Option<PathBuf>,
}

#[derive(Args)]
struct ProfileArgs {
    #[command(subcommand)]
    command: ProfileCommand,
}

#[derive(Subcommand)]
enum ProfileCommand {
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
struct ProfileNameArgs {
    /// Profile name
    name: String,
}

#[derive(Args)]
struct ProfileVerifyArgs {
    /// Profile name
    name: String,

    /// Repair detected missing/modified files through the update pipeline
    #[arg(long)]
    repair: bool,
}

#[derive(Args)]
struct ProfileSaveArgs {
    /// Profile name
    name: String,

    /// Installed target directory to update/verify
    #[arg(long = "target-dir", visible_alias = "game-dir", value_name = "DIR")]
    target_dir: PathBuf,

    /// Local archive (.zip, .7z or .rar)
    #[arg(long, value_name = "PATH", conflicts_with_all = ["torrent", "share_code"])]
    archive: Option<PathBuf>,

    /// Torrent file (.torrent) or magnet URI
    #[arg(long, value_name = "FILE|MAGNET", conflicts_with_all = ["archive", "share_code"])]
    torrent: Option<String>,

    /// Copyable share code (`gameup://share/1/...`)
    #[arg(long = "share-code", value_name = "CODE", conflicts_with_all = ["archive", "torrent"])]
    share_code: Option<String>,

    /// Only use archive entries under this prefix and strip it
    #[arg(long, value_name = "PREFIX")]
    prefix: Option<String>,

    /// Force full reinstall even for ZIP archives
    #[arg(long)]
    force_reinstall: bool,

    /// Record/update the optional `.gameup-manifest`
    #[arg(long)]
    manifest: bool,

    /// Save opt-in rollback history (--history) in the profile
    #[arg(long)]
    history: bool,

    /// Use non-atomic low-space mode (requires --confirm-low-space-risk)
    #[arg(long)]
    low_space: bool,

    /// Acknowledge that --low-space is non-atomic
    #[arg(long)]
    confirm_low_space_risk: bool,

    /// Save include filter globs in the profile (repeatable)
    #[arg(long = "include", value_name = "GLOB")]
    include_filters: Vec<String>,

    /// Save exclude filter globs in the profile (repeatable)
    #[arg(long = "exclude", value_name = "GLOB")]
    exclude_filters: Vec<String>,

    /// Extra peer address for torrent mode (repeatable)
    #[arg(long = "peer", value_name = "HOST:PORT")]
    peers: Vec<String>,

    /// Enable DHT in torrent mode
    #[arg(long)]
    dht: bool,

    /// Enable local peer discovery in torrent mode
    #[arg(long)]
    lsd: bool,

    #[command(flatten)]
    network: NetworkArgs,
}

#[derive(Args)]
struct SeedArgs {
    /// Single-file archive to seed
    archive: PathBuf,

    /// Existing .torrent for the archive (default: <archive>.torrent, created
    /// if missing)
    #[arg(long)]
    torrent: Option<PathBuf>,

    /// Torrent piece size in KiB when creating the .torrent (0 = auto)
    #[arg(long, default_value_t = 0)]
    piece_size_kib: u32,

    /// TCP port to listen on (default: settings listen_port or 6881)
    #[arg(short, long)]
    port: Option<u16>,

    #[command(flatten)]
    network: NetworkArgs,

    /// Enable DHT while seeding
    #[arg(long)]
    dht: bool,
}

static OPLOG: OnceLock<Mutex<Option<OperationLog>>> = OnceLock::new();
static LOG_WARNED: AtomicBool = AtomicBool::new(false);

fn init_log(path: Option<&Path>) -> Result<()> {
    let log = match path {
        Some(path) => Some(
            OperationLog::create(path)
                .with_context(|| format!("cannot open operation log '{}'", path.display()))?,
        ),
        None => None,
    };
    let _ = OPLOG.set(Mutex::new(log));
    Ok(())
}

fn warn_log_error(err: &std::io::Error) {
    if !LOG_WARNED.swap(true, Ordering::Relaxed) {
        eprintln!("warning: operation log could not be written: {err}");
    }
}

fn log_phase(phase: &str) {
    if let Some(lock) = OPLOG.get()
        && let Ok(mut guard) = lock.lock()
        && let Some(log) = guard.as_mut()
        && let Err(err) = log.phase(phase)
    {
        warn_log_error(&err);
    }
}

fn log_line(kind: &str, message: &str) {
    if let Some(lock) = OPLOG.get()
        && let Ok(mut guard) = lock.lock()
        && let Some(log) = guard.as_mut()
        && let Err(err) = log.line(kind, message)
    {
        warn_log_error(&err);
    }
}

fn finish_log() {
    if let Some(lock) = OPLOG.get()
        && let Ok(mut guard) = lock.lock()
        && let Some(log) = guard.as_mut()
        && let Err(err) = log.flush()
    {
        warn_log_error(&err);
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    init_log(cli.log.as_deref())?;
    let result = match cli.command {
        // No subcommand: the interactive TUI over the same library core.
        None => gameup::tui::app::run().context("interactive TUI failed"),
        Some(Command::Plan(args)) => {
            log_phase("command: plan");
            cmd_plan(args.target)
        }
        Some(Command::Update(args)) => {
            log_phase("command: update");
            cmd_update(args)
        }
        Some(Command::Install(args)) => {
            log_phase("command: install");
            cmd_install(args)
        }
        Some(Command::Verify(args)) => {
            log_phase("command: verify");
            cmd_verify(args)
        }
        Some(Command::CreateTorrent(args)) => {
            log_phase("command: create-torrent");
            cmd_create_torrent(args)
        }
        Some(Command::Seed(args)) => {
            log_phase("command: seed");
            cmd_seed(args)
        }
        Some(Command::Share(args)) => {
            log_phase("command: share");
            cmd_share(args)
        }
        Some(Command::Cleanup) => {
            log_phase("command: cleanup");
            cmd_cleanup()
        }
        Some(Command::History(args)) => {
            log_phase("command: history");
            cmd_history(args)
        }
        Some(Command::Rollback(args)) => {
            log_phase("command: rollback");
            cmd_rollback(args)
        }
        Some(Command::Profile(args)) => {
            log_phase("command: profile");
            cmd_profile(args)
        }
        Some(Command::Doctor(args)) => {
            log_phase("command: doctor");
            cmd_doctor(args)
        }
    };
    if let Err(err) = &result {
        log_line("error", &err.to_string());
    }
    finish_log();
    result
}

fn cmd_doctor(args: DoctorArgs) -> Result<()> {
    let settings = load_settings();
    let port = args
        .port
        .or_else(|| (settings.listen_port != 0).then_some(settings.listen_port));
    let options = DoctorOptions {
        seven_zip: args.seven_zip,
        target_dir: args.target_dir,
        archive: args.archive,
        port,
        config_dir: None,
        cache_dir: None,
    };
    log_phase("running environment checks");
    let report = doctor::run_doctor(&options);
    for check in &report.checks {
        println!("{} {}: {}", check.status.label(), check.name, check.message);
        log_line(
            if check.status == CheckStatus::Pass {
                "check-pass"
            } else {
                "check-fail"
            },
            &format!("{}: {}", check.name, check.message),
        );
    }
    if report.is_ok() {
        println!("Doctor: all {} check(s) passed.", report.checks.len());
        Ok(())
    } else {
        bail!(
            "doctor found {} failed check(s); fix the items marked FAIL above",
            report.failure_count()
        );
    }
}

fn cmd_profile(args: ProfileArgs) -> Result<()> {
    match args.command {
        ProfileCommand::Save(save) => profile_save(*save),
        ProfileCommand::List => profile_list(),
        ProfileCommand::Remove(args) => profile_remove(&args.name),
        ProfileCommand::Plan(args) => profile_run(&args.name, ProfileRun::Plan),
        ProfileCommand::Update(args) => profile_run(&args.name, ProfileRun::Update),
        ProfileCommand::Verify(args) => profile_run(
            &args.name,
            ProfileRun::Verify {
                repair: args.repair,
            },
        ),
    }
}

#[derive(Clone, Copy)]
enum ProfileRun {
    Plan,
    Update,
    Verify { repair: bool },
}

fn profile_save(args: ProfileSaveArgs) -> Result<()> {
    if args.low_space && !args.confirm_low_space_risk {
        bail!("--low-space is non-atomic; pass --confirm-low-space-risk to save it in a profile");
    }
    let source = if let Some(archive) = args.archive {
        SourceDescriptor::Archive(archive)
    } else if let Some(torrent) = args.torrent {
        SourceDescriptor::Torrent(torrent)
    } else if let Some(code) = args.share_code {
        SourceDescriptor::ShareCode(code)
    } else {
        bail!("a source is required: --archive <PATH>, --torrent <FILE|MAGNET>, or --share-code <CODE>");
    };
    let settings = load_settings();
    let net = resolve_network(&args.network, &settings);
    let profile = Profile {
        name: args.name,
        target_dir: args.target_dir,
        source,
        prefix: args.prefix,
        options: ProfileOptions {
            force_reinstall: args.force_reinstall,
            manifest: args.manifest,
            history: args.history,
            delete_orphans: true,
            low_space: args.low_space,
            dht: args.dht,
            lsd: args.lsd,
            peers: args.peers,
            download_limit_kib: net.download_limit_kib,
            upload_limit_kib: net.upload_limit_kib,
            max_connections: net.max_connections,
            listen_port: net.listen_port,
            include_filters: args.include_filters,
            exclude_filters: args.exclude_filters,
        },
    };
    let path = ProfileStore::default_path();
    let mut store = ProfileStore::load_optional(&path)
        .with_context(|| format!("cannot read profiles '{}'", path.display()))?;
    store.upsert(profile.clone())?;
    store
        .save(&path)
        .with_context(|| format!("cannot write profiles '{}'", path.display()))?;
    log_line(
        "profile",
        &format!(
            "saved profile '{}': {} -> {}",
            profile.name,
            profile.source.text(),
            profile.target_dir.display()
        ),
    );
    println!(
        "Saved profile '{}': {} -> {}",
        profile.name,
        profile.source.text(),
        profile.target_dir.display()
    );
    Ok(())
}

fn profile_list() -> Result<()> {
    let path = ProfileStore::default_path();
    let store = ProfileStore::load_optional(&path)
        .with_context(|| format!("cannot read profiles '{}'", path.display()))?;
    if store.profiles().is_empty() {
        println!("No saved profiles.");
        return Ok(());
    }
    for profile in store.profiles() {
        let prefix = profile.prefix.as_deref().unwrap_or("(none)");
        println!("{}", profile.name);
        println!("  source: {}", profile.source.text());
        println!("  target: {}", profile.target_dir.display());
        println!("  prefix: {prefix}");
        println!(
            "  options: force_reinstall={} manifest={} history={} delete_orphans={} low_space={} \
             dht={} lsd={} peers=[{}] download_limit_kib={} upload_limit_kib={} \
             max_connections={} listen_port={} filters=[{}]",
            profile.options.force_reinstall,
            profile.options.manifest,
            profile.options.history,
            profile.options.delete_orphans,
            profile.options.low_space,
            profile.options.dht,
            profile.options.lsd,
            profile.options.peers.join(", "),
            profile.options.download_limit_kib,
            profile.options.upload_limit_kib,
            profile.options.max_connections,
            profile.options.listen_port,
            FilterOptions {
                include: profile.options.include_filters.clone(),
                exclude: profile.options.exclude_filters.clone(),
            }
            .describe()
        );
        if let Err(err) = profile.check_paths() {
            eprintln!("warning: {err}");
        }
    }
    Ok(())
}

fn profile_remove(name: &str) -> Result<()> {
    let path = ProfileStore::default_path();
    let mut store = ProfileStore::load_optional(&path)
        .with_context(|| format!("cannot read profiles '{}'", path.display()))?;
    let removed = store.remove(name)?;
    store
        .save(&path)
        .with_context(|| format!("cannot write profiles '{}'", path.display()))?;
    log_line("profile", &format!("removed profile '{}'", removed.name));
    println!("Removed profile '{}'.", removed.name);
    Ok(())
}

fn profile_to_target(profile: &Profile) -> TargetArgs {
    let options = &profile.options;
    let (archive, torrent, share_code) = match &profile.source {
        SourceDescriptor::Archive(path) => (Some(path.clone()), None, None),
        SourceDescriptor::Torrent(source) => (None, Some(source.clone()), None),
        SourceDescriptor::ShareCode(code) => (None, None, Some(code.clone())),
    };
    TargetArgs {
        target_dir: profile.target_dir.clone(),
        archive,
        torrent,
        share_code,
        prefix: profile.prefix.clone(),
        confirm_delete: false,
        keep_files: Vec::new(),
        manifest: options.manifest,
        history: options.history,
        peers: options.peers.clone(),
        dht: options.dht,
        lsd: options.lsd,
        timeout: 600,
        force_reinstall: options.force_reinstall,
        work_dir: None,
        seven_zip: None,
        low_space: options.low_space,
        confirm_low_space_risk: options.low_space,
        include_filters: options.include_filters.clone(),
        exclude_filters: options.exclude_filters.clone(),
        network: NetworkArgs {
            download_limit: Some(options.download_limit_kib),
            upload_limit: Some(options.upload_limit_kib),
            max_connections: Some(options.max_connections),
            listen_port: Some(options.listen_port),
        },
    }
}

fn profile_run(name: &str, run: ProfileRun) -> Result<()> {
    let path = ProfileStore::default_path();
    let store = ProfileStore::load_optional(&path)
        .with_context(|| format!("cannot read profiles '{}'", path.display()))?;
    let profile = store.get(name).cloned().ok_or_else(|| {
        anyhow::anyhow!(
            "profile '{name}' not found in '{}'",
            path.display()
        )
    })?;
    profile.check_paths()?;
    let target = profile_to_target(&profile);
    match run {
        ProfileRun::Plan => cmd_plan(target),
        ProfileRun::Update => cmd_update(UpdateArgs {
            target,
            resume: ResumeArgs::default(),
            dry_run: false,
        }),
        ProfileRun::Verify { repair } => cmd_verify(VerifyArgs { target, repair }),
    }
}

fn disk_budget_options(target: &TargetArgs) -> disk::DiskBudgetOptions {
    disk::DiskBudgetOptions {
        low_space_mode: target.low_space,
        confirm_low_space_risk: target.confirm_low_space_risk,
        available_space_override: None,
    }
}

fn filter_options(target: &TargetArgs) -> FilterOptions {
    FilterOptions {
        include: target.include_filters.clone(),
        exclude: target.exclude_filters.clone(),
    }
}

fn selective_options(target: &TargetArgs) -> SelectiveOptions {
    SelectiveOptions {
        include_prefix: target.prefix.clone(),
        // C4 orphan detection is enabled by default for update/plan.
        delete_orphans: true,
        deletion: gameup::diff::DeletionOptions {
            keep_files: target.keep_files.iter().cloned().collect::<BTreeSet<_>>(),
            confirm_delete: target.confirm_delete,
        },
        use_manifest: target.manifest,
        history: history_options(target),
        disk: disk_budget_options(target),
        filters: filter_options(target),
    }
}

fn history_options(target: &TargetArgs) -> history::HistoryOptions {
    history::HistoryOptions {
        enabled: target.history,
        root: None,
    }
}

fn reinstall_options(target: &TargetArgs) -> ReinstallOptions {
    let mut tools = reinstall::ToolConfig::default();
    if let Some(p) = &target.seven_zip {
        tools.seven_zip = p.clone();
    }
    ReinstallOptions {
        include_prefix: target.prefix.clone(),
        tools,
        deletion: gameup::diff::DeletionOptions {
            keep_files: target.keep_files.iter().cloned().collect::<BTreeSet<_>>(),
            confirm_delete: target.confirm_delete,
        },
        use_manifest: target.manifest,
        history: history_options(target),
        disk: disk_budget_options(target),
        filters: filter_options(target),
    }
}

fn require_source(target: &TargetArgs) -> Result<()> {
    if target.archive.is_none() && target.torrent.is_none() && target.share_code.is_none() {
        bail!(
            "a source is required: --archive <PATH>, --torrent <FILE|MAGNET>, or --share-code <CODE>"
        );
    }
    Ok(())
}

fn share_options(target: &TargetArgs) -> ShareOptions {
    ShareOptions {
        deletion: gameup::diff::DeletionOptions {
            keep_files: target.keep_files.iter().cloned().collect::<BTreeSet<_>>(),
            confirm_delete: target.confirm_delete,
        },
        delete_orphans: true,
        use_manifest: target.manifest,
        history: history_options(target),
        disk: disk_budget_options(target),
    }
}

fn share_progress() -> ShareProgress {
    ShareProgress::new(|event| {
        log_share_event(event);
        print_share_event(event);
    })
}

fn resolve_torrent_spec(target: &TargetArgs) -> Result<TorrentSourceSpec> {
    let t = target
        .torrent
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("--torrent is required"))?;
    if t.starts_with("magnet:") {
        Ok(TorrentSourceSpec::Magnet(t.clone()))
    } else if t.starts_with("http://") || t.starts_with("https://") {
        bail!(
            "http(s) URLs are not fetched directly; download the .torrent file or use a magnet URI"
        )
    } else {
        let bytes = std::fs::read(t).with_context(|| format!("cannot read torrent file '{t}'"))?;
        Ok(TorrentSourceSpec::Bytes(bytes))
    }
}

/// Temporary work directory guard: removed when dropped.
struct WorkDir {
    guard: TemporaryGuard,
}

impl WorkDir {
    fn create(target: &TargetArgs) -> Result<Self> {
        let base = match &target.work_dir {
            Some(p) => p.clone(),
            None => {
                let cache = std::env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                    .unwrap_or_else(std::env::temp_dir);
                cache.join("gameup")
            }
        };
        let path = base.join(format!("work-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let guard = TemporaryGuard::new(&path)
            .with_context(|| format!("cannot create work directory '{}'", path.display()))?;
        Ok(Self { guard })
    }

    fn path(&self) -> &std::path::Path {
        self.guard.path()
    }

    fn finish(&mut self) -> Result<()> {
        if completion_prompt_enabled() {
            println!("Temporary work data can be deleted now or kept for later cleanup.");
            println!("Delete now? [y/N]");
            let mut answer = String::new();
            let _ = std::io::stdin().read_line(&mut answer);
            if answer.trim().eq_ignore_ascii_case("y") {
                let bytes = self
                    .guard
                    .cleanup_now()
                    .with_context(|| "failed to clean temporary work data")?;
                println!("Cleaned temporary work data ({bytes} bytes).");
                return Ok(());
            }
            let registry_path = deferred_cleanup_registry_path();
            let mut registry = DeferredCleanup::load_optional(&registry_path)?;
            registry.register(self.guard.path().to_path_buf());
            registry.save(&registry_path)?;
            self.guard.defer_cleanup();
            println!("Temporary work data kept for later cleanup.");
            return Ok(());
        }

        let bytes = self
            .guard
            .cleanup_now()
            .with_context(|| "failed to clean temporary work data")?;
        if bytes > 0 {
            println!("Cleaned temporary work data ({bytes} bytes).");
        }
        Ok(())
    }
}

fn cmd_history(args: HistoryArgs) -> Result<()> {
    let root = history::default_root();
    if args.clear {
        let report = history::cleanup(&root, args.target_dir.as_deref())?;
        if report.removed_entries == 0 {
            println!("No rollback history to clear.");
        } else {
            println!(
                "Cleared {} rollback history entr{} ({} bytes freed).",
                report.removed_entries,
                if report.removed_entries == 1 { "y" } else { "ies" },
                report.bytes_freed
            );
        }
        return Ok(());
    }
    if let Some(target) = args.target_dir {
        match history::lookup(&root, &target)? {
            Some(info) => print_history(&info),
            None => println!("No rollback history for '{}'.", target.display()),
        }
        return Ok(());
    }
    let entries = history::list(&root)?;
    if entries.is_empty() {
        println!("No rollback history.");
    } else {
        for info in &entries {
            print_history(info);
        }
    }
    Ok(())
}

fn print_history(info: &HistoryInfo) {
    println!("Rollback history for {}:", info.state.target.display());
    println!("  mode: {}", info.state.mode.label());
    println!("  backed up files: {}", info.state.files.len());
    println!("  added files: {}", info.state.added.len());
    println!(
        "  stored: {} ({} bytes stored)",
        human(info.stored_bytes),
        info.stored_bytes
    );
    println!("  created (unix): {}", info.state.created_unix_secs);
}

fn cmd_rollback(args: RollbackArgs) -> Result<()> {
    let root = history::default_root();
    let report = history::rollback(&root, &args.target_dir)?;
    log_line(
        "rollback",
        &format!(
            "restored {} file(s), {} bytes; removed {} added file(s); freed {} bytes",
            report.restored_files,
            report.bytes_restored,
            report.removed_added,
            report.history_bytes_freed
        ),
    );
    println!(
        "Restored {} file(s) ({} bytes restored); removed {} file(s) added by the update; \
         freed {} history bytes.",
        report.restored_files,
        report.bytes_restored,
        report.removed_added,
        report.history_bytes_freed
    );
    Ok(())
}

fn cmd_cleanup() -> Result<()> {
    let registry_path = deferred_cleanup_registry_path();
    let mut registry = DeferredCleanup::load_optional(&registry_path)?;
    if registry.items().is_empty() {
        println!("No deferred cleanup data.");
        return Ok(());
    }

    println!("Deferred cleanup items:");
    for path in registry.items() {
        println!("  {}", path.display());
    }
    let report = registry.cleanup()?;
    match std::fs::remove_file(&registry_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "cannot remove cleanup registry '{}'",
                    registry_path.display()
                )
            });
        }
    }
    log_line(
        "cleanup",
        &format!(
            "freed {} bytes from {} deferred item(s)",
            report.bytes_freed,
            report.removed_items.len()
        ),
    );
    println!(
        "Cleaned {} bytes from {} deferred items.",
        report.bytes_freed,
        report.removed_items.len()
    );
    Ok(())
}

fn completion_prompt_enabled() -> bool {
    AppSettings::load_optional(&AppSettings::default_path())
        .map(|settings| settings.completion_prompt)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ResolvedNetwork {
    download_limit_kib: u32,
    upload_limit_kib: u32,
    max_connections: u32,
    listen_port: u16,
}

fn load_settings() -> AppSettings {
    AppSettings::load_optional(&AppSettings::default_path()).unwrap_or_default()
}

fn resolve_network(network: &NetworkArgs, settings: &AppSettings) -> ResolvedNetwork {
    ResolvedNetwork {
        download_limit_kib: network.download_limit.unwrap_or(settings.download_limit_kib),
        upload_limit_kib: network.upload_limit.unwrap_or(settings.upload_limit_kib),
        max_connections: network.max_connections.unwrap_or(settings.max_connections),
        listen_port: network.listen_port.unwrap_or(settings.listen_port),
    }
}

fn network_limits(net: &ResolvedNetwork) -> NetworkLimits {
    NetworkLimits {
        download_limit: net.download_limit_kib.saturating_mul(1024),
        upload_limit: net.upload_limit_kib.saturating_mul(1024),
        max_connections: net.max_connections,
    }
}

fn resolved_port(cli_port: Option<u16>, net_port: u16, fallback: u16) -> u16 {
    cli_port.unwrap_or(if net_port == 0 { fallback } else { net_port })
}

fn torrent_config(
    target: &TargetArgs,
    work: &WorkDir,
    resume: ResumeArgs,
) -> Result<TorrentConfig> {
    let settings = load_settings();
    let net = resolve_network(&target.network, &settings);
    let listen_port = if net.listen_port == 0 {
        torrent::pick_free_port().context("cannot pick a free local port")?
    } else {
        net.listen_port
    };
    let limits = network_limits(&net);
    Ok(TorrentConfig {
        save_dir: work.path().to_path_buf(),
        listen_port,
        initial_peers: target.peers.clone(),
        enable_dht: target.dht,
        enable_lsd: target.lsd,
        enable_upnp: false,
        download_limit: limits.download_limit,
        upload_limit: limits.upload_limit,
        max_connections: limits.max_connections,
        timeout: Duration::from_secs(target.timeout.max(1)),
        resume_root: (resume.resume || resume.discard_resume)
            .then(gameup::resume::default_root),
        discard_resume: resume.discard_resume,
        cancel: None,
    })
}

/// Report existing resume cache usage and how to continue or discard it.
fn print_resume_notice(spec: &TorrentSourceSpec, resume: ResumeArgs) {
    let root = gameup::resume::default_root();
    let existing = match gameup::resume::lookup_source(&root, spec) {
        Ok(info) => info,
        Err(err) => {
            eprintln!("Warning: cannot read saved resume data: {err}");
            return;
        }
    };
    match (resume.resume, resume.discard_resume, existing) {
        (_, _, Some(info)) if resume.discard_resume => println!(
            "Discarding saved resume data ({}) before starting fresh.",
            human(info.allocated_bytes)
        ),
        (true, _, Some(info)) => println!(
            "Continuing from saved partial torrent download ({} saved).",
            human(info.allocated_bytes)
        ),
        (true, _, None) => println!(
            "Resume is enabled: partial torrent data will be kept if the update is interrupted."
        ),
        (false, false, Some(info)) => println!(
            "Saved resume data is available ({}); pass --resume to continue it or \
             --discard-resume to remove it.",
            human(info.allocated_bytes)
        ),
        _ => {}
    }
}

fn reject_share_filters(target: &TargetArgs) -> Result<()> {
    if filter_options(target).is_active() {
        bail!("--include/--exclude filters apply to archive/torrent sources, not share codes");
    }
    Ok(())
}

fn cmd_plan(target: TargetArgs) -> Result<()> {
    require_source(&target)?;
    filter_options(&target).validate()?;
    if let Some(code_text) = &target.share_code {
        reject_share_filters(&target)?;
        let code = ShareCode::decode(code_text)?;
        let work = WorkDir::create(&target)?;
        let config = torrent_config(&target, &work, ResumeArgs::default())?;
        let progress = share_progress();
        share::plan_share_update(
            &code,
            config,
            &target.target_dir,
            &share_options(&target),
            &progress,
        )?;
        return Ok(());
    }
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        let format = reinstall::detect_format(archive)?;
        match format {
            ArchiveFormat::Zip
                if !target.force_reinstall
                    && reinstall::can_selectively_update_archive(&format, archive) =>
            {
                updater::plan_from_local_archive(
                    archive,
                    &target.target_dir,
                    &selective_options(&target),
                    &progress,
                )?;
            }
            _ => {
                log_phase("plan full reinstall");
                let plan = reinstall::plan_reinstall(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                )?;
                println!("Full reinstall ({}) planned:", plan.format.label());
                println!("  Reason: {}", plan.reason);
                log_line(
                    "plan",
                    &format!(
                        "full reinstall ({}): {} new, {} modified, {} deleted, {} unchanged",
                        plan.format.label(),
                        plan.plan.new_files(),
                        plan.plan.modified_files(),
                        plan.plan.delete_files.len(),
                        plan.plan.unchanged_count
                    ),
                );
                print_plan(&plan.plan, true);
            }
        }
        return Ok(());
    }

    // Torrent target: open session, probe format, plan according to format.
    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, ResumeArgs::default());
    let work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, ResumeArgs::default())?;
    let mut reader = TorrentReader::open(spec, config)?;
    let format = match reinstall::format_from_name(&reader.file_name) {
        Some(f) => Some(f),
        None => {
            let mut magic = [0u8; 6];
            let n = reader.read(&mut magic)?;
            reader.seek(SeekFrom::Start(0))?;
            reinstall::detect_format_magic(&magic[..n])
        }
    };
    if format == Some(ArchiveFormat::Zip) && !target.force_reinstall {
        updater::plan_from_open_torrent(
            reader,
            &target.target_dir,
            &selective_options(&target),
            &progress,
        )?;
    } else {
        let label = format.map(|f| f.label()).unwrap_or("non-ZIP");
        let archive_size = reader.total_size;
        let why = if target.force_reinstall {
            "--force-reinstall was requested"
        } else {
            "selective extraction is not possible"
        };
        println!(
            "{label} archive in torrent: {why}, so `update` will download the full archive and \
             perform a clean reinstall (old target folder removed, archive fully unpacked). Showing \
             the exact change list requires the archive; run `gameup update` (or `gameup plan \
             --archive <path>` on a downloaded copy)."
        );
        log_line(
            "plan",
            &format!(
                "{label} archive in torrent: {why}; full archive reinstall required"
            ),
        );
        let filters = filter_options(&target);
        if filters.is_active() {
            println!("Filters: {}", filters.describe());
            println!("Warning: {PARTIAL_WARNING}");
        }
        if let Some(space) = disk::disk_space_for_path(&target.target_dir) {
            println!(
                "Disk space: {} free of {} on target filesystem; full archive is {} (unpacked size \
                 is checked during extraction).",
                human(space.available),
                human(space.total),
                human(archive_size)
            );
        }
    }
    Ok(())
}

fn receive_share_code(target: &TargetArgs) -> Result<()> {
    reject_share_filters(target)?;
    let code_text = target
        .share_code
        .as_deref()
        .context("share-code source is missing")?;
    let code = ShareCode::decode(code_text)?;
    let mut work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    let progress = share_progress();
    share::receive_share_update(
        &code,
        config,
        &target.target_dir,
        &share_options(target),
        &progress,
    )?;
    work.finish()
}

fn cmd_update(args: UpdateArgs) -> Result<()> {
    let UpdateArgs {
        target,
        resume,
        dry_run,
    } = args;
    require_source(&target)?;
    filter_options(&target).validate()?;
    if dry_run {
        return cmd_plan(target);
    }
    if target.share_code.is_some() {
        receive_share_code(&target)?;
        return Ok(());
    }
    let progress = make_progress(true);

    if let Some(archive) = &target.archive {
        let format = reinstall::detect_format(archive)?;
        match format {
            ArchiveFormat::Zip
                if !target.force_reinstall
                    && reinstall::can_selectively_update_archive(&format, archive) =>
            {
                updater::selective_update_from_archive(
                    archive,
                    &target.target_dir,
                    &selective_options(&target),
                    &progress,
                )?;
            }
            _ => {
                reinstall::reinstall_archive(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                    &progress,
                )?;
            }
        }
        return Ok(());
    }

    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, resume);
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, resume)?;
    match updater::update_from_torrent_auto(
        spec,
        config,
        &target.target_dir,
        &selective_options(&target),
        &reinstall_options(&target),
        target.force_reinstall,
        &progress,
    )? {
        updater::UpdateOutcome::Selective(report) => {
            if report.plan.changed.is_empty() && report.files_deleted == 0 {
                // Complete event already printed the summary.
            }
        }
        updater::UpdateOutcome::Reinstall(_) => {}
    }
    work.finish()?;
    Ok(())
}

fn cmd_install(args: InstallArgs) -> Result<()> {
    let InstallArgs {
        target,
        resume,
        force,
    } = args;
    require_source(&target)?;
    filter_options(&target).validate()?;
    match std::fs::metadata(&target.target_dir) {
        Ok(meta) if meta.is_dir() => {
            let non_empty = std::fs::read_dir(&target.target_dir)
                .with_context(|| format!("cannot read '{}'", target.target_dir.display()))?
                .next()
                .is_some();
            if non_empty && !force {
                bail!(
                    "target directory '{}' already exists and is not empty; pass --force to install over it",
                    target.target_dir.display()
                );
            }
        }
        Ok(_) => bail!(
            "game path '{}' exists and is not a directory",
            target.target_dir.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("cannot inspect '{}'", target.target_dir.display()));
        }
    }
    if target.share_code.is_some() {
        receive_share_code(&target)?;
        return Ok(());
    }
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        let format = reinstall::detect_format(archive)?;
        match format {
            ArchiveFormat::Zip
                if !force && reinstall::can_selectively_update_archive(&format, archive) =>
            {
                let mut options = selective_options(&target);
                options.delete_orphans = true;
                updater::selective_update_from_archive(
                    archive,
                    &target.target_dir,
                    &options,
                    &progress,
                )?;
            }
            _ => {
                reinstall::reinstall_archive(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                    &progress,
                )?;
            }
        }
        return Ok(());
    }

    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, resume);
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, resume)?;
    let mut selective = selective_options(&target);
    selective.delete_orphans = true;
    match updater::update_from_torrent_auto(
        spec,
        config,
        &target.target_dir,
        &selective,
        &reinstall_options(&target),
        force,
        &progress,
    )? {
        updater::UpdateOutcome::Selective(_) | updater::UpdateOutcome::Reinstall(_) => {}
    }
    work.finish()?;
    Ok(())
}

fn cmd_verify(args: VerifyArgs) -> Result<()> {
    let target = args.target;
    require_source(&target)?;
    log_phase("verify target against source");
    let report = verify_target(&target)?;
    print_verification(&report);
    log_line(
        "verify",
        &format!(
            "checked {} file(s), found {} problem(s)",
            report.checked_files,
            report.problem_count()
        ),
    );
    if args.repair && !report.is_clean() {
        println!(
            "Repairing {} file(s) through the update pipeline...",
            report.problem_count()
        );
        log_phase("repair affected files through update pipeline");
        repair_target(&target)?;
        let after = verify_target(&target)?;
        print_verification(&after);
        log_line(
            "verify",
            &format!(
                "after repair: checked {} file(s), found {} problem(s)",
                after.checked_files,
                after.problem_count()
            ),
        );
        if !after.is_clean() {
            bail!(
                "verification still reports {} problem(s) after repair",
                after.problem_count()
            );
        }
    }
    Ok(())
}

fn verify_target(target: &TargetArgs) -> Result<VerificationReport> {
    filter_options(target).validate()?;
    if let Some(code_text) = &target.share_code {
        reject_share_filters(target)?;
        let code = ShareCode::decode(code_text)?;
        let work = WorkDir::create(target)?;
        let config = torrent_config(target, &work, ResumeArgs::default())?;
        let report = verify::verify_share_code(
            &code,
            config,
            &target.target_dir,
            &share_options(target),
            &ShareProgress::silent(),
        )?;
        return Ok(report);
    }
    let progress = Progress::silent();
    if let Some(archive) = &target.archive {
        return Ok(verify::verify_local_archive(
            archive,
            &target.target_dir,
            &selective_options(target),
            &reinstall_options(target),
            &progress,
        )?);
    }
    let spec = resolve_torrent_spec(target)?;
    let work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    Ok(verify::verify_torrent(
        spec,
        config,
        &target.target_dir,
        &selective_options(target),
        &reinstall_options(target),
        &progress,
    )?)
}

fn repair_target(target: &TargetArgs) -> Result<()> {
    if let Some(code_text) = &target.share_code {
        let code = ShareCode::decode(code_text)?;
        let mut work = WorkDir::create(target)?;
        let config = torrent_config(target, &work, ResumeArgs::default())?;
        let progress = share_progress();
        verify::repair_share_code(
            &code,
            config,
            &target.target_dir,
            &share_options(target),
            &progress,
        )?;
        work.finish()?;
        return Ok(());
    }
    let progress = make_progress(false);
    if let Some(archive) = &target.archive {
        verify::repair_local_archive(
            archive,
            &target.target_dir,
            &selective_options(target),
            &reinstall_options(target),
            &progress,
        )?;
        return Ok(());
    }
    let spec = resolve_torrent_spec(target)?;
    let mut work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    verify::repair_torrent(
        spec,
        config,
        &target.target_dir,
        &selective_options(target),
        &reinstall_options(target),
        &progress,
    )?;
    work.finish()?;
    Ok(())
}

fn print_verification(report: &VerificationReport) {
    if report.is_clean() {
        println!(
            "OK: {} file(s) verified, target is clean.",
            report.checked_files
        );
        return;
    }
    println!(
        "Verification found {} problem(s) in {} checked file(s):",
        report.problem_count(),
        report.checked_files
    );
    for problem in &report.problems {
        println!(
            "  {:<7} {} ({})",
            problem.label(),
            problem.path().display(),
            problem.detail()
        );
    }
}

fn cmd_create_torrent(args: CreateTorrentArgs) -> Result<()> {
    let bytes =
        torrent::create_torrent_bytes(&args.archive, args.piece_size_kib.saturating_mul(1024))
            .with_context(|| format!("cannot create torrent for '{}'", args.archive.display()))?;
    let out = args.output.unwrap_or_else(|| {
        let mut p = args.archive.clone();
        let name = format!(
            "{}.torrent",
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".into())
        );
        p.set_file_name(name);
        p
    });
    std::fs::write(&out, &bytes).with_context(|| format!("cannot write '{}'", out.display()))?;
    println!(
        "Created {} ({} bytes) for {}",
        out.display(),
        bytes.len(),
        args.archive.display()
    );
    Ok(())
}

fn cmd_seed(args: SeedArgs) -> Result<()> {
    let (torrent_path, torrent_bytes) = match &args.torrent {
        Some(p) => {
            let bytes =
                std::fs::read(p).with_context(|| format!("cannot read '{}'", p.display()))?;
            (p.clone(), bytes)
        }
        None => {
            let mut p = args.archive.clone();
            let name = format!(
                "{}.torrent",
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "archive".into())
            );
            p.set_file_name(name);
            if p.is_file() {
                let bytes =
                    std::fs::read(&p).with_context(|| format!("cannot read '{}'", p.display()))?;
                (p, bytes)
            } else {
                let bytes = torrent::create_torrent_bytes(
                    &args.archive,
                    args.piece_size_kib.saturating_mul(1024),
                )
                .with_context(|| {
                    format!("cannot create torrent for '{}'", args.archive.display())
                })?;
                std::fs::write(&p, &bytes)
                    .with_context(|| format!("cannot write '{}'", p.display()))?;
                println!("Created {}", p.display());
                (p, bytes)
            }
        }
    };

    let settings = load_settings();
    let net = resolve_network(&args.network, &settings);
    let port = resolved_port(args.port, net.listen_port, 6881);
    let mut seeder = Seeder::start_with_limits(
        torrent_bytes,
        &args.archive,
        port,
        args.dht,
        network_limits(&net),
    )?;
    println!(
        "Seeding {} (torrent {}) on TCP port {}",
        args.archive.display(),
        torrent_path.display(),
        seeder.listen_port
    );
    println!(
        "Peers can connect with: gameup update --torrent {} --peer 127.0.0.1:{} --target-dir <DIR>",
        torrent_path.display(),
        seeder.listen_port
    );
    println!("Press Ctrl+C to stop.");
    let mut last_peers: Option<i32> = None;
    loop {
        seeder.tick();
        for _ in seeder.drain_events() {}
        let st = seeder.status();
        if last_peers != Some(st.num_peers) {
            println!(
                "Peers connected: {} | uploaded {} | state {}",
                st.num_peers,
                human(st.total_payload_upload.max(0) as u64),
                st.state
            );
            last_peers = Some(st.num_peers);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn cmd_share(args: ShareArgs) -> Result<()> {
    let settings = load_settings();
    let net = resolve_network(&args.network, &settings);
    let limits = network_limits(&net);
    let req = ShareRequest {
        folder: args.folder,
        excluded: args.exclude.into_iter().collect(),
        piece_size: args.piece_size_kib.saturating_mul(1024),
        port: resolved_port(args.port, net.listen_port, 6881),
        dht: args.dht,
        lsd: args.lsd,
        download_limit: limits.download_limit,
        upload_limit: limits.upload_limit,
        max_connections: limits.max_connections,
        peer_ip: args.peer_ip,
    };
    let prepared = flow::prepare_share(&req)?;
    if let Some(out) = &args.output {
        std::fs::write(out, &prepared.build.torrent)
            .with_context(|| format!("cannot write '{}'", out.display()))?;
        println!("Saved torrent: {}", out.display());
    }
    log_line(
        "share",
        &format!(
            "prepared '{}': {} file(s), {}, {} piece(s), SHA-256 fingerprint {}",
            prepared.info.name,
            prepared.info.files,
            human(prepared.info.total_size),
            prepared.info.num_pieces,
            prepared.info.sha256
        ),
    );
    print_share_info(&prepared.info);
    if args.no_seed {
        log_line("share", "not seeding (--no-seed)");
        println!("Not seeding (--no-seed).");
        return Ok(());
    }
    println!("Press Ctrl+C to stop.");
    let stopping = std::sync::atomic::AtomicBool::new(false);
    flow::run_share(&prepared, &req, &stopping, |event| match event {
        ShareSessionEvent::Ready(_) => {}
        ShareSessionEvent::Status(status) => {
            log_line(
                "seed",
                &format!(
                    "peers {}, uploaded {}",
                    status.peers,
                    human(status.uploaded)
                ),
            );
            println!(
                "Peers connected: {} | uploaded {} | state {}",
                status.peers,
                human(status.uploaded),
                status.state
            );
        }
    })?;
    Ok(())
}
fn print_share_info(info: &ShareInfo) {
    println!("Share name: {}", info.name);
    println!("Share code: {}", info.code);
    println!("Info-hash: {}", info.info_hash);
    println!("Peer address: {}", info.peer);
    println!("SHA-256 fingerprint: {}", info.sha256);
    println!(
        "Content: {} file(s), {} ({} pieces x {})",
        info.files,
        human(info.total_size),
        info.num_pieces,
        human(info.piece_length)
    );
}

fn print_share_event(event: &ShareEvent) {
    match event {
        ShareEvent::Metadata {
            name,
            info_hash,
            sha256,
            files,
            total_size,
            piece_length,
            num_pieces,
        } => {
            println!("Share: {name}");
            println!("Info-hash: {info_hash}");
            println!("SHA-256 fingerprint: {sha256}");
            println!(
                "Content: {files} file(s), {} ({} pieces x {})",
                human(*total_size),
                num_pieces,
                human(*piece_length)
            );
        }
        ShareEvent::Plan(plan) => print_share_plan(plan),
        ShareEvent::DeletionWarning { files } => {
            println!(
                "Warning: {} local file(s) absent from the share will be deleted unless kept:",
                files.len()
            );
            for path in files {
                println!("  ! {}", path.display());
            }
        }
        ShareEvent::FileStarted {
            index,
            total,
            path,
            size,
        } => println!(
            "  [{}/{}] writing {} ({})",
            index + 1,
            total,
            path.display(),
            human(*size)
        ),
        ShareEvent::FileFinished {
            index, total, path, ..
        } => {
            println!("  [{}/{}] ok {}", index + 1, total, path.display())
        }
        ShareEvent::FileDeleted { path } => println!("  deleted {}", path.display()),
        ShareEvent::FileKept { path } => println!("  kept {}", path.display()),
        ShareEvent::Complete(report) => print_share_report(report),
    }
}

fn print_share_plan(plan: &share::SharePlan) {
    let deleted = plan.delete_list.files.len();
    println!(
        "Plan: {} file(s) to write, {} deleted, {} unchanged (share: {} file(s), {})",
        plan.changed.len(),
        deleted,
        plan.unchanged_count,
        plan.meta.files.len(),
        human(plan.meta.total_size)
    );
    for change in &plan.changed {
        let tag = match change.reason {
            share::ShareChangeReason::Missing => "NEW",
            _ => "MODIFIED",
        };
        println!(
            "  {tag:<9} {} ({})",
            change.path.display(),
            human(change.size)
        );
    }
    for path in &plan.delete_list.files {
        println!("  {:<9} {}", "DELETED", path.display());
    }
    if !plan.pieces_needed.is_empty() || plan.pieces_reused > 0 {
        println!(
            "Selective transfer: {} piece(s) to download ({}), {} local piece(s) reused.",
            plan.pieces_needed.len(),
            human(plan.bytes_to_download),
            plan.pieces_reused
        );
    }
    let acct = plan.disk_accounting;
    println!(
        "Disk impact: net permanent change {}; temporary peak {} (low-space non-atomic peak {}).",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
        human(acct.low_space_peak_bytes),
    );
    if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
        let needed = plan.required_disk_bytes;
        let status = if free >= needed {
            format!("enough, {} would remain free", human(free - needed))
        } else {
            format!("NOT ENOUGH, short by {}", human(needed - free))
        };
        println!(
            "Disk space: {} free of {} on target filesystem; needs {} peak for this plan ({status}).",
            human(free),
            human(total),
            human(needed)
        );
    }
    if plan.history_enabled {
        println!(
            "Rollback history: {} would be stored before writing (on target filesystem where applicable).",
            human(plan.history_bytes)
        );
    }
}

fn print_share_report(report: &ShareUpdateReport) {
    println!(
        "Done: {} file(s) written ({}), {} deleted, {} skipped; {} piece(s) downloaded ({} on the wire), payload downloaded {}; {} local piece(s) reused.",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted,
        report.files_skipped,
        report.pieces_downloaded,
        human(report.piece_bytes_downloaded),
        human(report.payload_download.max(0) as u64),
        report.plan.pieces_reused
    );
    if !report.files_kept.is_empty() {
        println!("Kept {} file(s).", report.files_kept.len());
    }
}

fn make_progress(orphans_checked: bool) -> Progress {
    Progress::new(move |event| {
        log_update_event(event);
        print_event(event, orphans_checked);
    })
}

fn log_update_event(event: &UpdateEvent) {
    match event {
        UpdateEvent::ParsingArchive => log_phase("read ZIP tail / central directory"),
        UpdateEvent::TorrentMetadata {
            archive_size,
            pieces_total,
            ..
        } => log_line(
            "torrent",
            &format!("metadata ready: {pieces_total} pieces, {} archive", human(*archive_size)),
        ),
        UpdateEvent::Plan(plan) => log_line(
            "plan",
            &format!(
                "{} new, {} modified, {} deleted, {} unchanged",
                plan.new_files(),
                plan.modified_files(),
                plan.delete_files.len(),
                plan.unchanged_count
            ),
        ),
        UpdateEvent::DeletionWarning { files } => log_line(
            "warning",
            &format!("{} local file(s) absent from the archive", files.len()),
        ),
        UpdateEvent::FileStarted { path, .. } => {
            log_line("write", &path.display().to_string())
        }
        UpdateEvent::FileFinished { path, .. } => {
            log_line("written", &path.display().to_string())
        }
        UpdateEvent::FileDeleted { path } => log_line("delete", &path.display().to_string()),
        UpdateEvent::FileKept { path } => log_line("keep", &path.display().to_string()),
        UpdateEvent::ReinstallDownload {
            archive_size,
            format,
        } => log_phase(&format!(
            "download full {format} archive ({} bytes) for reinstall",
            archive_size
        )),
        UpdateEvent::ReinstallPlanned { plan, format, .. } => log_line(
            "plan",
            &format!(
                "reinstall ({format}): {} new, {} modified, {} deleted, {} unchanged",
                plan.new_files(),
                plan.modified_files(),
                plan.delete_files.len(),
                plan.unchanged_count
            ),
        ),
        UpdateEvent::ExtractStarted {
            total_entries,
            total_bytes,
        } => log_phase(&format!(
            "extract full archive into staging ({total_entries} entries, {total_bytes} bytes)"
        )),
        UpdateEvent::ReinstallComplete {
            extracted_entries,
            total_bytes,
        } => log_phase(&format!(
            "swap extracted tree into place ({extracted_entries} entries, {total_bytes} bytes)"
        )),
        UpdateEvent::Complete(report) => log_line(
            "complete",
            &format!(
                "{} file(s) written, {} bytes written, {} deleted, {} kept",
                report.files_written,
                report.bytes_written,
                report.files_deleted,
                report.files_kept.len()
            ),
        ),
    }
}

fn log_share_event(event: &ShareEvent) {
    match event {
        ShareEvent::Metadata {
            files, total_size, ..
        } => log_line(
            "metadata",
            &format!("{} file(s), {} total", files, human(*total_size)),
        ),
        ShareEvent::Plan(plan) => log_line(
            "plan",
            &format!(
                "{} file(s) to write, {} deleted, {} unchanged",
                plan.changed.len(),
                plan.delete_list.files.len(),
                plan.unchanged_count
            ),
        ),
        ShareEvent::DeletionWarning { files } => log_line(
            "warning",
            &format!("{} local file(s) absent from the share", files.len()),
        ),
        ShareEvent::FileStarted { path, .. } => log_line("write", &path.display().to_string()),
        ShareEvent::FileFinished { path, .. } => log_line("written", &path.display().to_string()),
        ShareEvent::FileDeleted { path } => log_line("delete", &path.display().to_string()),
        ShareEvent::FileKept { path } => log_line("keep", &path.display().to_string()),
        ShareEvent::Complete(report) => log_line(
            "complete",
            &format!(
                "{} file(s) written, {} bytes written, {} deleted, {} skipped, {} piece(s) downloaded",
                report.files_written,
                report.bytes_written,
                report.files_deleted,
                report.files_skipped,
                report.pieces_downloaded
            ),
        ),
    }
}

fn print_event(event: &UpdateEvent, orphans_checked: bool) {
    match event {
        UpdateEvent::ParsingArchive => {
            println!("Reading archive tail / central directory...");
        }
        UpdateEvent::TorrentMetadata {
            archive_size,
            piece_length,
            pieces_total,
        } => {
            println!(
                "Torrent: archive {}, {} pieces x {} ({} total)",
                human(*archive_size),
                pieces_total,
                human(*piece_length),
                human(piece_length * (*pieces_total as u64))
            );
        }
        UpdateEvent::Plan(plan) => {
            print_plan(plan, orphans_checked);
        }
        UpdateEvent::DeletionWarning { files } => {
            println!(
                "Warning: {} local file(s) absent from the archive will be deleted unless kept:",
                files.len()
            );
            for path in files {
                println!("  ! {}", path.display());
            }
        }
        UpdateEvent::FileStarted {
            index,
            total,
            path,
            compressed_size,
            uncompressed_size,
        } => {
            println!(
                "  [{}/{}] extracting {} ({} compressed -> {})",
                index + 1,
                total,
                path.display(),
                human(*compressed_size),
                human(*uncompressed_size)
            );
        }
        UpdateEvent::FileFinished {
            index,
            total,
            path,
            uncompressed_size,
        } => {
            println!(
                "  [{}/{}] ok {} ({})",
                index + 1,
                total,
                path.display(),
                human(*uncompressed_size)
            );
        }
        UpdateEvent::FileDeleted { path } => {
            println!("  deleted {}", path.display());
        }
        UpdateEvent::FileKept { path } => {
            println!("  kept {}", path.display());
        }
        UpdateEvent::ReinstallDownload {
            archive_size,
            format,
        } => {
            println!(
                "{format} archive in torrent: downloading the full archive ({}) for a clean \
                 reinstall (selective update skipped)...",
                human(*archive_size)
            );
        }
        UpdateEvent::ReinstallPlanned {
            plan,
            format,
            reason,
        } => {
            println!("Full reinstall ({format}): {reason}");
            print_plan(plan, true);
        }
        UpdateEvent::ExtractStarted {
            total_entries,
            total_bytes,
        } => {
            println!(
                "Extracting full archive into a staging folder ({total_entries} entries, {})...",
                human(*total_bytes)
            );
        }
        UpdateEvent::ReinstallComplete {
            extracted_entries,
            total_bytes,
        } => {
            println!(
                "Extracted {extracted_entries} entries ({}) and swapped them into place.",
                human(*total_bytes)
            );
        }
        UpdateEvent::Complete(report) => {
            print_report(report);
        }
    }
}

fn print_plan(plan: &PlanSummary, orphans_checked: bool) {
    if plan.filters.is_active() {
        println!("Filters: {}", plan.filters.describe());
        println!("Warning: {PARTIAL_WARNING}");
    }
    if let Some(prefix) = &plan.detected_prefix {
        println!("Detected archive prefix: {prefix}");
    }
    let new = plan.new_files();
    let modified = plan.modified_files();
    let deleted = plan.delete_files.len();
    println!(
        "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
        new,
        modified,
        deleted,
        plan.unchanged_count,
        plan.total_archive_entries,
        human(plan.archive_size)
    );
    for change in &plan.changed {
        match change.reason {
            ChangeReason::Missing => {
                println!(
                    "  {:<9} {} ({})",
                    "NEW",
                    change.path.display(),
                    human(change.uncompressed_size)
                );
            }
            ChangeReason::SizeMismatch { local_size } => {
                println!(
                    "  {:<9} {} (size {} -> {}, crc {:08x})",
                    "MODIFIED",
                    change.path.display(),
                    human(local_size),
                    human(change.uncompressed_size),
                    change.crc32
                );
            }
            ChangeReason::CrcMismatch { local_crc32 } => {
                println!(
                    "  {:<9} {} (crc {:08x} -> {:08x}, {})",
                    "MODIFIED",
                    change.path.display(),
                    local_crc32,
                    change.crc32,
                    human(change.uncompressed_size)
                );
            }
        }
    }
    for path in &plan.delete_files {
        println!("  {:<9} {}", "DELETED", path.display());
    }
    if plan.changed.is_empty() && deleted == 0 {
        println!("No changes: the installation already matches the archive.");
    } else if plan.changed.is_empty() {
        println!("No files to download; only orphaned files would be deleted.");
    } else {
        println!(
            "Files to write: {} ({} uncompressed, {} compressed in archive).",
            plan.changed.len(),
            human(plan.changed_uncompressed_bytes),
            human(plan.changed_compressed_bytes)
        );
    }
    let acct = plan.disk_accounting;
    println!(
        "Disk impact: net permanent change {}; temporary peak {} (low-space non-atomic peak {}).",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
        human(acct.low_space_peak_bytes),
    );
    if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
        let needed = plan.required_disk_bytes;
        let status = if free >= needed {
            format!("enough, {} would remain free", human(free - needed))
        } else {
            format!("NOT ENOUGH, short by {}", human(needed - free))
        };
        println!(
            "Disk space: {} free of {} on target filesystem; needs {} peak for this plan ({status}).",
            human(free),
            human(total),
            human(needed)
        );
    }
    if plan.history_enabled {
        println!(
            "Rollback history: {} would be stored before writing (on target filesystem where applicable).",
            human(plan.history_bytes)
        );
    }
    if !orphans_checked {
        println!("(Orphan detection is off.)");
    }
}

fn print_report(report: &UpdateReport) {
    if let Some(t) = &report.torrent {
        let payload = t.payload_downloaded.max(0) as u64;
        let saved_pct = if t.archive_size > 0 {
            (100.0 * (1.0 - payload as f64 / t.archive_size as f64)).max(0.0)
        } else {
            0.0
        };
        println!(
            "Torrent transfer: {}/{} pieces requested ({} on the wire), payload downloaded {}, \
             uploaded {}; archive {} -> saved {:.1}%",
            t.pieces_requested,
            t.pieces_total,
            human(t.requested_piece_bytes),
            human(payload),
            human(t.payload_uploaded.max(0) as u64),
            human(t.archive_size),
            saved_pct
        );
    }
    let acct = report.plan.disk_accounting;
    println!(
        "Done: {} file(s) written ({}), {} deleted; net disk change {} (temporary peak {}).",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted,
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_resolution_defaults_to_settings_and_cli_overrides() {
        let settings = AppSettings {
            completion_prompt: false,
            download_limit_kib: 64,
            upload_limit_kib: 32,
            max_connections: 40,
            listen_port: 6_889,
        };
        let resolved = resolve_network(&NetworkArgs::default(), &settings);
        assert_eq!(
            resolved,
            ResolvedNetwork {
                download_limit_kib: 64,
                upload_limit_kib: 32,
                max_connections: 40,
                listen_port: 6_889,
            }
        );
        let limits = network_limits(&resolved);
        assert_eq!(limits.download_limit, 64 * 1024);
        assert_eq!(limits.upload_limit, 32 * 1024);
        assert_eq!(limits.max_connections, 40);

        let args = NetworkArgs {
            download_limit: Some(0),
            upload_limit: Some(128),
            max_connections: Some(12),
            listen_port: Some(7_001),
        };
        let resolved = resolve_network(&args, &settings);
        assert_eq!(
            resolved,
            ResolvedNetwork {
                download_limit_kib: 0,
                upload_limit_kib: 128,
                max_connections: 12,
                listen_port: 7_001,
            }
        );
        let limits = network_limits(&resolved);
        assert_eq!(limits.download_limit, 0);
        assert_eq!(limits.upload_limit, 128 * 1024);
        assert_eq!(limits.max_connections, 12);
    }

    #[test]
    fn resolved_port_prefers_explicit_port_then_network_setting_then_fallback() {
        assert_eq!(resolved_port(Some(7_002), 6_889, 6_881), 7_002);
        assert_eq!(resolved_port(None, 6_889, 6_881), 6_889);
        assert_eq!(resolved_port(None, 0, 6_881), 6_881);
    }
}
