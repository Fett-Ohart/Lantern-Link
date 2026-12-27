// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! Builds our copy of dav1d (crates/dav1d) with the C compiler and nasm. Its
//! own build needs Meson; the few choices that makes are written out here.
use super::{env, run};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const VERSION: &str = "1.5.5";

const PLAIN: &str = "cdf cpu ctx data decode dequant_tables getbits intra_edge itx_1d lf_mask lib \
    log mem msac obu pal picture qm ref refmvs scan tables thread_task warpmv wedge";
/// Built for the one depth used here, 8 bits.
const DEPTH: &str = "cdef_apply cdef fg_apply filmgrain ipred_prepare ipred itx lf_apply \
    loopfilter looprestoration lr_apply mc recon";
const X86: &str = "cpuid lf_mask msac pal refmvs \
    cdef_sse filmgrain_sse ipred_sse itx_sse loopfilter_sse looprestoration_sse mc_sse \
    cdef_avx2 filmgrain_avx2 ipred_avx2 itx_avx2 loopfilter_avx2 looprestoration_avx2 mc_avx2 \
    cdef_avx512 filmgrain_avx512 ipred_avx512 itx_avx512 loopfilter_avx512 \
    looprestoration_avx512 mc_avx512";
const ARM64: &str = "itx lf_mask looprestoration_common msac refmvs cdef filmgrain ipred \
    loopfilter looprestoration mc mc_dotprod";

fn config(arm: bool, windows: bool) -> String {
    let (x86, linux) = (!arm, !windows);
    let sets: [(&str, bool); 8] = [
        ("CONFIG_8BPC TRIM_DSP_FUNCTIONS", true),
        ("ARCH_AARCH64", arm),
        ("ARCH_X86 ARCH_X86_64", x86),
        // No text of its own: what's wrong with a picture is for the app.
        (
            "CONFIG_16BPC CONFIG_ASM_DEBUG CONFIG_LOG ENDIANNESS_BIG ARCH_ARM ARCH_X86_32 \
             ARCH_PPC64LE ARCH_RISCV ARCH_RV32 ARCH_RV64 ARCH_LOONGARCH ARCH_LOONGARCH32 \
             ARCH_LOONGARCH64",
            false,
        ),
        (
            "HAVE_ASM HAVE_C11_GENERIC HAVE_SYS_TYPES_H HAVE_UNISTD_H",
            true,
        ),
        // What the ARM parts are built with; the PC is asked at run time.
        (
            "HAVE_GETAUXVAL HAVE_AS_FUNC HAVE_AS_ARCH_DIRECTIVE \
             HAVE_AS_ARCHEXT_DOTPROD_DIRECTIVE HAVE_DOTPROD",
            arm,
        ),
        (
            "HAVE_CLOCK_GETTIME HAVE_SIGACTION HAVE_POSIX_MEMALIGN HAVE_MEMALIGN \
             HAVE_ALIGNED_ALLOC HAVE_DLSYM HAVE_PTHREAD_GETAFFINITY_NP \
             HAVE_PTHREAD_SETAFFINITY_NP HAVE_PTHREAD_SETNAME_NP",
            linux,
        ),
        (
            "HAVE_ELF_AUX_INFO HAVE_PTHREAD_NP_H HAVE_PTHREAD_SET_NAME_NP \
             HAVE_AS_ARCHEXT_I8MM_DIRECTIVE HAVE_AS_ARCHEXT_SVE_DIRECTIVE \
             HAVE_AS_ARCHEXT_SVE2_DIRECTIVE HAVE_I8MM HAVE_SVE HAVE_SVE2",
            false,
        ),
    ];
    let mut text = String::from("#pragma once\n");
    for (names, on) in sets {
        for name in names.split_whitespace() {
            text += &format!("#define {name} {}\n", on as u8);
        }
    }
    text += &format!("#define HAVE_IO_H {}\n", windows as u8);
    if arm {
        text += "#define AS_ARCH_LEVEL armv8.2-a+crc\n#define PIC 3\n";
    }
    if windows {
        text += "#define _WIN32_WINNT 0x0601\n#define UNICODE 1\n#define _UNICODE 1\n\
            #define __USE_MINGW_ANSI_STDIO 1\n#define _FILE_OFFSET_BITS 64\n";
    }
    text
}

/// Build dav1d and the C file that joins it to Rust, as one library in `out`.
pub fn build(here: &Path, out: &Path, cross: &str) {
    let dir = (here.join("../dav1d").canonicalize()).expect("crates/dav1d");
    println!("cargo::rerun-if-changed={}", dir.display());
    println!("cargo::rerun-if-changed=c/dav1d_join.c");
    let arm = env("CARGO_CFG_TARGET_ARCH") == "aarch64";
    let windows = env("CARGO_CFG_TARGET_OS") == "windows";
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out).expect("the output folder");
    let write = |name: &str, text: &str| std::fs::write(out.join(name), text).expect(name);
    write("config.h", &config(arm, windows));
    write(
        "vcs_version.h",
        &format!("#define DAV1D_VERSION \"{VERSION}\"\n"),
    );
    write(
        "config.asm",
        "%define private_prefix dav1d\n%define ARCH_X86_64 1\n%define ARCH_X86_32 0\n\
         %define PIC 1\n%define FORCE_VEX_ENCODING 0\n%define STACK_ALIGNMENT 16\n",
    );
    let src = dir.join("src");
    let cc = |from: PathBuf, extra: &[&str]| {
        let to = out.join(format!(
            "{}{}.o",
            from.file_stem().unwrap().to_string_lossy(),
            if from.extension().is_some_and(|e| e == "S") {
                "_asm"
            } else if from.starts_with(src.join("x86")) || from.starts_with(src.join("arm")) {
                "_arch"
            } else {
                ""
            }
        ));
        let mut c = Command::new(format!("{cross}gcc"));
        c.args(["-O3", "-DNDEBUG", "-fPIC", "-fvisibility=hidden", "-c"])
            .args(["-fomit-frame-pointer", "-ffast-math", "-w", "-Werror=vla"])
            .args(extra);
        if from.extension().is_some_and(|e| e == "c") {
            c.arg("-std=c99");
        }
        if windows {
            c.arg("-mcmodel=small");
        } else {
            c.args(["-D_GNU_SOURCE", "-pthread"]);
        }
        for i in [out, &dir, &dir.join("include"), &dir.join("include/dav1d")] {
            c.arg("-I").arg(i);
        }
        c.arg(from).arg("-o").arg(&to);
        (c, to)
    };
    let nasm = |name: &str| {
        let to = out.join(format!("{name}_x86.o"));
        let mut c = Command::new("nasm");
        // Its folders have to end in a slash.
        c.args(["-f", if windows { "win64" } else { "elf64" }])
            .arg(format!("-I{}/", src.display()))
            .arg(format!("-I{}/", out.display()))
            .arg(src.join(format!("x86/{name}.asm")))
            .arg("-o")
            .arg(&to);
        (c, to)
    };
    let mut all: Vec<(Command, PathBuf)> = Vec::new();
    for f in PLAIN.split_whitespace() {
        all.push(cc(src.join(format!("{f}.c")), &[]));
    }
    for f in DEPTH.split_whitespace() {
        all.push(cc(src.join(format!("{f}_tmpl.c")), &["-DBITDEPTH=8"]));
    }
    if windows {
        all.push(cc(src.join("win32/thread.c"), &[]));
    }
    if arm {
        all.push(cc(src.join("arm/cpu.c"), &[]));
        for f in ARM64.split_whitespace() {
            all.push(cc(src.join(format!("arm/64/{f}.S")), &[]));
        }
    } else {
        all.push(cc(src.join("x86/cpu.c"), &[]));
        all.extend(X86.split_whitespace().map(nasm));
    }
    all.push(cc(
        here.join("c/dav1d_join.c"),
        &["-Wall", "-Wextra", "-Werror"],
    ));
    let jobs: usize = env("NUM_JOBS").parse().unwrap_or(2);
    let (next, made) = (AtomicUsize::new(0), all.len());
    let objects: Vec<PathBuf> = all.iter().map(|a| a.1.clone()).collect();
    let all: Vec<_> = all
        .into_iter()
        .map(|a| std::sync::Mutex::new(a.0))
        .collect();
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, 32) {
            s.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n >= made {
                        return;
                    }
                    run(&mut all[n].lock().unwrap(), "Building dav1d");
                }
            });
        }
    });
    run(
        Command::new(format!("{cross}ar"))
            .arg("crs")
            .arg(out.join("liblantern_dav1d.a"))
            .args(objects),
        "Packing dav1d",
    );
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=lantern_dav1d");
}
