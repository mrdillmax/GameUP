//! Folder share sender: torrent building, folder walk, listing, and peer resolution.

use super::*;


pub fn build_folder_torrent(
    folder: &Path,
    excluded: &BTreeSet<PathBuf>,
    piece_size: u32,
) -> Result<TorrentBuild, ShareError> {
    let meta = std::fs::metadata(folder)?;
    if !meta.is_dir() {
        return Err(ShareError::InvalidFolder(format!(
            "{} is not a directory",
            folder.display()
        )));
    }
    let name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| ShareError::InvalidFolder(format!("{}", folder.display())))?
        .to_string();

    let excluded_norm: BTreeSet<PathBuf> = excluded
        .iter()
        .filter_map(|p| normalize_relative(p))
        .collect();
    let mut walked = Vec::new();
    walk_folder_entries(folder, Path::new(""), &excluded_norm, false, &mut walked)?;
    let mut collected: Vec<(String, u64)> = walked
        .into_iter()
        .filter(|entry| !entry.is_dir)
        .map(|entry| (entry.path, entry.size))
        .collect();
    if collected.is_empty() {
        return Err(ShareError::NoFiles);
    }
    if collected.iter().map(|(_, size)| *size).sum::<u64>() == 0 {
        return Err(ShareError::EmptyContent(folder.display().to_string()));
    }
    collected.sort_by(|a, b| a.0.cmp(&b.0));

    let rel_paths: Vec<String> = collected
        .iter()
        .map(|(rel, _)| format!("{name}/{rel}"))
        .collect();
    let base_dir = folder
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let torrent = lt::create_torrent_from_files(base_dir, &rel_paths, piece_size)?;

    let info_hash = lt::torrent_info_hash_hex(&torrent)?;
    let sha256 = lt::torrent_fingerprint_hex(&torrent)?;
    let (num_pieces, piece_length, total_size) = lt::torrent_shape(&torrent)?;
    let piece_hashes = lt::torrent_piece_hashes_hex(&torrent)?;
    let (files, files_total) = files_with_offsets(collected);
    if files_total != total_size {
        return Err(ShareError::Backend(LtError::Message(format!(
            "torrent size mismatch: files sum to {files_total}, torrent reports {total_size}"
        ))));
    }

    Ok(TorrentBuild {
        torrent,
        meta: TorrentMeta {
            name,
            info_hash,
            sha256,
            piece_length,
            num_pieces,
            total_size,
            files,
            piece_hashes,
        },
    })
}

/// List the selectable file/folder tree of `folder` in walk order, with all
/// entries selected by default. Symlinks and special files are skipped.
pub fn list_folder_entries(folder: &Path) -> Result<Vec<ShareEntry>, ShareError> {
    let meta = std::fs::metadata(folder)?;
    if !meta.is_dir() {
        return Err(ShareError::InvalidFolder(format!(
            "{} is not a directory",
            folder.display()
        )));
    }
    let mut out = Vec::new();
    walk_folder_entries(folder, Path::new(""), &BTreeSet::new(), true, &mut out)?;
    Ok(out)
}

/// Shared deterministic folder walker in name order. Skips excluded paths
/// (and their subtrees), symlinks, and special files.
pub(super) fn walk_folder_entries(
    dir: &Path,
    rel_dir: &Path,
    excluded: &BTreeSet<PathBuf>,
    include_dirs: bool,
    out: &mut Vec<ShareEntry>,
) -> Result<(), ShareError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_name = entry.file_name();
        let rel_path = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&file_name)
        } else {
            rel_dir.join(&file_name)
        };
        if excluded.contains(&rel_path) {
            continue;
        }
        let file_type = std::fs::symlink_metadata(entry.path())?.file_type();
        let rel = rel_path
            .to_str()
            .ok_or_else(|| ShareError::UnsupportedEntry(entry.path().display().to_string()))?
            .to_string();
        if file_type.is_dir() {
            if include_dirs {
                out.push(ShareEntry {
                    path: rel,
                    is_dir: true,
                    size: 0,
                });
            }
            walk_folder_entries(&entry.path(), &rel_path, excluded, include_dirs, out)?;
        } else if file_type.is_file() {
            let size = entry.metadata()?.len();
            out.push(ShareEntry {
                path: rel,
                is_dir: false,
                size,
            });
        }
    }
    Ok(())
}

/// Pick a local IPv4 address for the share code: an explicit `peer_ip` wins,
/// otherwise the route-selected local address, falling back to loopback.
pub fn resolve_peer_ip(peer_ip: Option<&str>) -> Result<IpAddr, ShareError> {
    if let Some(raw) = peer_ip {
        return raw.parse::<IpAddr>().map_err(|e| ShareError::InvalidField {
            field: "peer_ip",
            reason: format!("expected an IP address ({e})"),
        });
    }
    let socket = UdpSocket::bind("0.0.0.0:0").ok();
    let detected = socket.and_then(|socket| {
        socket.connect("8.8.8.8:80").ok()?;
        socket.local_addr().ok().map(|addr| addr.ip())
    });
    Ok(detected.unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)))
}

/// Build the folder torrent and one-line share code for the selected files.
/// `excluded` entries (relative paths) are omitted from the torrent entirely.
/// `port` is the TCP port the sender will listen on; `peer_ip` overrides the
/// address written into the share code (e.g. a ZeroTier/LAN IP).
pub fn build_share(
    folder: &Path,
    excluded: &BTreeSet<PathBuf>,
    piece_size: u32,
    port: u16,
    peer_ip: Option<&str>,
) -> Result<PreparedShare, ShareError> {
    let build = build_folder_torrent(folder, excluded, piece_size)?;
    let ip = resolve_peer_ip(peer_ip)?;
    let peer = SocketAddr::new(ip, port).to_string();
    let code = ShareCode::new(
        &build.meta.name,
        &build.meta.info_hash,
        &peer,
        &build.meta.sha256,
    )?;
    let info = ShareInfo {
        name: build.meta.name.clone(),
        code: code.encode(),
        info_hash: code.info_hash().to_string(),
        sha256: code.sha256().to_string(),
        peer: code.peer().to_string(),
        files: build.meta.files.len(),
        total_size: build.meta.total_size,
        piece_length: build.meta.piece_length,
        num_pieces: build.meta.num_pieces,
    };
    Ok(PreparedShare {
        folder: folder.to_path_buf(),
        build,
        info,
    })
}

/// Normalize an exclusion path so `./x`, `x/`, `a\\b` and `a/b` all match.
/// Traversal components cannot name anything inside the folder and are ignored.
pub(super) fn normalize_relative(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = PathBuf::new();
    for part in text.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Assign cumulative offsets to `(path, size)` entries, returning the files and
/// their summed size.
pub(super) fn files_with_offsets(entries: impl IntoIterator<Item = (String, u64)>) -> (Vec<FileMeta>, u64) {
    let mut offset = 0u64;
    let files = entries
        .into_iter()
        .map(|(path, size)| {
            let file = FileMeta { path, offset, size };
            offset += size;
            file
        })
        .collect();
    (files, offset)
}

/// Safe relative path check for torrent-supplied metadata: no absolute or
/// drive paths, no backslashes, no `.`/`..`/empty components.
pub(super) fn is_safe_share_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.contains(':') {
        return false;
    }
    if path
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return false;
    }
    diff::is_safe_relative_path(Path::new(path))
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

