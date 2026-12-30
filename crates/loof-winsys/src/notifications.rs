//! Native notifications — `UserNotificationListener` (WinRT).
//!
//! **Safe API**: the `unsafe`/WinRT stays encapsulated, the public surface only exposes domain data
//! ([`NotifInfo`], [`AccessKind`]) and actions. Feasibility proven (access granted
//! outside a package, readable feed).
//!
//! **Threading**: WinRT requires an initialized COM apartment on the calling thread
//! (`CoInitializeEx`, like the systray/dock); the caller takes care of it.
//!
//! **No `NotificationChanged` event**: on a desktop thread (MTA with no dispatcher or message
//! pump), this WinRT event does not fire reliably. The caller instead **polls** [`active_ids`]
//! (cheap: ids only, no text extraction) and only calls [`list`] (full) again when the set has
//! changed.

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::core::{Error, HRESULT, Result};

/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`. Windows can retain a toast in the collection returned by
/// `GetNotificationsAsync` after its backing element has already disappeared. Removal is idempotent:
/// that race must not turn an already-absent notification into a user-visible failure.
const ELEMENT_NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);

fn is_element_not_found(error: &Error) -> bool {
    error.code() == ELEMENT_NOT_FOUND
}

/// Access status of the listener (derived from `RequestAccessAsync`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    /// Access granted — the feed is real.
    Granted,
    /// Access denied (privacy setting turned off) — no feed.
    Denied,
    /// Neither granted nor denied (undetermined).
    Unspecified,
}

/// An active notification, as plain data (no WinRT type crosses the boundary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifInfo {
    /// Instance identity (`UserNotification.Id`) — target of [`dismiss`].
    pub id: u32,
    /// **Stable** key of the source app (lowercase AUMID) — to be aligned with the dock/systray key
    /// for the per-app badge. Empty if unknown.
    pub app_key: String,
    /// Original AUMID (case preserved), usable by `shell:AppsFolder` to open the source.
    pub launch_aumid: String,
    /// Readable name of the source app.
    pub app_name: String,
    /// Title (1st line of the toast's text).
    pub title: String,
    /// Body (following lines, joined by `\n`).
    pub body: String,
}

fn listener() -> Result<UserNotificationListener> {
    UserNotificationListener::Current()
}

/// Requests access to the notification feed (blocking). Never panics — a failure = `Unspecified`.
pub fn request_access() -> AccessKind {
    match listener().and_then(|l| l.RequestAccessAsync()?.join()) {
        Ok(UserNotificationListenerAccessStatus::Allowed) => AccessKind::Granted,
        Ok(UserNotificationListenerAccessStatus::Denied) => AccessKind::Denied,
        _ => AccessKind::Unspecified,
    }
}

/// Ids of the active toast notifications — **cheap** (no text/app extraction), for change detection
/// by polling. Best-effort: error → empty.
pub fn active_ids() -> Vec<u32> {
    (|| -> Result<Vec<u32>> {
        let l = listener()?;
        let notes = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
        let mut ids = Vec::with_capacity(notes.Size()? as usize);
        for i in 0..notes.Size()? {
            ids.push(notes.GetAt(i)?.Id().unwrap_or(0));
        }
        Ok(ids)
    })()
    .unwrap_or_default()
}

/// Lists the active toast notifications. Best-effort: any error → empty list (never a panic).
pub fn list() -> Vec<NotifInfo> {
    list_inner().unwrap_or_default()
}

fn list_inner() -> Result<Vec<NotifInfo>> {
    let l = listener()?;
    let notes = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    let mut out = Vec::with_capacity(notes.Size()? as usize);
    for i in 0..notes.Size()? {
        let stale_candidate = notes.GetAt(i)?;
        let Ok(id) = stale_candidate.Id() else {
            continue;
        };
        // Re-resolve by id before publishing. On some Windows builds the async collection retains
        // an entry whose backing element is already gone; such a row could never be dismissed.
        let Ok(current) = l.GetNotification(id) else {
            continue;
        };
        out.push(to_info(&current));
    }
    Ok(out)
}

/// The active toast `id`, read alone: one RPC to the WPN service, where [`list`] costs one per
/// notification (seconds for a full center). `None` when it is gone, or on any error.
pub fn get(id: u32) -> Option<NotifInfo> {
    let notification = listener().and_then(|l| l.GetNotification(id)).ok()?;
    Some(to_info(&notification))
}

/// Dismisses a notification (removes it from the system center).
pub fn dismiss(id: u32) -> Result<()> {
    match listener()?.RemoveNotification(id) {
        Ok(()) => Ok(()),
        Err(error) if is_element_not_found(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Rejects every notification currently present in the Windows notification center.
pub fn clear() -> Result<()> {
    let listener = listener()?;
    match listener.ClearNotifications() {
        Ok(()) => Ok(()),
        Err(error) if is_element_not_found(&error) => clear_individually(&listener),
        Err(error) => Err(error),
    }
}

/// `ClearNotifications` can abort the whole operation when one stale element is present. Retry the
/// snapshot item by item and ignore only the same idempotent race; any other native failure remains
/// observable by the caller.
fn clear_individually(listener: &UserNotificationListener) -> Result<()> {
    let notes = listener
        .GetNotificationsAsync(NotificationKinds::Toast)?
        .join()?;
    let mut first_failure = None;
    for i in 0..notes.Size()? {
        let note = notes.GetAt(i)?;
        let Ok(id) = note.Id() else {
            continue;
        };
        if let Err(error) = listener.RemoveNotification(id)
            && !is_element_not_found(&error)
            && first_failure.is_none()
        {
            first_failure = Some(error);
        }
    }
    match first_failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Converts a WinRT `UserNotification` into plain data. Each field is best-effort.
fn to_info(n: &UserNotification) -> NotifInfo {
    let id = n.Id().unwrap_or(0);
    let (app_key, app_name, launch_aumid) = app_of(n);
    let (title, body) = texts_of(n);
    NotifInfo {
        id,
        app_key,
        launch_aumid,
        app_name,
        title,
        body,
    }
}

/// `(stable key, readable name)` of the source app. Key = lowercase AUMID (best-effort).
fn app_of(n: &UserNotification) -> (String, String, String) {
    let Ok(info) = n.AppInfo() else {
        return (String::new(), String::new(), String::new());
    };
    let aumid = info
        .AppUserModelId()
        .map(|h| h.to_string())
        .unwrap_or_default();
    let key = aumid.to_lowercase();
    let name = info
        .DisplayInfo()
        .and_then(|d| d.DisplayName())
        .map(|h| h.to_string())
        .unwrap_or_default();
    (key, name, aumid)
}

/// `(title, body)` extracted from the toast's text elements. Empty if the binding is missing.
fn texts_of(n: &UserNotification) -> (String, String) {
    let lines = (|| -> Result<Vec<String>> {
        let binding = n
            .Notification()?
            .Visual()?
            .GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
        let texts = binding.GetTextElements()?;
        let mut lines = Vec::with_capacity(texts.Size()? as usize);
        for i in 0..texts.Size()? {
            lines.push(texts.GetAt(i)?.Text()?.to_string());
        }
        Ok(lines)
    })()
    .unwrap_or_default();
    let title = lines.first().cloned().unwrap_or_default();
    let body = lines.get(1..).map(|r| r.join("\n")).unwrap_or_default();
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_not_found_is_the_only_idempotent_removal_error() {
        assert!(is_element_not_found(&Error::from_hresult(
            ELEMENT_NOT_FOUND
        )));
        assert!(!is_element_not_found(&Error::from_hresult(HRESULT(
            0x8000_4005_u32 as i32
        ))));
    }
}
