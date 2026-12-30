//! The Windows build of this PC, from the kernel (`RtlGetVersion`, which does not depend on the
//! application manifest).
//!
//! gloof targets Windows 11 and is tested there only. Windows 10 is not tested and not refused
//! either: the owner decided on 2026-10-24 that whoever tries it there does so at their own
//! risk, so neither the core nor the updater checks the version.

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// The build number of this Windows, from the kernel.
pub fn windows_build() -> Option<u32> {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `version` is a valid, sized OSVERSIONINFOW for the duration of the call.
    let status = unsafe { RtlGetVersion(&mut version) };
    (status.0 >= 0).then_some(version.dwBuildNumber)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_reports_a_build() {
        assert!(windows_build().is_some_and(|build| build > 0));
    }
}
