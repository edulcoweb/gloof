//! Embeds the production icon `gloof.ico` in `gloof-settings.exe`.
//!
//! Same .ico as the core (`loof-core/build.rs`), compiled here by `embed-resource` like there,
//! already in the GPUI graph (it is what embeds GPUI's manifest): this workspace gets no new build
//! dependency. The icon carries ID 1, the one GPUI loads for its window class.
//!
//! The same .rc carries the version resource; its version comes from `version.h`,
//! generated here from the package version.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=resources/settings.rc");
    println!("cargo:rerun-if-changed=../../assets/branding/prod/gloof.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
        let version = |part: &str| std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap();
        let header = format!(
            "#define GLOOF_VERSION_NUM {},{},{},0\n#define GLOOF_VERSION_STR \"{}\"\n",
            version("MAJOR"),
            version("MINOR"),
            version("PATCH"),
            std::env::var("CARGO_PKG_VERSION").unwrap(),
        );
        std::fs::write(out_dir.join("version.h"), header).expect("write version.h");
        embed_resource::compile(
            "resources/settings.rc",
            embed_resource::ParamsIncludeDirs([&out_dir]),
        )
        .manifest_required()
        .expect("compile the gloof Settings icon and version resource");
    }
}
