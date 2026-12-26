// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Two build steps:
//!
//! * With the `lmdb` feature, builds the vendored LMDB 1.0.4 that the C
//!   version links, so the Rust port reads and writes the same database
//!   files. LMDB is third-party code (src/vendored/lmdb), not part of Olaf.
//! * Always, turns the in-memory reference header `src/olaf_fp_ref_mem.h`
//!   (the file `olaf_mem store` prints, which the C ESP32 and browser builds
//!   compile in) into Rust constants, so the Rust builds compile in the same
//!   reference. Set `OLAF_FP_REF_MEM` to the path of another header to use
//!   that one instead.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    #[cfg(feature = "lmdb")]
    build_lmdb(&root);
    reference_header(&root);
    pick_engine();
}

fn pick_engine() {
    let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}")).unwrap_or_default();
    let arch = target("ARCH");
    let has_float_unit = target("FEATURE").split(',').any(|feature| feature == "f");
    let small_chip = ["xtensa", "riscv32", "arm"].contains(&arch.as_str());
    println!("cargo::rustc-check-cfg=cfg(lean_engine, soft_engine)");
    if small_chip || cfg!(feature = "lean") {
        println!("cargo::rustc-cfg=lean_engine");
    }
    if arch == "riscv32" && !has_float_unit || cfg!(feature = "soft") {
        println!("cargo::rustc-cfg=soft_engine");
    }
}

#[cfg(feature = "lmdb")]
fn build_lmdb(root: &Path) {
    let dir = root.join("src/vendored/lmdb");
    println!("cargo:rerun-if-changed={}", dir.display());
    cc::Build::new()
        .file(dir.join("mdb.c"))
        .file(dir.join("midl.c"))
        .include(&dir)
        .flag_if_supported("-std=c11")
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-pedantic")
        .opt_level(2)
        .warnings(false)
        .compile("lmdb");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        println!("cargo:rustc-link-lib=pthread");
    }
}

/// The value after `name =` up to the semicolon, trimmed.
fn assignment<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text
        .find(name)
        .unwrap_or_else(|| panic!("reference header has no {name}"));
    let rest = &text[start + name.len()..];
    let rest = &rest[rest.find('=').expect("assignment") + 1..];
    rest[..rest.find(';').expect("semicolon")].trim()
}

/// The bytes of a C string literal, with its escapes resolved.
fn c_string(literal: &str) -> Vec<u8> {
    let inner = literal
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .expect("path is a string literal");
    let mut out = Vec::new();
    let mut bytes = inner.bytes();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(other) => out.push(other),
            None => out.push(b'\\'),
        }
    }
    out
}

fn reference_header(root: &Path) {
    println!("cargo:rerun-if-env-changed=OLAF_FP_REF_MEM");
    let path = match std::env::var_os("OLAF_FP_REF_MEM") {
        Some(p) => PathBuf::from(p),
        None => root.join("src/olaf_fp_ref_mem.h"),
    };
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("can't read reference header {}: {e}", path.display()));

    // An empty recording prints no array, only the metadata.
    let fps: Vec<u64> = match text.find("olaf_db_mem_fps[]") {
        None => Vec::new(),
        Some(at) => {
            let body = &text[at..];
            let body =
                &body[body.find('{').expect("array") + 1..body.find("};").expect("array end")];
            body.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| v.parse().expect("fingerprint"))
                .collect()
        }
    };
    let length: usize = assignment(&text, "olaf_db_mem_fp_length")
        .parse()
        .expect("length");
    let id: u32 = assignment(&text, "olaf_db_mem_audio_id")
        .parse()
        .expect("id");
    let audio_path = c_string(assignment(&text, "olaf_db_mem_audio_path"));
    let duration: f64 = assignment(&text, "olaf_db_mem_audio_duration")
        .parse()
        .expect("duration");

    let mut out = String::new();
    write!(
        out,
        "/// Packed fingerprints, sorted.\npub static FPS: [u64; {}] = [",
        fps.len()
    )
    .expect("write to a String");
    for v in &fps {
        write!(out, "{v},").expect("write to a String");
    }
    out.push_str("];\n");
    write!(
        out,
        "/// `olaf_db_mem_fp_length`.\npub const LENGTH: usize = {length};\n"
    )
    .expect("write to a String");
    write!(
        out,
        "/// `olaf_db_mem_audio_id`.\npub const AUDIO_ID: u32 = {id};\n"
    )
    .expect("write to a String");
    write!(
        out,
        "/// `olaf_db_mem_audio_path`.\npub const AUDIO_PATH: &[u8] = &{audio_path:?};\n"
    )
    .expect("write to a String");
    write!(
        out,
        "/// `olaf_db_mem_audio_duration`.\npub const AUDIO_DURATION: f64 = {duration:?};\n"
    )
    .expect("write to a String");
    let dest =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("olaf_fp_ref_mem.rs");
    std::fs::write(dest, out).expect("write reference");
}
