use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use gameup::diff::ChangeReason;
use gameup::disk;
use gameup::lifecycle::{DeferredCleanup, TemporaryGuard};
use gameup::reinstall::{self, ArchiveFormat, ReinstallOptions};
use gameup::settings::AppSettings;
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentReader, TorrentSourceSpec};
use gameup::updater::{self, PlanSummary, Progress, SelectiveOptions, UpdateEvent, UpdateReport};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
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
    #[command(subcommand)]
    command: Command,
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
    /// Clean temporary work data deferred by a previous operation
    Cleanup,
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

    /// Simulate: show planned changes but do not touch the target directory
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
struct InstallArgs {
    #[command(flatten)]
    target: TargetArgs,

    /// Replace an existing non-empty target directory
    #[arg(long)]
    force: bool,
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

    /// TCP port to listen on
    #[arg(short, long, default_value_t = 6881)]
    port: u16,

    /// Enable DHT while seeding
    #[arg(long)]
    dht: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Plan(args) => cmd_plan(args.target),
        Command::Update(args) => cmd_update(args),
        Command::Install(args) => cmd_install(args),
        Command::CreateTorrent(args) => cmd_create_torrent(args),
        Command::Seed(args) => cmd_seed(args),
        Command::Cleanup => cmd_cleanup(),
    }
}

fn disk_budget_options(target: &TargetArgs) -> disk::DiskBudgetOptions {
    disk::DiskBudgetOptions {
        low_space_mode: target.low_space,
        confirm_low_space_risk: target.confirm_low_space_risk,
        available_space_override: None,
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
        disk: disk_budget_options(target),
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
        disk: disk_budget_options(target),
    }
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

fn settings_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("gameup").join("settings.json")
}

fn deferred_cleanup_registry_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("gameup").join("deferred-cleanup.json")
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
    println!(
        "Cleaned {} bytes from {} deferred items.",
        report.bytes_freed,
        report.removed_items.len()
    );
    Ok(())
}

fn completion_prompt_enabled() -> bool {
    AppSettings::load_optional(&settings_path())
        .map(|settings| settings.completion_prompt)
        .unwrap_or(false)
}

fn torrent_config(target: &TargetArgs, work: &WorkDir) -> Result<TorrentConfig> {
    Ok(TorrentConfig {
        save_dir: work.path().to_path_buf(),
        listen_port: torrent::pick_free_port().context("cannot pick a free local port")?,
        initial_peers: target.peers.clone(),
        enable_dht: target.dht,
        enable_lsd: target.lsd,
        enable_upnp: false,
        timeout: Duration::from_secs(target.timeout.max(1)),
    })
}

fn cmd_plan(target: TargetArgs) -> Result<()> {
    if target.archive.is_none() && target.torrent.is_none() {
        bail!("either --archive <PATH> or --torrent <FILE|MAGNET> is required");
    }
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !target.force_reinstall => {
                updater::plan_from_local_archive(
                    archive,
                    &target.target_dir,
                    &selective_options(&target),
                    &progress,
                )?;
            }
            _ => {
                let plan = reinstall::plan_reinstall(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                )?;
                println!("Full reinstall ({}) planned:", plan.format.label());
                println!("  Reason: {}", plan.reason);
                print_plan(&plan.plan, true);
            }
        }
        return Ok(());
    }

    // Torrent target: open session, probe format, plan according to format.
    let spec = resolve_torrent_spec(&target)?;
    let work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work)?;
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

fn cmd_update(args: UpdateArgs) -> Result<()> {
    let target = args.target;
    if target.archive.is_none() && target.torrent.is_none() {
        bail!("either --archive <PATH> or --torrent <FILE|MAGNET> is required");
    }
    if args.dry_run {
        return cmd_plan(target);
    }
    let progress = make_progress(true);

    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !target.force_reinstall => {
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
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work)?;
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
    let target = args.target;
    if target.archive.is_none() && target.torrent.is_none() {
        bail!("either --archive <PATH> or --torrent <FILE|MAGNET> is required");
    }
    match std::fs::metadata(&target.target_dir) {
        Ok(meta) if meta.is_dir() => {
            let non_empty = std::fs::read_dir(&target.target_dir)
                .with_context(|| format!("cannot read '{}'", target.target_dir.display()))?
                .next()
                .is_some();
            if non_empty && !args.force {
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
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !args.force => {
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
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work)?;
    let mut selective = selective_options(&target);
    selective.delete_orphans = true;
    match updater::update_from_torrent_auto(
        spec,
        config,
        &target.target_dir,
        &selective,
        &reinstall_options(&target),
        args.force,
        &progress,
    )? {
        updater::UpdateOutcome::Selective(_) | updater::UpdateOutcome::Reinstall(_) => {}
    }
    work.finish()?;
    Ok(())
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

    let mut seeder = Seeder::start(torrent_bytes, &args.archive, args.port, args.dht)?;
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

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

fn human_signed(bytes: i64) -> String {
    if bytes > 0 {
        format!("+{}", human(bytes as u64))
    } else if bytes < 0 {
        format!("-{}", human(bytes.unsigned_abs()))
    } else {
        "0 B".to_string()
    }
}

fn make_progress(orphans_checked: bool) -> Progress {
    Progress::new(move |event| print_event(event, orphans_checked))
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
