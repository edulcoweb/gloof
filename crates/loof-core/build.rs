fn main() {
    println!("cargo:rerun-if-changed=../../assets/branding/prod/gloof.ico");
    println!("cargo:rerun-if-changed=resources/core.rc");
    // The build day Settings shows in Advanced > About. `package.ps1` and
    // `dev-run.ps1` pass today's date in `LOOF_BUILD_DATE`: a new day changes the variable, which
    // reruns this script and rebuilds the core, so their builds carry the day they were made. A
    // plain `cargo build` falls back to the clock, rerun when a source of the core or the recorded
    // provenance changes: there the date is that of the last rebuild of the core.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-env-changed=LOOF_BUILD_PROVENANCE");
    println!("cargo:rerun-if-env-changed=LOOF_BUILD_DATE");
    let date = std::env::var("LOOF_BUILD_DATE")
        .ok()
        .filter(|date| is_date(date))
        .unwrap_or_else(utc_date);
    println!("cargo:rustc-env=LOOF_BUILD_DATE={date}");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Task Manager and the file properties show the description, not the file name.
        // Same approach as `loof-rescue/build.rs`: `embed-resource` and a `version.h` generated
        // from the package version.
        let out_dir =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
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
            "resources/core.rc",
            embed_resource::ParamsIncludeDirs([&out_dir]),
        )
        .manifest_required()
        .expect("compile the production gloof application icon");
    }
}

/// Whether `text` has the shape `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.char_indices().all(|(index, character)| match index {
            4 | 7 => character == '-',
            _ => character.is_ascii_digit(),
        })
}

/// Today, `YYYY-MM-DD` in UTC, from the system clock (no date crate for a build script).
fn utc_date() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400) as i64;
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
