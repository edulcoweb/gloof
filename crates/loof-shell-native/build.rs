//! Compiles the shader of the glass pass with the shell.
//!
//! Compiled at run time, it held the first frame of every surface for 8 to 35 s:
//! FXC takes that long on it, whatever its loops. A build on Windows compiles the three entries the
//! pass uses (the vertex shader, the pixel shader without and with the liquid body) into `OUT_DIR`
//! and sets `glass_precompiled`; the pass then reads them from the executable. A build elsewhere (a
//! type check from Linux) leaves the cfg off, and the pass compiles the source on its first frame
//! as before. A shader that does not compile fails the build, with FXC's message.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(glass_precompiled)");
    println!("cargo:rerun-if-changed=src/glass_pass.hlsl");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    #[cfg(windows)]
    {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set"));
        let source = std::fs::read_to_string("src/glass_pass.hlsl").expect("read the glass shader");
        for (entry, target, body, file) in [
            ("vs", "vs_4_0", false, "glass_vs.cso"),
            ("ps", "ps_4_0", false, "glass_ps.cso"),
            ("ps", "ps_4_0", true, "glass_ps_body.cso"),
        ] {
            let code = fxc::compile(&source, entry, target, body).unwrap_or_else(|message| {
                panic!("glass shader `{entry}` (body {body}): {message}")
            });
            std::fs::write(out.join(file), code).expect("write the compiled glass shader");
        }
        println!("cargo:rustc-cfg=glass_precompiled");
    }
}

#[cfg(windows)]
mod fxc {
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{D3D_SHADER_MACRO, ID3DBlob};
    use windows::core::PCSTR;

    /// The same call as `glass_pass::compile`: same macro, same flags, so the same bytecode.
    pub fn compile(source: &str, entry: &str, target: &str, body: bool) -> Result<Vec<u8>, String> {
        let entry = std::ffi::CString::new(entry).unwrap();
        let target = std::ffi::CString::new(target).unwrap();
        let defines = [
            D3D_SHADER_MACRO {
                Name: PCSTR(c"BODY".as_ptr().cast()),
                Definition: PCSTR(if body { c"1" } else { c"0" }.as_ptr().cast()),
            },
            D3D_SHADER_MACRO::default(),
        ];
        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        // SAFETY: the source, the defines and the names outlive the call; the blobs are owned.
        let compiled = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                PCSTR::null(),
                Some(defines.as_ptr()),
                None,
                PCSTR(entry.as_ptr().cast()),
                PCSTR(target.as_ptr().cast()),
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        let bytes = |blob: &ID3DBlob| {
            // SAFETY: the blob owns `GetBufferSize` bytes at `GetBufferPointer`.
            unsafe {
                std::slice::from_raw_parts(
                    blob.GetBufferPointer().cast::<u8>(),
                    blob.GetBufferSize(),
                )
            }
            .to_vec()
        };
        match compiled {
            Ok(()) => code.as_ref().map(bytes).ok_or_else(|| "no code".to_owned()),
            Err(error) => Err(errors
                .as_ref()
                .map(|errors| String::from_utf8_lossy(&bytes(errors)).into_owned())
                .unwrap_or_else(|| error.to_string())),
        }
    }
}
