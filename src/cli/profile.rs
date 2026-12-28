use crate::cli::args::{
    NetworkArgs, ProfileArgs, ProfileCommand, ProfileSaveArgs, ResumeArgs, TargetArgs, UpdateArgs,
    VerifyArgs,
};
use crate::cli::common::{load_settings, resolve_network};
use crate::cli::plan::cmd_plan;
use crate::cli::update::cmd_update;
use crate::cli::verify::cmd_verify;
use anyhow::{Context, Result, bail};
use gameup::filter::FilterOptions;
use gameup::profile::{Profile, ProfileOptions, ProfileStore, SourceDescriptor};

pub(super) fn cmd_profile(args: ProfileArgs) -> Result<()> {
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
        bail!(
            "a source is required: --archive <PATH>, --torrent <FILE|MAGNET>, or --share-code <CODE>"
        );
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
        expected_sha256: None,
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
    let profile = store
        .get(name)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("profile '{name}' not found in '{}'", path.display()))?;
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
