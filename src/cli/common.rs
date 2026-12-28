use crate::cli::args::{NetworkArgs, ResumeArgs, TargetArgs};
use anyhow::{Context, Result};
use gameup::format::human;
use gameup::lifecycle::{DeferredCleanup, TemporaryGuard, deferred_cleanup_registry_path};
use gameup::lt::NetworkLimits;
use gameup::settings::AppSettings;
use gameup::torrent::{self, TorrentConfig, TorrentSourceSpec};
use std::path::PathBuf;
use std::time::Duration;

/// Temporary work directory guard: removed when dropped.
pub(super) struct WorkDir {
    guard: TemporaryGuard,
}

impl WorkDir {
    pub(super) fn create(target: &TargetArgs) -> Result<Self> {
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

    pub(super) fn path(&self) -> &std::path::Path {
        self.guard.path()
    }

    pub(super) fn finish(&mut self) -> Result<()> {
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

fn completion_prompt_enabled() -> bool {
    AppSettings::load_optional(&AppSettings::default_path())
        .map(|settings| settings.completion_prompt)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ResolvedNetwork {
    pub(super) download_limit_kib: u32,
    pub(super) upload_limit_kib: u32,
    pub(super) max_connections: u32,
    pub(super) listen_port: u16,
}

pub(super) fn load_settings() -> AppSettings {
    AppSettings::load_optional(&AppSettings::default_path()).unwrap_or_default()
}

pub(super) fn resolve_network(network: &NetworkArgs, settings: &AppSettings) -> ResolvedNetwork {
    ResolvedNetwork {
        download_limit_kib: network
            .download_limit
            .unwrap_or(settings.download_limit_kib),
        upload_limit_kib: network.upload_limit.unwrap_or(settings.upload_limit_kib),
        max_connections: network.max_connections.unwrap_or(settings.max_connections),
        listen_port: network.listen_port.unwrap_or(settings.listen_port),
    }
}

pub(super) fn network_limits(net: &ResolvedNetwork) -> NetworkLimits {
    NetworkLimits {
        download_limit: net.download_limit_kib.saturating_mul(1024),
        upload_limit: net.upload_limit_kib.saturating_mul(1024),
        max_connections: net.max_connections,
    }
}

pub(super) fn resolved_port(cli_port: Option<u16>, net_port: u16, fallback: u16) -> u16 {
    cli_port.unwrap_or(if net_port == 0 { fallback } else { net_port })
}

pub(super) fn torrent_config(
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
        resume_root: (resume.resume || resume.discard_resume).then(gameup::resume::default_root),
        discard_resume: resume.discard_resume,
        cancel: None,
    })
}

/// Report existing resume cache usage and how to continue or discard it.
pub(super) fn print_resume_notice(spec: &TorrentSourceSpec, resume: ResumeArgs) {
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
