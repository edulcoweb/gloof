//! The publisher check of a release: before launching N, the guardian checks that
//! every PE of `current\` carries a valid Authenticode signature from the publisher of N−1.
//!
//! The policy follows N−1. A signed release only ever leads to a release signed by the same
//! publisher. Unsigned development and probe builds may follow one another, but a file whose
//! signature is present and invalid (tampered, wrong chain) is refused in every case. Revocation is
//! not checked online: the guardian must work offline, and the timestamp keeps the signature valid
//! after the three-day certificate expires.
//!
//! One exception, by file name: a file gloof ships as its author made it ([`REDISTRIBUTED`]) may keep
//! its author's valid signature.

use std::path::Path;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::core::{HSTRING, PCWSTR};

/// `TRUST_E_NOSIGNATURE`: no signature at all.
const NO_SIGNATURE: i32 = 0x800B_0100_u32 as i32;

/// The files a release ships as their author made them, with the publisher whose valid signature
/// they may keep: a certificate may not be allowed to sign someone else's file. That publisher is
/// accepted for that file only.
pub const REDISTRIBUTED: [(&str, &str); 1] = [(
    "Microsoft.WindowsAppRuntime.Bootstrap.dll",
    "Microsoft Corporation",
)];

/// Whether the file `name` of a release may carry the valid signature of `signer`, who is not the
/// publisher of the release.
pub(crate) fn may_keep_signer(name: &str, signer: &str) -> bool {
    REDISTRIBUTED
        .iter()
        .any(|(file, author)| file.eq_ignore_ascii_case(name) && *author == signer)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    Unsigned,
    /// Valid, with the simple display name of the signer (`Yann Mithieux`).
    Valid {
        publisher: String,
    },
    /// Present but refused by Windows: the `HRESULT` of `WinVerifyTrust`.
    Invalid(i32),
}

/// The Authenticode signature of one file.
pub fn signature(path: &Path) -> Signature {
    let wide = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` and `file` outlive both calls; the state opened by VERIFY is closed below.
    let status = unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let result = match status {
        0 => match signer_name(data.hWVTStateData) {
            Some(publisher) => Signature::Valid { publisher },
            None => Signature::Invalid(status),
        },
        NO_SIGNATURE => Signature::Unsigned,
        other => Signature::Invalid(other),
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: closes the state data opened by the VERIFY call above.
    unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
    }
    result
}

/// The simple display name of the leaf certificate of the first signer.
fn signer_name(state: HANDLE) -> Option<String> {
    // SAFETY: pointers come from WinTrust for the still-open state and are only read here.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        let certificate = WTHelperGetProvCertFromChain(signer, 0);
        if certificate.is_null() || (*certificate).pCert.is_null() {
            return None;
        }
        let context = (*certificate).pCert;
        let length = CertGetNameStringW(context, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None);
        if length <= 1 {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        CertGetNameStringW(
            context,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut buffer),
        );
        Some(String::from_utf16_lossy(&buffer[..length as usize - 1]))
    }
}

/// The publisher a release commits its successor to: the signer of its core, when validly signed.
pub fn publisher_of(core: &Path) -> Option<String> {
    match signature(core) {
        Signature::Valid { publisher } => Some(publisher),
        Signature::Unsigned | Signature::Invalid(_) => None,
    }
}

/// Checks the release in `current`: every `required` file is there, and every `.exe` or `.dll`
/// passes the policy for `publisher` (see the module documentation). Returns what was refused.
pub fn verify_release(
    current: &Path,
    required: &[&str],
    publisher: Option<&str>,
) -> Result<(), Vec<String>> {
    let mut refused: Vec<String> = required
        .iter()
        .filter(|name| !current.join(name).is_file())
        .map(|name| format!("{name}: missing"))
        .collect();
    let entries = match std::fs::read_dir(current) {
        Ok(entries) => entries,
        Err(error) => return Err(vec![format!("{}: {error}", current.display())]),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_pe = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("exe") || extension.eq_ignore_ascii_case("dll")
            });
        if !is_pe {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(problem) = refusal(&name, &signature(&path), publisher) {
            refused.push(format!("{name}: {problem}"));
        }
    }
    if refused.is_empty() {
        Ok(())
    } else {
        Err(refused)
    }
}

/// Why `signature`, that of the file `name`, fails the policy for `publisher`, if it does.
fn refusal(name: &str, signature: &Signature, publisher: Option<&str>) -> Option<String> {
    match (signature, publisher) {
        (Signature::Invalid(status), _) => Some(format!("invalid signature (0x{status:08X})")),
        (Signature::Valid { publisher: actual }, Some(expected))
            if actual != expected && !may_keep_signer(name, actual) =>
        {
            Some(format!("signed by '{actual}', expected '{expected}'"))
        }
        (Signature::Unsigned, Some(expected)) => Some(format!("unsigned, expected '{expected}'")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_follows_the_previous_release() {
        let mine = Signature::Valid {
            publisher: "Yann Mithieux".into(),
        };
        let other = Signature::Valid {
            publisher: "Someone Else".into(),
        };
        let signed = Some("Yann Mithieux");
        let refusal =
            |signature: &Signature, publisher| refusal("gloof-core.exe", signature, publisher);
        // A signed release leads only to the same publisher.
        assert_eq!(refusal(&mine, signed), None);
        assert!(refusal(&other, signed).is_some());
        assert!(refusal(&Signature::Unsigned, signed).is_some());
        // Unsigned builds may follow one another, signed or not.
        assert_eq!(refusal(&Signature::Unsigned, None), None);
        assert_eq!(refusal(&mine, None), None);
        // A broken signature is refused whatever the policy.
        assert!(refusal(&Signature::Invalid(-1), None).is_some());
        assert!(refusal(&Signature::Invalid(-1), signed).is_some());
    }

    #[test]
    fn a_redistributed_file_may_keep_its_author_and_nothing_else_may() {
        let by = |publisher: &str| Signature::Valid {
            publisher: publisher.into(),
        };
        let bootstrap = "Microsoft.WindowsAppRuntime.Bootstrap.dll";
        let signed = Some("Yann Mithieux");
        assert_eq!(refusal(bootstrap, &by("Yann Mithieux"), signed), None);
        assert_eq!(
            refusal(bootstrap, &by("Microsoft Corporation"), signed),
            None
        );
        // That file only, that author only, and only validly signed.
        assert!(refusal("gloof-core.exe", &by("Microsoft Corporation"), signed).is_some());
        assert!(refusal("other.dll", &by("Microsoft Corporation"), signed).is_some());
        assert!(refusal(bootstrap, &by("Someone Else"), signed).is_some());
        assert!(refusal(bootstrap, &Signature::Unsigned, signed).is_some());
        assert!(refusal(bootstrap, &Signature::Invalid(-1), signed).is_some());
    }

    #[test]
    fn a_development_binary_is_unsigned() {
        let test_binary = std::env::current_exe().unwrap();
        assert_eq!(signature(&test_binary), Signature::Unsigned);
        assert_eq!(publisher_of(&test_binary), None);
    }

    #[test]
    fn a_release_missing_an_executable_is_refused() {
        let root = crate::scratch::Root::new("trust");
        let current = root.path().join("current");
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(current.join("gloof-core.exe"), b"").unwrap();
        let refused =
            verify_release(&current, &["gloof-core.exe", "gloof-rescue.exe"], None).unwrap_err();
        assert!(
            refused
                .iter()
                .any(|line| line.starts_with("gloof-rescue.exe: missing"))
        );
    }

    /// Run with `LOOF_SIGNED_SAMPLE=<path of a gloof PE signed by the publisher>`.
    #[test]
    #[ignore = "needs a signed gloof PE"]
    fn a_signed_release_names_its_publisher() {
        let sample = std::env::var_os("LOOF_SIGNED_SAMPLE").expect("LOOF_SIGNED_SAMPLE");
        assert_eq!(
            signature(Path::new(&sample)),
            Signature::Valid {
                publisher: "Yann Mithieux".into()
            }
        );
    }
}
