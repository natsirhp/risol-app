//! Build helper for the Windows GNU toolchain.
//!
//! The minimal Rust GNU toolchain ships only a handful of Windows import
//! libraries and no `libshlwapi.a`, which a GUI dependency (`webbrowser`, used
//! for clickable links) asks the linker for. The `windows_x86_64_gnu` crate
//! that is already part of the build contains import entries for every Windows
//! API, including shlwapi's, so we give the linker a tiny linker script named
//! `libshlwapi.a` that forwards to it. MSVC and non-Windows builds are untouched.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if os != "windows" || target_env != "gnu" || arch != "x86_64" {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo")).join("gnu-import-shims");
    fs::create_dir_all(&out).expect("create shim dir");
    fs::write(out.join("libshlwapi.a"), "INPUT(-lwindows.0.52.0)\n").expect("write shim");
    println!("cargo:rustc-link-search=native={}", out.display());
}
