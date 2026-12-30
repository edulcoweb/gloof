//! Embeds the version resource in `gloof-gpui-host.exe`: Task Manager and the file
//! properties show its FileDescription, not the file name. Same approach as `loof-settings/build.rs`:
//! `embed-resource`, already in the GPUI graph, and a `version.h` generated from the package version.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=resources/gpui-host.rc");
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
            "resources/gpui-host.rc",
            embed_resource::ParamsIncludeDirs([&out_dir]),
        )
        .manifest_required()
        .expect("compile the gloof shell host version resource");
    }
}
