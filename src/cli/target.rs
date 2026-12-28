use crate::cli::args::TargetArgs;
use anyhow::{Context, Result, bail};
use gameup::disk;
use gameup::filter::FilterOptions;
use gameup::fingerprint;
use gameup::history;
use gameup::reinstall::ReinstallOptions;
use gameup::share::{ShareCode, ShareOptions};
use gameup::torrent::TorrentSourceSpec;
use gameup::updater::SelectiveOptions;
use std::collections::BTreeSet;

pub(super) fn disk_budget_options(target: &TargetArgs) -> disk::DiskBudgetOptions {
    disk::DiskBudgetOptions {
        low_space_mode: target.low_space,
        confirm_low_space_risk: target.confirm_low_space_risk,
        available_space_override: None,
    }
}

pub(super) fn filter_options(target: &TargetArgs) -> FilterOptions {
    FilterOptions {
        include: target.include_filters.clone(),
        exclude: target.exclude_filters.clone(),
    }
}

pub(super) fn selective_options(target: &TargetArgs) -> SelectiveOptions {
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

pub(super) fn reinstall_options(target: &TargetArgs) -> ReinstallOptions {
    let mut tools = gameup::reinstall::ToolConfig::default();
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

pub(super) fn require_source(target: &TargetArgs) -> Result<()> {
    if target.archive.is_none() && target.torrent.is_none() && target.share_code.is_none() {
        bail!(
            "a source is required: --archive <PATH>, --torrent <FILE|MAGNET>, or --share-code <CODE>"
        );
    }
    Ok(())
}

pub(super) fn share_options(target: &TargetArgs) -> ShareOptions {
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

pub(super) fn resolve_torrent_spec(target: &TargetArgs) -> Result<TorrentSourceSpec> {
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

pub(super) fn reject_share_filters(target: &TargetArgs) -> Result<()> {
    if filter_options(target).is_active() {
        bail!("--include/--exclude filters apply to archive/torrent sources, not share codes");
    }
    Ok(())
}

pub(super) fn verify_expected_sha256(target: &TargetArgs, print_digest: bool) -> Result<()> {
    let expected = target
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(archive) = &target.archive {
        let digest = if let Some(expected) = expected {
            fingerprint::verify_file_sha256(archive, expected)?
        } else if print_digest {
            fingerprint::compute_file_sha256(archive)?
        } else {
            return Ok(());
        };
        if print_digest {
            println!("SHA-256 fingerprint: {digest}");
        }
        return Ok(());
    }
    if let Some(code_text) = &target.share_code {
        if let Some(expected) = expected {
            let code = ShareCode::decode(code_text)?;
            fingerprint::verify_sha256_match(expected, code.sha256())?;
        }
        return Ok(());
    }
    if expected.is_some() {
        bail!(
            "--sha256 verification applies to local archive files and share codes, not torrent sources"
        );
    }
    Ok(())
}
