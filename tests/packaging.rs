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
        "packaging/windows/build-installer.sh",
        "packaging/aur/prepare.sh",
        "packaging/aur/prepare-in-container.sh",
        "packaging/aur/push.sh",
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
    for rel in [
        "packaging/rpm/gameup.spec.in",
        "packaging/arch/PKGBUILD.in",
        "packaging/windows/gameup.iss.in",
        "packaging/aur/gameup/PKGBUILD.in",
        "packaging/aur/gameup-bin/PKGBUILD.in",
    ] {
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
        "@LICENSE_INSTALL@",
        "@LICENSE_FILE@",
    ] {
        assert_contains(&spec, needle, "packaging/rpm/gameup.spec.in");
    }
    let script = read("packaging/linux/build-packages.sh");
    assert_contains(
        &script,
        "s|@LICENSE_INSTALL@|${license_install}|",
        "RPM LICENSE placeholder substitution",
    );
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
fn windows_installer_template_and_build_script_contract() {
    let template = read("packaging/windows/gameup.iss.in");
    for needle in [
        "#define MyAppName \"GameUP\"",
        "#define MyAppVersion \"@VERSION@\"",
        "#define SourceDir \"@SOURCE_DIR@\"",
        "#define OutputDir \"@OUTPUT_DIR@\"",
        "AppId={{",
        "PrivilegesRequired=lowest",
        "DefaultDirName={autopf}\\GameUP",
        "ArchitecturesAllowed=x64compatible",
        "ArchitecturesInstallIn64BitMode=x64compatible",
        "OutputBaseFilename=gameup-{#MyAppVersion}-windows-x86_64-setup",
        "Compression=lzma2",
        "Source: \"{#SourceDir}\\gameup.exe\"",
        "Source: \"{#SourceDir}\\gameup-gui.exe\"",
        "Source: \"{#SourceDir}\\README.md\"",
        "Source: \"{#SourceDir}\\LICENSE\"",
        "skipifsourcedoesntexist",
        "Source: \"{#SourceDir}\\*.dll\"",
        "Name: \"desktopicon\"",
        "Name: \"addtopath\"",
        "Filename: \"{app}\\gameup-gui.exe\"",
        "Filename: \"{app}\\gameup.exe\"",
        "ChangesEnvironment=yes",
        "NeedsAddPath",
        "CurUninstallStepChanged",
        "RemovePath",
        "UninstallDisplayIcon={app}\\gameup-gui.exe",
    ] {
        assert_contains(&template, needle, "packaging/windows/gameup.iss.in");
    }

    let script = read("packaging/windows/build-installer.sh");
    for needle in [
        "set -euo pipefail",
        "--version",
        "--source-dir",
        "--out-dir",
        "gameup.iss.in",
        "@VERSION@",
        "@SOURCE_DIR@",
        "@OUTPUT_DIR@",
        "ISCC",
        "Inno Setup 6",
        "MSYS_NO_PATHCONV=1",
        "cd \"$source_dir\" && pwd",
        "cd \"$out_dir\" && pwd",
        "gameup.exe",
        "gameup-gui.exe",
        "gameup-${version}-windows-x86_64-setup.exe",
        "mkdir -p",
        "mktemp -d",
        "trap ",
    ] {
        assert_contains(&script, needle, "packaging/windows/build-installer.sh");
    }
}

#[test]
fn aur_package_templates_and_scripts_contract() {
    let source = read("packaging/aur/gameup/PKGBUILD.in");
    for needle in [
        "pkgname=gameup",
        "pkgver=@VERSION@",
        "pkgrel=1",
        "arch=('x86_64')",
        "depends=('libtorrent-rasterbar' 'boost-libs' 'gcc-libs' 'glibc')",
        "makedepends=('rust'",
        "https://github.com/mrdillmax/GameUP/archive/refs/tags/v${pkgver}.tar.gz",
        "sha256sums=('@SOURCE_SHA256@')",
        "cargo build --release --locked --bins",
        "/usr/bin/gameup",
        "/usr/bin/gameup-gui",
        "packaging/linux/gameup.desktop",
        "packaging/linux/gameup.svg",
        "packaging/linux/gameup.png",
        "/usr/share/doc/gameup/README.md",
        "/usr/share/doc/gameup/README.uk.md",
    ] {
        assert_contains(&source, needle, "packaging/aur/gameup/PKGBUILD.in");
    }

    let binary = read("packaging/aur/gameup-bin/PKGBUILD.in");
    for needle in [
        "pkgname=gameup-bin",
        "pkgver=@VERSION@",
        "pkgrel=1",
        "provides=('gameup')",
        "conflicts=('gameup')",
        "https://github.com/mrdillmax/GameUP/releases/download/v${pkgver}/gameup-${pkgver}-linux-x86_64.tar.gz",
        "\"gameup.desktop\"",
        "\"gameup.svg\"",
        "\"gameup.png\"",
        "@BIN_SHA256@",
        "@DESKTOP_SHA256@",
        "@SVG_SHA256@",
        "@PNG_SHA256@",
        "/usr/bin/gameup",
        "/usr/bin/gameup-gui",
        "/usr/share/applications/gameup.desktop",
        "/usr/share/icons/hicolor/scalable/apps/gameup.svg",
        "/usr/share/icons/hicolor/256x256/apps/gameup.png",
        "/usr/share/doc/gameup/README.md",
        "/usr/share/doc/gameup/README.uk.md",
    ] {
        assert_contains(&binary, needle, "packaging/aur/gameup-bin/PKGBUILD.in");
    }

    let prepare = read("packaging/aur/prepare.sh");
    for needle in [
        "set -euo pipefail",
        "--version",
        "--source-tarball",
        "--bin-tarball",
        "--out-dir",
        "gameup/PKGBUILD.in",
        "gameup-bin/PKGBUILD.in",
        "@VERSION@",
        "@SOURCE_SHA256@",
        "@BIN_SHA256@",
        "@DESKTOP_SHA256@",
        "@SVG_SHA256@",
        "@PNG_SHA256@",
        "sha256sum",
        "makepkg --printsrcinfo",
        "gameup.desktop",
        "gameup.svg",
        "gameup.png",
        "makepkg refuses root",
    ] {
        assert_contains(&prepare, needle, "packaging/aur/prepare.sh");
    }

    let container = read("packaging/aur/prepare-in-container.sh");
    for needle in [
        "set -euo pipefail",
        "--repo",
        "--version",
        "--source-tarball",
        "--bin-tarball",
        "--out-dir",
        "EUID",
        "packaging/aur/prepare.sh",
        "runuser",
        "mktemp -d",
        "trap ",
    ] {
        assert_contains(&container, needle, "packaging/aur/prepare-in-container.sh");
    }

    let push = read("packaging/aur/push.sh");
    for needle in [
        "set -euo pipefail",
        "--out-dir",
        "--version",
        "for pkg in gameup gameup-bin",
        "ssh://aur@aur.archlinux.org/",
        "git clone",
        "init --quiet",
        "remote add origin",
        "add -A",
        "commit --quiet",
        "push --quiet",
        "HEAD:master",
        "PKGBUILD",
        ".SRCINFO",
        "mktemp -d",
        "trap ",
    ] {
        assert_contains(&push, needle, "packaging/aur/push.sh");
    }
}

#[test]
fn packaging_templates_use_version_placeholder_not_hardcoded_version() {
    for rel in [
        "packaging/rpm/gameup.spec.in",
        "packaging/arch/PKGBUILD.in",
        "packaging/windows/gameup.iss.in",
        "packaging/aur/gameup/PKGBUILD.in",
        "packaging/aur/gameup-bin/PKGBUILD.in",
        "packaging/linux/build-packages.sh",
        "packaging/arch/build-in-container.sh",
        "packaging/windows/build-installer.sh",
        "packaging/aur/prepare.sh",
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
        "packaging/windows/gameup.iss.in",
        "packaging/windows/build-installer.sh",
        "packaging/aur/gameup/PKGBUILD.in",
        "packaging/aur/gameup-bin/PKGBUILD.in",
        "packaging/linux/gameup.desktop",
    ] {
        let text = read(rel);
        assert!(
            !text.contains(version),
            "{rel} must not hardcode the crate version {version}"
        );
    }
}

fn assert_actions_pinned(workflow: &str, label: &str) {
    for line in workflow.lines() {
        let Some(reference) = line.trim().strip_prefix("uses: ") else {
            continue;
        };
        let reference = reference.split('#').next().unwrap_or("").trim();
        if reference.starts_with("./") {
            continue;
        }
        let (_, rev) = reference
            .split_once('@')
            .unwrap_or_else(|| panic!("{label}: action reference without revision: {reference}"));
        assert!(
            rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit()),
            "{label}: GitHub Action must be pinned to a full commit SHA: {reference}"
        );
    }
}

fn workflow_job(workflow: &str, job: &str) -> String {
    let header = format!("  {job}:");
    let mut lines = workflow.lines();
    let found = lines.by_ref().any(|line| line == header);
    assert!(found, "release workflow must define a top-level `{job}` job");
    let mut block = vec![header];
    for line in lines {
        if line.starts_with("  ") && !line.starts_with("   ") && line.trim_end().ends_with(':') {
            break;
        }
        block.push(line.to_string());
    }
    block.join("\n")
}

#[test]
fn release_workflow_declares_linux_arch_and_release_jobs() {
    let workflow = read(".github/workflows/release.yml");
    for needle in [
        "name: Release",
        "tags:",
        "- 'v*'",
        "workflow_dispatch:",
        "  prepare:",
        "  linux:",
        "  windows:",
        "  arch:",
        "  aur:",
        "  release:",
    ] {
        assert_contains(&workflow, needle, ".github/workflows/release.yml");
    }

    let linux = workflow_job(&workflow, "linux");
    assert_contains(&linux, "needs: prepare", "linux job");
    assert_contains(&linux, "runs-on: ubuntu-22.04", "linux job");
    assert_contains(&linux, "cargo build --release --locked --bins", "linux job");
    for tool in ["dpkg-dev", "rpm", "xz-utils", "cpio", "file"] {
        assert_contains(&linux, tool, "linux system dependencies");
    }

    let linux_invocation = [
        "packaging/linux/build-packages.sh",
        "--version \"$VERSION\"",
        "--bin-dir target/release",
        "--out-dir dist",
        "--format ALL",
    ];
    for needle in linux_invocation {
        assert_contains(&linux, needle, "linux package build invocation");
    }
}

#[test]
fn release_workflow_pins_appimage_tooling_with_checksums() {
    let workflow = read(".github/workflows/release.yml");
    let linux = workflow_job(&workflow, "linux");
    for needle in [
        "https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage",
        "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
        "c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d",
        "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
        "sha256sum -c",
        "chmod +x",
        "LINUXDEPLOY=",
        "APPIMAGETOOL=",
        "APPIMAGE_EXTRACT_AND_RUN=1",
        "NO_STRIP=1",
    ] {
        assert_contains(&linux, needle, "linux AppImage tooling step");
    }
}

#[test]
fn release_workflow_smoke_checks_every_linux_package_format() {
    let workflow = read(".github/workflows/release.yml");
    let linux = workflow_job(&workflow, "linux");
    for needle in [
        // Portable tarballs.
        "tar -xf",
        // Debian package.
        "dpkg-deb --info",
        "dpkg-deb -x",
        "usr/share/applications/gameup.desktop",
        "usr/share/icons/hicolor",
        "usr/share/doc/gameup/README.md",
        "usr/bin/gameup-gui",
        // RPM package.
        "rpm -qip",
        "rpm -qlp",
        "rpm2cpio",
        "cpio",
        // AppImages.
        "--appimage-extract-and-run --version",
        "--appimage-extract",
        "squashfs-root/usr/bin/gameup-gui",
        // Version check and expected artifacts.
        "--version",
        "gameup-${VERSION}-linux-x86_64.tar.gz",
        "gameup-${VERSION}-linux-x86_64.tar.xz",
        "gameup_${VERSION}_amd64.deb",
        "gameup-${VERSION}-1.x86_64.rpm",
        "gameup-${VERSION}-x86_64.AppImage",
        "gameup-gui-${VERSION}-x86_64.AppImage",
    ] {
        assert_contains(&linux, needle, "linux smoke check");
    }
}

#[test]
fn release_workflow_builds_arch_package_in_container() {
    let workflow = read(".github/workflows/release.yml");
    let arch = workflow_job(&workflow, "arch");
    for needle in [
        "needs: prepare",
        "runs-on: ubuntu-latest",
        "docker run --rm",
        "-v \"$PWD:/src:ro\"",
        "-v \"$PWD/out:/out\"",
        "archlinux:base-devel@sha256:754e5935939a70ad97ee24578ecab61bd0d04575d9d6ad0a4063bda57c825d36",
        "packaging/arch/build-in-container.sh",
        "--repo /src",
        "--out /out",
        "--version \"$VERSION\"",
        "gameup-${VERSION}-1-x86_64.pkg.tar.zst",
        "out/gameup-*.pkg.tar.zst",
        "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
        "name: gameup-arch-x86_64",
        "if-no-files-found: error",
    ] {
        assert_contains(&arch, needle, "arch job");
    }
}

#[test]
fn release_workflow_builds_windows_zip_and_installer() {
    let workflow = read(".github/workflows/release.yml");
    let windows = workflow_job(&workflow, "windows");
    for needle in [
        "needs: prepare",
        "runs-on: windows-latest",
        "msystem: UCRT64",
        "choco install innosetup --version=6.7.1",
        "cargo build --release --locked --bins",
        "ntldd -R",
        "zip -r -9 \"${NAME}.zip\" \"${NAME}\"",
        "packaging/windows/build-installer.sh",
        "--version \"$VERSION\"",
        "--source-dir \"dist/${NAME}\"",
        "--out-dir dist",
        "dist/${NAME}-setup.exe",
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/DIR=",
        "gameup.exe --version",
        "unins000.exe",
        "dist/gameup-*.zip",
        "dist/gameup-*-setup.exe",
        "name: gameup-windows-x86_64",
        "if-no-files-found: error",
    ] {
        assert_contains(&windows, needle, "windows job");
    }
}

#[test]
fn release_workflow_prepares_and_publishes_aur_packages() {
    let workflow = read(".github/workflows/release.yml");
    let aur = workflow_job(&workflow, "aur");
    for needle in [
        "needs: [prepare, linux]",
        "runs-on: ubuntu-latest",
        "name: gameup-linux-x86_64",
        "curl -fsSL",
        "archive/refs/tags/v${VERSION}.tar.gz",
        "git archive --format=tar.gz",
        "gameup-${VERSION}-linux-x86_64.tar.gz",
        "packaging/aur/prepare-in-container.sh",
        "archlinux:base-devel@sha256:754e5935939a70ad97ee24578ecab61bd0d04575d9d6ad0a4063bda57c825d36",
        "--repo /src",
        "--source-tarball /work/source.tar.gz",
        "--bin-tarball /work/bin.tar.gz",
        "--out-dir /out",
        "name: gameup-aur",
        "path: aur-out",
        "AUR_SSH_PRIVATE_KEY",
        "if: github.ref_type == 'tag' && startsWith(github.ref_name, 'v')",
        "aur.archlinux.org ssh-ed25519",
        "known_hosts",
        "packaging/aur/push.sh",
        "--out-dir aur-out",
        "--version \"$VERSION\"",
    ] {
        assert_contains(&aur, needle, "aur job");
    }
}

#[test]
fn release_workflow_checksums_all_artifacts_and_keeps_dry_run() {
    let workflow = read(".github/workflows/release.yml");
    let release = workflow_job(&workflow, "release");
    for needle in [
        "needs: [prepare, linux, windows, arch]",
        "merge-multiple: true",
        // Expected artifacts per platform and format.
        "gameup-${VERSION}-linux-x86_64.tar.gz",
        "gameup-${VERSION}-linux-x86_64.tar.xz",
        "gameup_${VERSION}_amd64.deb",
        "gameup-${VERSION}-1.x86_64.rpm",
        "gameup-${VERSION}-1-x86_64.pkg.tar.zst",
        "gameup-${VERSION}-x86_64.AppImage",
        "gameup-gui-${VERSION}-x86_64.AppImage",
        "gameup-${VERSION}-windows-x86_64.zip",
        "gameup-${VERSION}-windows-x86_64-setup.exe",
        // Every format is covered by SHA256SUMS.
        "gameup-*.tar.gz",
        "gameup-*.tar.xz",
        "gameup_*.deb",
        "gameup-*.rpm",
        "gameup-*.pkg.tar.zst",
        "gameup-*.AppImage",
        "gameup-*.zip",
        "gameup-*-setup.exe",
        "! -name SHA256SUMS",
        "sort -z",
        "sha256sum \"$file\" >> SHA256SUMS",
        "test -s \"$file\"",
        "unexpected file not covered by release checksum patterns",
        "sha256sum -c SHA256SUMS",
        "name: gameup-release-checksums",
        "path: dist/SHA256SUMS",
        "files: dist/*",
        "if: github.ref_type == 'tag' && startsWith(github.ref_name, 'v')",
    ] {
        assert_contains(&release, needle, "release job");
    }
}

#[test]
fn release_workflow_uses_least_privilege_pinned_actions_and_audit() {
    let workflow = read(".github/workflows/release.yml");
    assert_contains(
        &workflow,
        "permissions:\n  contents: read\n",
        ".github/workflows/release.yml",
    );
    let linux = workflow_job(&workflow, "linux");
    for needle in [
        "cargo install --locked --version 0.23.0 cargo-audit",
        "cargo audit",
    ] {
        assert_contains(&linux, needle, "linux job");
    }
    let release = workflow_job(&workflow, "release");
    assert_contains(
        &release,
        "permissions:\n      contents: write",
        "release job permissions",
    );
    assert_actions_pinned(&workflow, ".github/workflows/release.yml");

    let dependabot = read(".github/dependabot.yml");
    for needle in [
        "version: 2",
        "package-ecosystem: cargo",
        "package-ecosystem: github-actions",
        "interval: weekly",
    ] {
        assert_contains(&dependabot, needle, ".github/dependabot.yml");
    }
}

#[test]
fn audit_workflow_runs_on_changes_and_is_read_only_and_pinned() {
    let workflow = read(".github/workflows/audit.yml");
    for needle in [
        "name: Dependency audit",
        "push:",
        "pull_request:",
        "schedule:",
        "permissions:\n  contents: read\n",
        "cargo install --locked --version 0.23.0 cargo-audit",
        "cargo audit",
    ] {
        assert_contains(&workflow, needle, ".github/workflows/audit.yml");
    }
    assert_actions_pinned(&workflow, ".github/workflows/audit.yml");
}

#[test]
fn user_and_contributor_docs_describe_linux_packages() {
    for rel in ["README.md", "README.uk.md"] {
        let doc = read(rel);
        for needle in [
            ".tar.gz",
            ".tar.xz",
            ".deb",
            "sudo apt install ./",
            ".rpm",
            "dnf install ./",
            "pacman -U",
            "AppImage",
            "chmod +x",
            "libfuse2",
            "--appimage-extract-and-run",
            "SHA256SUMS",
            "sha256sum -c --ignore-missing SHA256SUMS",
        ] {
            assert_contains(&doc, needle, rel);
        }
    }

    let contributing = read("CONTRIBUTING.md");
    for needle in [
        "packaging/linux/build-packages.sh",
        "packaging/arch/build-in-container.sh",
        "archlinux:base-devel",
        "linuxdeploy",
        "appimagetool",
        "workflow_dispatch",
        "SHA256SUMS",
        ".pkg.tar.zst",
    ] {
        assert_contains(&contributing, needle, "CONTRIBUTING.md");
    }
}

#[test]
fn user_and_contributor_docs_describe_windows_installer_and_zip() {
    for rel in ["README.md", "README.uk.md"] {
        let doc = read(rel);
        for needle in [
            "gameup-VERSION-windows-x86_64-setup.exe",
            "gameup-VERSION-windows-x86_64.zip",
            "certutil -hashfile",
        ] {
            assert_contains(&doc, needle, rel);
        }
        assert!(
            !doc.contains("yay -S gameup"),
            "{rel} must not advertise AUR packages before they are published"
        );
    }

    let contributing = read("CONTRIBUTING.md");
    for needle in [
        "packaging/windows/build-installer.sh",
        "Inno Setup",
        "gameup-VERSION-windows-x86_64-setup.exe",
        "packaging/aur/prepare.sh",
        "packaging/aur/push.sh",
        "AUR_SSH_PRIVATE_KEY",
    ] {
        assert_contains(&contributing, needle, "CONTRIBUTING.md");
    }

    let release = read("docs/release.md");
    for needle in [
        "gameup-VERSION-windows-x86_64-setup.exe",
        "packaging/windows/build-installer.sh",
        "Inno Setup",
        "packaging/aur/prepare-in-container.sh",
        "packaging/aur/push.sh",
        "AUR_SSH_PRIVATE_KEY",
        "gameup-bin",
    ] {
        assert_contains(&release, needle, "docs/release.md");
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
        "packaging/windows/gameup.iss.in",
        "packaging/windows/build-installer.sh",
        "packaging/aur/gameup/PKGBUILD.in",
        "packaging/aur/gameup-bin/PKGBUILD.in",
        "packaging/aur/prepare.sh",
        "packaging/aur/push.sh",
    ] {
        let path = Path::new(&repo_root()).join(rel);
        assert!(
            path.is_file(),
            "expected packaging asset at {}",
            path.display()
        );
    }
}
