//! Windows' Share panel for one file: `Email` of Home's crash banner hands the saved report to
//! the panel, already attached, with the text of the message; the user picks Outlook (or any app that
//! takes a file) and the draft arrives with the zip in it. A `mailto:` link cannot carry a file.
//!
//! The panel cannot fill the recipient: the text names it. One request at a time: the handler of the
//! previous one is removed before the next is added.

use std::cell::RefCell;
use std::path::Path;

use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::core::{HSTRING, Interface, factory};
use windows_collections::IIterable;

/// What the panel shares.
pub(crate) struct Shared<'a> {
    /// The title of the panel, and the subject an email app takes.
    pub title: &'a str,
    /// The line under the title in the panel.
    pub description: &'a str,
    /// The text of the message.
    pub text: &'a str,
    /// The file attached.
    pub file: &'a Path,
}

thread_local! {
    /// The manager of the window and the token of the handler of the last request.
    static PREVIOUS: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
}

/// Opens the Share panel of `hwnd` (this process's window) with `shared`. On the window's thread.
pub(crate) fn share_file(hwnd: isize, shared: &Shared<'_>) -> windows::core::Result<()> {
    let path = HSTRING::from(shared.file.as_os_str());
    // Asked now, so that a file that cannot be shared fails here, before the panel opens.
    StorageFile::GetFileFromPathAsync(&path)?.join()?;
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let window = HWND(hwnd as _);
    // SAFETY: the HWND is this process's own top-level window, alive while it shows the panel.
    let manager: DataTransferManager = unsafe { interop.GetForWindow(window)? };
    let (title, description, text) = (
        HSTRING::from(shared.title),
        HSTRING::from(shared.description),
        HSTRING::from(shared.text),
    );
    let handler =
        TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            let data = args.Request()?.Data()?;
            let properties = data.Properties()?;
            properties.SetTitle(&title)?;
            properties.SetDescription(&description)?;
            data.SetText(&text)?;
            // Asked again here: neither the file nor the list may cross threads, the path may.
            let file = StorageFile::GetFileFromPathAsync(&path)?.join()?;
            let items: IIterable<IStorageItem> =
                IIterable::from(vec![Some(file.cast::<IStorageItem>()?)]);
            data.SetStorageItemsReadOnly(&items)?;
            Ok(())
        });
    PREVIOUS.with_borrow_mut(|previous| {
        if let Some((manager, token)) = previous.take() {
            let _ = manager.RemoveDataRequested(token);
        }
    });
    let token = manager.DataRequested(&handler)?;
    PREVIOUS.with_borrow_mut(|previous| *previous = Some((manager, token)));
    // SAFETY: the same window; the panel shows over it.
    unsafe { interop.ShowShareUIForWindow(window) }
}
