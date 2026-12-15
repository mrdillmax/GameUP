//! Builds the small C++ shim (`native/lt_shim.cpp`) against the system
//! libtorrent-rasterbar and links it into the crate.
//!
//! Requirements: g++ (C++17), `pkg-config` with `libtorrent-rasterbar`, and
//! Boost headers. Boost headers are searched in `$BOOST_ROOT`, `/usr/include`,
//! `/usr/local/include` and `$HOME/.local/boost/include`.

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

fn find_boost_include() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(root) = env::var("BOOST_ROOT") {
        let root = PathBuf::from(root);
        candidates.push(root.clone());
        candidates.push(root.join("include"));
    }
    candidates.push(PathBuf::from("/usr/include"));
    candidates.push(PathBuf::from("/usr/local/include"));
    if let Ok(home) = env::var("HOME") {
        candidates.push(PathBuf::from(&home).join(".local/boost/include"));
        candidates.push(PathBuf::from(&home).join(".local/include"));
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("boost/config.hpp").is_file())
}

fn main() {
    println!("cargo:rerun-if-changed=native/lt_shim.cpp");
    println!("cargo:rerun-if-changed=native/lt_shim.h");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=BOOST_ROOT");

    let boost_include = find_boost_include().unwrap_or_else(|| {
        panic!(
            "Boost headers (boost/config.hpp) not found. Install them (e.g. `sudo pacman -S boost`), \
             or set BOOST_ROOT to a prefix containing include/boost."
        )
    });

    let pkg_cflags = run(Command::new("pkg-config").args(["--cflags", "libtorrent-rasterbar"]));
    let pkg_libs = run(Command::new("pkg-config").args(["--libs", "libtorrent-rasterbar"]));

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("lt_shim.o");
    let archive = out_dir.join("liblt_shim.a");

    let mut cxx = Command::new("g++");
    cxx.arg("-std=c++17").arg("-O2").arg("-fPIC").arg("-c");
    cxx.arg("native/lt_shim.cpp").arg("-o").arg(&obj);
    cxx.arg(format!("-I{}", boost_include.display()));
    for flag in pkg_cflags.split_whitespace() {
        if flag.starts_with("-l") {
            continue;
        }
        cxx.arg(flag);
    }
    run(&mut cxx);

    let _ = std::fs::remove_file(&archive);
    run(Command::new("ar")
        .arg("crs")
        .arg(&archive)
        .arg(&obj));

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=lt_shim");
    println!("cargo:rustc-link-lib=stdc++");
    for flag in pkg_libs.split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        } else if let Some(lib) = flag.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={lib}");
        }
    }

    // Keep `Path` import used in case of future changes.
    let _ = Path::new("native");
}
