//! Static contract tests for T23 / SPEC C25 packaging assets.
//!
//! These validate the desktop entry, icon files, Linux/RPM/Arch packaging
//! scripts and templates without invoking external packaging tools. Live
//! package builds are exercised separately by the release workflow (T24).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn exists_nonempty(rel: &str) -> Vec<u8> {
    let path = repo_root().join(rel);
    let bytes = fs::read(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    assert!(!bytes.is_empty(), "{} must not be empty", path.display());
    bytes
}

fn assert_contains(haystack: &str, needle: &str, context: &str) {
    assert!(
        haystack.contains(needle),
        "{context} must contain {needle:?}"
    );
}

fn parse_desktop_entry(text: &str) -> BTreeMap<String, String> {
    let mut in_entry = false;
    let mut fields = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("desktop entry line is not key=value: {line:?}"));
        fields.insert(key.trim().to_string(), value.trim().to_string());
    }
    fields
}

#[test]
fn desktop_entry_has_required_freedesktop_fields() {
    let text = read("packaging/linux/gameup.desktop");
    let fields = parse_desktop_entry(&text);
    assert!(
        text.lines().any(|line| line.trim() == "[Desktop Entry]"),
        "desktop entry must have a [Desktop Entry] group"
    );
    assert_eq!(fields.get("Type").map(String::as_str), Some("Application"));
    assert_eq!(fields.get("Exec").map(String::as_str), Some("gameup-gui"));
    assert_eq!(fields.get("Icon").map(String::as_str), Some("gameup"));
    assert_eq!(fields.get("Terminal").map(String::as_str), Some("false"));
    assert_eq!(fields.get("Name").map(String::as_str), Some("GameUP"));
    let comment = fields
        .get("Comment")
        .unwrap_or_else(|| panic!("desktop entry must set Comment"));
    assert!(!comment.trim().is_empty(), "Comment must not be empty");

    let categories = fields
        .get("Categories")
        .unwrap_or_else(|| panic!("desktop entry must set Categories"));
    assert!(
        categories.ends_with(';'),
        "Categories must end with a semicolon: {categories:?}"
    );
    let parts: Vec<&str> = categories.split(';').filter(|s| !s.is_empty()).collect();
    assert!(!parts.is_empty(), "Categories must list at least one category");
    assert!(
        parts.contains(&"Utility"),
        "Categories should include Utility, got {parts:?}"
    );
}

#[test]
fn icon_assets_are_valid_svg_and_256px_png() {
    let svg = read("packaging/linux/gameup.svg");
    assert_contains(&svg, "<svg", "gameup.svg");
    assert_contains(&svg, "viewBox=\"0 0 256 256\"", "gameup.svg");
    assert_contains(&svg, "</svg>", "gameup.svg");
    assert!(
        svg.to_ascii_lowercase().contains("#e0a458"),
        "gameup.svg must use the warm-amber accent #E0A458"
    );

    let png = exists_nonempty("packaging/linux/gameup.png");
    const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    assert!(
        png.len() >= 24,
        "PNG must be at least large enough for the IHDR header"
    );
    assert_eq!(&png[..8], &PNG_SIGNATURE, "invalid PNG signature");
    assert_eq!(&png[12..16], b"IHDR", "PNG must start with IHDR chunk");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!((width, height), (256, 256), "icon PNG must be 256x256");
}

#[test]
fn packaging_scripts_exist_and_are_executable() {
    for rel in [
        "packaging/linux/build-packages.sh",
        "packaging/arch/build-in-container.sh",
    ] {
        let path = repo_root().join(rel);
        let meta = fs::metadata(&path)
            .unwrap_or_else(|err| panic!("failed to stat {}: {err}", path.display()));
        assert!(meta.is_file(), "{rel} must be a regular file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode();
            assert!(
                mode & 0o111 != 0,
                "{rel} must be executable (mode {mode:o})"
            );
        }
    }
    for rel in ["packaging/rpm/gameup.spec.in", "packaging/arch/PKGBUILD.in"] {
        let bytes = exists_nonempty(rel);
        assert!(
            std::str::from_utf8(&bytes).is_ok(),
            "{rel} must be UTF-8 text"
        );
    }
}

#[test]
fn build_packages_script_exposes_cli_and_artifact_contract() {
    let script = read("packaging/linux/build-packages.sh");
    for needle in [
        "set -euo pipefail",
        "--version",
        "--bin-dir",
        "--out-dir",
        "--format",
        "ALL|tar|deb|rpm|appimage",
        "gameup-${VERSION}-linux-x86_64.tar.gz",
        "gameup-${VERSION}-linux-x86_64.tar.xz",
        "install_tar_binaries",
        "\"${dest}/gameup\"",
        "\"${dest}/gameup-gui\"",
        "gameup_${VERSION}_amd64.deb",
        "gameup-${VERSION}-1.x86_64.rpm",
        "gameup-${VERSION}-x86_64.AppImage",
        "gameup-gui-${VERSION}-x86_64.AppImage",
        "dpkg-deb --build --root-owner-group",
        "rpmbuild",
        "packaging/rpm/gameup.spec.in",
        "LINUXDEPLOY",
        "APPIMAGETOOL",
        "APPIMAGE_EXTRACT_AND_RUN=1",
        "--appimage-extract-and-run",
        "ARCH=x86_64",
        "mktemp -d",
        "trap ",
        "@VERSION@",
        "/usr/share/applications/gameup.desktop",
        "/usr/share/icons/hicolor",
        "/usr/share/doc/gameup",
    ] {
        assert_contains(&script, needle, "packaging/linux/build-packages.sh");
    }
    assert_contains(
        &script,
        "Name=GameUP Terminal",
        "CLI AppImage desktop entry",
    );
    assert_contains(&script, "Terminal=true", "CLI AppImage desktop entry");
}

#[test]
fn rpm_spec_template_has_metadata_and_install_paths() {
    let spec = read("packaging/rpm/gameup.spec.in");
    for needle in [
        "Name:",
        "gameup",
        "Version:",
        "@VERSION@",
        "Release:",
        "Summary:",
        "License:",
        "Requires: libtorrent-rasterbar",
        "BuildArch: x86_64",
        "%description",
        "%install",
        "%files",
        "/usr/bin/gameup",
        "/usr/bin/gameup-gui",
        "/usr/share/applications/gameup.desktop",
        "/usr/share/icons/hicolor/scalable/apps/gameup.svg",
        "/usr/share/icons/hicolor/256x256/apps/gameup.png",
        "/usr/share/doc/gameup/README.md",
        "/usr/share/doc/gameup/README.uk.md",
    ] {
        assert_contains(&spec, needle, "packaging/rpm/gameup.spec.in");
    }
}

#[test]
fn arch_packaging_template_and_container_script_contract() {
    let pkgbuild = read("packaging/arch/PKGBUILD.in");
    for needle in [
        "pkgname=gameup",
        "pkgver=@VERSION@",
        "pkgrel=1",
        "arch=('x86_64')",
        "depends=('libtorrent-rasterbar'",
        "package()",
        "/usr/bin/gameup",
        "/usr/bin/gameup-gui",
        "/usr/share/applications/gameup.desktop",
        "/usr/share/icons/hicolor/scalable/apps/gameup.svg",
        "/usr/share/icons/hicolor/256x256/apps/gameup.png",
        "/usr/share/doc/gameup/README.md",
        "/usr/share/doc/gameup/README.uk.md",
    ] {
        assert_contains(&pkgbuild, needle, "packaging/arch/PKGBUILD.in");
    }

    let script = read("packaging/arch/build-in-container.sh");
    for needle in [
        "set -euo pipefail",
        "--repo",
        "--out",
        "--version",
        "pacman",
        "base-devel",
        "rust",
        "pkgconf",
        "libtorrent-rasterbar",
        "boost",
        "gcc-libs",
        "makepkg",
        "PKGBUILD.in",
        "pkg.tar.zst",
        "pacman -U --noconfirm",
        "gameup --version",
        "gameup-gui",
        "CARGO_TARGET_DIR",
        "mktemp -d",
        "trap ",
        "@VERSION@",
        "/src",
        "/out",
    ] {
        assert_contains(&script, needle, "packaging/arch/build-in-container.sh");
    }
}

#[test]
fn packaging_templates_use_version_placeholder_not_hardcoded_version() {
    for rel in [
        "packaging/rpm/gameup.spec.in",
        "packaging/arch/PKGBUILD.in",
        "packaging/linux/build-packages.sh",
        "packaging/arch/build-in-container.sh",
    ] {
        let text = read(rel);
        assert_contains(&text, "@VERSION@", rel);
    }
    let version = env!("CARGO_PKG_VERSION");
    for rel in [
        "packaging/linux/build-packages.sh",
        "packaging/rpm/gameup.spec.in",
        "packaging/arch/PKGBUILD.in",
        "packaging/arch/build-in-container.sh",
        "packaging/linux/gameup.desktop",
    ] {
        let text = read(rel);
        assert!(
            !text.contains(version),
            "{rel} must not hardcode the crate version {version}"
        );
    }
}

#[test]
fn packaging_docs_and_asset_paths_exist_where_templates_expect_them() {
    for rel in ["README.md", "README.uk.md"] {
        exists_nonempty(rel);
    }
    // The packaging scripts resolve assets relative to the repository root.
    for rel in [
        "packaging/linux/gameup.desktop",
        "packaging/linux/gameup.svg",
        "packaging/linux/gameup.png",
        "packaging/rpm/gameup.spec.in",
        "packaging/arch/PKGBUILD.in",
    ] {
        let path = Path::new(&repo_root()).join(rel);
        assert!(
            path.is_file(),
            "expected packaging asset at {}",
            path.display()
        );
    }
}
