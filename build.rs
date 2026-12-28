//! Builds the small C++ shim (`native/lt_shim.cpp`) against the system
//! libtorrent-rasterbar and links it into the crate.
//!
//! Requirements: a C++17 compiler (g++ on Linux and MinGW on Windows),
//! `pkg-config` with `libtorrent-rasterbar`, an archiver (`ar`), and Boost
//! headers. Boost headers are searched in `$BOOST_ROOT`, `pkg-config` include
//! paths, the `pkg-config` prefix (`<prefix>/include`), standard system paths,
//! MSYS2 prefixes on Windows, and `$HOME/.local/boost/include`.
//!
//! Toolchain commands can be overridden with `CXX`, `AR`, and `PKG_CONFIG`.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(cmd: &mut Command) -> String {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("failed to run {:?}: {e}", cmd.get_program()));
    if !out.status.success() {
        panic!(
            "command {:?} failed:\n{}{}",
            cmd,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn try_run(cmd: &mut Command) -> Option<String> {
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn env_or(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn home_dir() -> Option<PathBuf> {
    env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn include_dirs_from_cflags(cflags: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut tokens = cflags.split_whitespace().peekable();
    while let Some(token) = tokens.next() {
        if let Some(dir) = token.strip_prefix("-I") {
            if dir.is_empty() {
                if let Some(next) = tokens.next() {
                    dirs.push(PathBuf::from(next));
                }
            } else {
                dirs.push(PathBuf::from(dir));
            }
        }
    }
    dirs
}

fn boost_include_candidates(
    target_os: &str,
    pkg_prefix: Option<&Path>,
    pkg_cflags: &str,
) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    candidates.extend(include_dirs_from_cflags(pkg_cflags));

    if let Ok(root) = env::var("BOOST_ROOT")
        && !root.trim().is_empty()
    {
        let root = PathBuf::from(root);
        candidates.push(root.clone());
        candidates.push(root.join("include"));
    }

    if let Some(prefix) = pkg_prefix
        && !prefix.as_os_str().is_empty()
    {
        candidates.push(prefix.join("include"));
    }

    if target_os == "windows" {
        // MSYS2/MinGW installs Boost headers under one of these prefixes.
        if let Ok(mingw_prefix) = env::var("MINGW_PREFIX")
            && !mingw_prefix.trim().is_empty()
        {
            candidates.push(PathBuf::from(&mingw_prefix).join("include"));
        }
        for root in [
            "C:/msys64/mingw64/include",
            "C:/msys64/ucrt64/include",
            "C:/msys64/clang64/include",
            "/mingw64/include",
            "/ucrt64/include",
            "/clang64/include",
        ] {
            candidates.push(PathBuf::from(root));
        }
        // Some MSYS2 setups expose the MinGW tree through the Unix root.
        for root in ["/mingw64", "/ucrt64", "/clang64"] {
            candidates.push(PathBuf::from(root).join("include"));
        }
    }

    candidates.push(PathBuf::from("/usr/include"));
    candidates.push(PathBuf::from("/usr/local/include"));
    if let Some(home) = home_dir() {
        candidates.push(home.join(".local/boost/include"));
        candidates.push(home.join(".local/include"));
    }

    candidates
}

fn find_boost_include(
    target_os: &str,
    pkg_prefix: Option<&Path>,
    pkg_cflags: &str,
) -> Option<PathBuf> {
    boost_include_candidates(target_os, pkg_prefix, pkg_cflags)
        .into_iter()
        .find(|dir| dir.join("boost/config.hpp").is_file())
}

fn main() {
    println!("cargo:rerun-if-changed=native/lt_shim.cpp");
    println!("cargo:rerun-if-changed=native/lt_shim.h");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=BOOST_ROOT");
    println!("cargo:rerun-if-env-changed=CXX");
    println!("cargo:rerun-if-env-changed=AR");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG");
    println!("cargo:rerun-if-env-changed=MINGW_PREFIX");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();
    let host = env::var("HOST").unwrap_or_default();

    if target_os == "windows" && target_env == "msvc" {
        panic!(
            "the GameUP native shim requires a MinGW (windows-gnu) toolchain; MSVC is not supported"
        );
    }

    let default_cxx = if target_os == "windows" && !target.is_empty() && target != host {
        // Cross-compiling Windows from another host: prefer the target-prefixed
        // MinGW compiler when available.
        format!("{target}-g++")
    } else {
        "g++".to_string()
    };
    let cxx_bin = env_or("CXX", &default_cxx);
    let ar_bin = env_or("AR", "ar");
    let pkg_config_bin = env_or("PKG_CONFIG", "pkg-config");

    let pkg_cflags = run(Command::new(&pkg_config_bin).args(["--cflags", "libtorrent-rasterbar"]));
    let pkg_libs = run(Command::new(&pkg_config_bin).args(["--libs", "libtorrent-rasterbar"]));
    let pkg_prefix = try_run(
        Command::new(&pkg_config_bin).args(["--variable=prefix", "libtorrent-rasterbar"]),
    )
    .filter(|p| !p.is_empty())
    .map(PathBuf::from);

    let boost_include =
        find_boost_include(&target_os, pkg_prefix.as_deref(), &pkg_cflags).unwrap_or_else(|| {
            panic!(
                "Boost headers (boost/config.hpp) not found. Install them (Linux: e.g. \
                 `sudo pacman -S boost` or `libboost-dev`; Windows/MSYS2: \
                 `mingw-w64-ucrt-x86_64-boost`), or set BOOST_ROOT to a prefix containing include/boost."
            )
        });

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("lt_shim.o");
    let archive = out_dir.join("liblt_shim.a");

    let mut cxx = Command::new(&cxx_bin);
    cxx.arg("-std=c++17").arg("-O2").arg("-fPIC").arg("-c");
    cxx.arg("native/lt_shim.cpp").arg("-o").arg(&obj);
    cxx.arg(format!("-I{}", boost_include.display()));
    for flag in pkg_cflags.split_whitespace() {
        if flag.starts_with("-l") || flag.starts_with("-Wl,") {
            continue;
        }
        cxx.arg(flag);
    }
    run(&mut cxx);

    let _ = std::fs::remove_file(&archive);
    run(Command::new(&ar_bin).arg("crs").arg(&archive).arg(&obj));

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=lt_shim");
    // Both Linux/GCC and MinGW-w64 use the GNU C++ runtime (`libstdc++`).
    println!("cargo:rustc-link-lib=stdc++");
    for flag in pkg_libs.split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            if !dir.is_empty() {
                println!("cargo:rustc-link-search=native={dir}");
            }
        } else if let Some(lib) = flag.strip_prefix("-l") {
            if !lib.is_empty() {
                println!("cargo:rustc-link-lib={lib}");
            }
        } else if flag == "-pthread" {
            println!("cargo:rustc-link-lib=pthread");
        }
    }

    if target_os == "windows" {
        // System libraries libtorrent/Boost/OpenSSL static archive objects
        // reference on MinGW-w64 but which `.pc` files do not always list.
        for lib in [
            "ws2_32",
            "wsock32",
            "iphlpapi",
            "crypt32",
            "bcrypt",
            "userenv",
            "pthread",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }

    // Keep `Path` import used in case of future changes.
    let _ = Path::new("native");
}
