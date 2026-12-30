//! Deflates each catalogue (`catalog/<pack>.txt`) into `OUT_DIR/<pack>.deflate` (raw deflate).
use std::{env, fs, path::PathBuf};

const PACKS: [&str; 3] = ["lucide", "phosphor", "fluent"];

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    for pack in PACKS {
        let src = format!("catalog/{pack}.txt");
        println!("cargo:rerun-if-changed={src}");
        let text = fs::read(&src).unwrap_or_else(|e| panic!("reading {src}: {e}"));
        let packed = miniz_oxide::deflate::compress_to_vec(&text, 10);
        fs::write(out.join(format!("{pack}.deflate")), packed)
            .expect("writing the deflated catalogue");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
