//! A Windows toast of gloof's own: the end of a timer, a Pomodoro stretch or an alarm of the Date &
//! time Module. It goes through the system notification center, so the Bar's notifications
//! Module lists it like any other and the person's Focus assist rules apply to it.
//!
//! An unpackaged program needs an identity to show a toast under: [`AUMID`], registered for the
//! current user with a display name, which is what Windows lists the notifications under. The
//! sound is the toast's own (a system sound event), so there is nothing to play and nothing to stop.
//!
//! A toast may carry buttons ([`document_with_actions`]). `Review` opens a program through a protocol
//! registered for the current user ([`register_protocol`]): the activation works from the notification
//! center too, with the process that showed the toast long gone.
//!
//! **Safe API**: the WinRT stays here. The caller has initialized COM on its thread.

use std::path::Path;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

/// The identity gloof's own toasts are shown under.
pub const AUMID: &str = "gloof.clock";

/// What Windows lists them as.
const DISPLAY_NAME: &str = "gloof";

/// The Windows sound event of a reminder.
const SOUND: &str = "ms-winsoundevent:Notification.Reminder";

/// The XML of a toast: a title, a line, and the system reminder sound unless `sound` is false.
pub fn document(title: &str, body: &str, sound: bool) -> String {
    let audio = if sound {
        format!(r#"<audio src="{SOUND}"/>"#)
    } else {
        r#"<audio silent="true"/>"#.to_owned()
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}</toast>"#,
        escape(title),
        escape(body)
    )
}

/// A button of a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastAction<'a> {
    /// Activates the protocol `uri` (`<scheme>:<anything>`); the handler registered for the scheme
    /// runs, whether the process that showed the toast is alive or not.
    Protocol { label: &'a str, uri: &'a str },
    /// Closes the toast and does nothing else.
    Dismiss { label: &'a str },
}

/// The XML of a toast with buttons, from left to right. `launch`, when given, is the protocol URI a
/// click on the body of the toast activates, like a [`ToastAction::Protocol`]; without it the body
/// does nothing when clicked.
pub fn document_with_actions(
    title: &str,
    body: &str,
    launch: Option<&str>,
    actions: &[ToastAction<'_>],
    sound: bool,
) -> String {
    let audio = if sound {
        format!(r#"<audio src="{SOUND}"/>"#)
    } else {
        r#"<audio silent="true"/>"#.to_owned()
    };
    let buttons: String = actions
        .iter()
        .map(|action| match action {
            ToastAction::Protocol { label, uri } => format!(
                r#"<action content="{}" activationType="protocol" arguments="{}"/>"#,
                escape(label),
                escape(uri)
            ),
            ToastAction::Dismiss { label } => format!(
                r#"<action content="{}" activationType="system" arguments="dismiss"/>"#,
                escape(label)
            ),
        })
        .collect();
    let opening = launch.map_or_else(
        || "<toast>".to_owned(),
        |uri| {
            format!(
                r#"<toast launch="{}" activationType="protocol">"#,
                escape(uri)
            )
        },
    );
    format!(
        r#"{opening}<visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><actions>{buttons}</actions>{audio}</toast>"#,
        escape(title),
        escape(body)
    )
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Registers [`AUMID`] for the current user, so that Windows shows a toast under it. Idempotent.
fn register() -> Result<()> {
    let mut key = HKEY::default();
    // SAFETY: a key under HKCU, closed below; the value is a NUL-terminated UTF-16 string.
    unsafe {
        let created = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\AppUserModelId\\gloof.clock"),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if created != ERROR_SUCCESS {
            return Err(Error::from(created.to_hresult()));
        }
        let name: Vec<u8> = DISPLAY_NAME
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let written = RegSetValueExW(key, w!("DisplayName"), None, REG_SZ, Some(&name));
        let _ = RegCloseKey(key);
        if written != ERROR_SUCCESS {
            return Err(Error::from(written.to_hresult()));
        }
    }
    Ok(())
}

/// Writes a string value under `HKCU\<subkey>` (`name` `None`: the default value), creating the key.
fn set_user_string(subkey: &str, name: Option<&str>, value: &str) -> Result<()> {
    let subkey = HSTRING::from(subkey);
    let name = name.map(HSTRING::from);
    let data: Vec<u8> = value
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut key = HKEY::default();
    // SAFETY: a key under HKCU, closed below; the value is a NUL-terminated UTF-16 string, and the
    // name (when given) a NUL-terminated `HSTRING` that outlives the call.
    unsafe {
        let created = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &subkey,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if created != ERROR_SUCCESS {
            return Err(Error::from(created.to_hresult()));
        }
        let written = RegSetValueExW(
            key,
            name.as_ref()
                .map_or_else(PCWSTR::null, |name| PCWSTR(name.as_ptr())),
            None,
            REG_SZ,
            Some(&data),
        );
        let _ = RegCloseKey(key);
        if written != ERROR_SUCCESS {
            return Err(Error::from(written.to_hresult()));
        }
    }
    Ok(())
}

/// The command a protocol runs: the program and its fixed arguments. The `%1` Windows would append
/// is left out on purpose, so that nothing the activation carries reaches the program.
pub fn protocol_command(program: &Path, arguments: &str) -> String {
    format!("\"{}\" {arguments}", program.display())
}

/// Registers the protocol `scheme` for the current user, so that activating `<scheme>:...` runs
/// `command` (see [`protocol_command`]). Idempotent: the registration follows the program if it
/// moved.
pub fn register_protocol(scheme: &str, display_name: &str, command: &str) -> Result<()> {
    let root = format!("Software\\Classes\\{scheme}");
    set_user_string(&root, None, &format!("URL:{display_name}"))?;
    set_user_string(&root, Some("URL Protocol"), "")?;
    set_user_string(&format!("{root}\\shell\\open\\command"), None, command)
}

/// Shows a toast with buttons. `launch` is what a click on its body activates (see
/// [`document_with_actions`]). `protocol`, when given, is `(scheme, display name, command)`
/// registered just before, for a button or a body that activates it. Windows may still hold the
/// toast back, like [`show`]. The toast is silent.
pub fn show_with_actions(
    title: &str,
    body: &str,
    launch: Option<&str>,
    actions: &[ToastAction<'_>],
    protocol: Option<(&str, &str, &str)>,
) -> Result<()> {
    register()?;
    if let Some((scheme, display_name, command)) = protocol {
        register_protocol(scheme, display_name, command)?;
    }
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(document_with_actions(
        title, body, launch, actions, false,
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
}

/// Shows a toast. Windows may still hold it back (Focus assist, notifications off for gloof): that
/// is the person's setting, not an error.
pub fn show(title: &str, body: &str, sound: bool) -> Result<()> {
    register()?;
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(document(title, body, sound)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_carries_both_lines_and_the_system_sound() {
        let xml = document("Timer ended", "25 min", true);
        assert!(xml.contains("<text>Timer ended</text><text>25 min</text>"));
        assert!(xml.contains(r#"<audio src="ms-winsoundevent:Notification.Reminder"/>"#));
        assert!(!xml.contains("silent"));
    }

    #[test]
    fn without_a_sound_the_toast_is_silent() {
        let xml = document("Alarm", "07:30", false);
        assert!(xml.contains(r#"<audio silent="true"/>"#));
        assert!(!xml.contains("winsoundevent"));
    }

    #[test]
    fn what_is_typed_cannot_break_the_markup() {
        let xml = document(r#"<b>"x" & 'y'"#, "a\nb", true);
        assert!(xml.contains("&lt;b&gt;&quot;x&quot; &amp; &apos;y&apos;"));
        assert!(xml.contains("<text>a b</text>"));
        assert_eq!(xml.matches("<text>").count(), 2);
    }

    fn review_and_dismiss() -> [ToastAction<'static>; 2] {
        [
            ToastAction::Protocol {
                label: "Review",
                uri: "gloof-settings:updates",
            },
            ToastAction::Dismiss { label: "Dismiss" },
        ]
    }

    #[test]
    fn the_buttons_come_in_order_with_their_activation() {
        let xml = document_with_actions(
            "Theme updates",
            "Daylight has a new version.",
            None,
            &review_and_dismiss(),
            false,
        );
        assert!(xml.starts_with("<toast><visual>"));
        assert!(xml.contains(
            r#"<actions><action content="Review" activationType="protocol" arguments="gloof-settings:updates"/><action content="Dismiss" activationType="system" arguments="dismiss"/></actions>"#
        ));
        assert!(xml.contains(r#"<audio silent="true"/>"#));
    }

    #[test]
    fn a_click_on_the_body_activates_the_launch_protocol() {
        let xml = document_with_actions(
            "Theme updates",
            "Daylight has a new version.",
            Some("gloof-settings:updates"),
            &review_and_dismiss(),
            false,
        );
        assert!(xml.starts_with(
            r#"<toast launch="gloof-settings:updates" activationType="protocol"><visual>"#
        ));
    }

    #[test]
    fn what_is_typed_in_a_button_cannot_break_the_markup() {
        let xml = document_with_actions(
            "t",
            "b",
            Some(r#"a:"b"&c"#),
            &[ToastAction::Protocol {
                label: r#""x" <y>"#,
                uri: "a:b&c",
            }],
            false,
        );
        assert!(xml.contains(r#"content="&quot;x&quot; &lt;y&gt;""#));
        assert!(xml.contains(r#"arguments="a:b&amp;c""#));
        assert!(xml.contains(r#"launch="a:&quot;b&quot;&amp;c""#));
        XmlDocument::new()
            .expect("XmlDocument")
            .LoadXml(&HSTRING::from(xml))
            .expect("the toast XML parses");
    }

    #[test]
    fn the_document_with_buttons_is_well_formed_for_windows() {
        // Parsing is local: no toast is shown, nothing is registered.
        let xml = XmlDocument::new().expect("XmlDocument");
        xml.LoadXml(&HSTRING::from(document_with_actions(
            "Theme updates",
            "4 of your Themes have a new version. Nothing changes until you choose.",
            Some("gloof-settings:updates"),
            &review_and_dismiss(),
            true,
        )))
        .expect("the toast XML parses");
    }

    #[test]
    fn a_protocol_command_runs_the_program_with_fixed_arguments_only() {
        let command = protocol_command(
            Path::new(r"C:\Apps\gloof\gloof-settings.exe"),
            "--route=updates",
        );
        assert_eq!(
            command,
            r#""C:\Apps\gloof\gloof-settings.exe" --route=updates"#
        );
        assert!(!command.contains("%1"));
    }

    #[test]
    fn the_document_is_well_formed_for_windows() {
        // Parsing is local: no toast is shown, nothing is registered.
        let xml = XmlDocument::new().expect("XmlDocument");
        xml.LoadXml(&HSTRING::from(document(
            "Focus time",
            "Round 2 of 4 · 25 min",
            true,
        )))
        .expect("the toast XML parses");
    }
}
