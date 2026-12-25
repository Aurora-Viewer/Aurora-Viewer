//! Compiles the DOOM engine (`native/doomgeneric`, unmodified) with Aurora's
//! platform layer (`native/aurora/platform.c`) in place of doomgeneric's.

use std::path::Path;

fn main() {
    let engine = Path::new("native/doomgeneric");
    let platform = Path::new("native/aurora");
    println!("cargo:rerun-if-changed={}", engine.display());
    println!("cargo:rerun-if-changed={}", platform.display());

    let mut sources: Vec<_> = std::fs::read_dir(engine)
        .expect("the engine's sources are part of the crate")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "c"))
        .collect();
    sources.sort();

    let mut build = cc::Build::new();
    build.include(platform).include(engine).warnings(false).files(sources);
    build.file(platform.join("platform.c"));
    // The engine prints its progress on stdout, which carries the pictures
    // here: aurora_prelude.h, read before every file, sends it to the log.
    if build.get_compiler().is_like_msvc() {
        build.flag("/FIaurora_prelude.h").define("_CRT_SECURE_NO_WARNINGS", None);
    } else {
        build.std("gnu11").flag("-include").flag("aurora_prelude.h");
        // The engine was written for 32-bit x86 compilers: plain char is
        // signed, overflow wraps, and objects are read through other types.
        for flag in ["-fsigned-char", "-fwrapv", "-fno-strict-aliasing"] {
            build.flag(flag);
        }
        // What was a warning when it was written and is an error today.
        for flag in [
            "-Wno-implicit-function-declaration",
            "-Wno-implicit-int",
            "-Wno-int-conversion",
            "-Wno-incompatible-pointer-types",
        ] {
            build.flag_if_supported(flag);
        }
    }
    build.compile("aurora_doom_engine");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        // i_system.c (its message box, never reached: -nogui) and d_iwad.c
        // (the registry keys of the CD editions).
        println!("cargo:rustc-link-lib=user32");
        println!("cargo:rustc-link-lib=advapi32");
    }
}
