//! The panel of a laptop through WMI (`root\wmi`): its level (`WmiMonitorBrightness`), the change
//! of it (`WmiSetBrightness` of `WmiMonitorBrightnessMethods`) and the event that says it changed
//! (`WmiMonitorBrightnessEvent`). A desktop computer has none of these classes: every call then
//! fails, and the Module sees no panel.
//!
//! The calls need a COM apartment on the calling thread. They are plain COM calls on a connection
//! that lasts as long as the call: a level is read or written rarely, an open connection would
//! keep the WMI service busy for nothing.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices,
    WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
    WbemLocator,
};
use windows::core::{BSTR, HRESULT, PCWSTR, w};

/// `WBEM_S_TIMEDOUT`: `Next` waited as long as it was told and nothing came.
const TIMED_OUT: i32 = 0x0004_0004;

/// WMI answers a caller that says who it is and lets WMI act for it. A macro, because the blanket
/// must be set on the very proxy that is called, whatever its interface.
macro_rules! blanket {
    ($proxy:expr) => {
        // SAFETY: the proxy is a live interface.
        unsafe {
            CoSetProxyBlanket(
                $proxy,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
        }
        .map_err(error("security"))
    };
}

fn error(what: &str) -> impl FnOnce(windows::core::Error) -> String + '_ {
    move |error| format!("brightness: WMI {what}: {error}")
}

fn connect() -> Result<IWbemServices, String> {
    // SAFETY: plain COM calls on interfaces created here.
    let services = unsafe {
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(error("locator"))?;
        locator
            .ConnectServer(
                &BSTR::from(r"ROOT\WMI"),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None::<&IWbemContext>,
            )
            .map_err(error("connection"))?
    };
    blanket!(&services)?;
    Ok(services)
}

fn query(services: &IWbemServices, wql: &str) -> Result<IEnumWbemClassObject, String> {
    // SAFETY: a semisynchronous query on a live connection.
    let rows = unsafe {
        services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(wql),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None::<&IWbemContext>,
        )
    }
    .map_err(error("query"))?;
    blanket!(&rows)?;
    Ok(rows)
}

/// The next object of a query, `None` at the end.
fn next(rows: &IEnumWbemClassObject) -> Result<Option<IWbemClassObject>, String> {
    let mut object = [None];
    let mut returned = 0;
    // SAFETY: one slot, and a count to say how many were filled.
    unsafe { rows.Next(WBEM_INFINITE, &mut object, &mut returned) }
        .ok()
        .map_err(error("read"))?;
    Ok(if returned == 0 {
        None
    } else {
        object[0].take()
    })
}

fn text(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    let mut value = VARIANT::default();
    // SAFETY: a property of a live object, read into a variant this function clears.
    unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
    BSTR::try_from(&value).ok().map(|text| text.to_string())
}

fn number(object: &IWbemClassObject, name: PCWSTR) -> Option<i32> {
    let mut value = VARIANT::default();
    // SAFETY: as `text`.
    unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
    i32::try_from(&value).ok()
}

fn flag(object: &IWbemClassObject, name: PCWSTR) -> Option<bool> {
    let mut value = VARIANT::default();
    // SAFETY: as `text`.
    unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
    bool::try_from(&value).ok()
}

/// The active panels of this computer and their level in percent: `(InstanceName, level)`.
/// `Err` on a computer without the class (a desktop), or when WMI does not answer.
pub(super) fn panels() -> Result<Vec<(String, u8)>, String> {
    let services = connect()?;
    let rows = query(
        &services,
        "SELECT InstanceName, CurrentBrightness, Active FROM WmiMonitorBrightness",
    )?;
    let mut panels = Vec::new();
    while let Some(object) = next(&rows)? {
        if flag(&object, w!("Active")) == Some(false) {
            continue;
        }
        if let (Some(instance), Some(level)) = (
            text(&object, w!("InstanceName")),
            number(&object, w!("CurrentBrightness")),
        ) {
            panels.push((instance, level.clamp(0, 100) as u8));
        }
    }
    Ok(panels)
}

/// Sets the level of the panel `instance` (`WmiSetBrightness`, no timeout: at once).
pub(super) fn set_level(instance: &str, percent: u8) -> Result<(), String> {
    let services = connect()?;
    let rows = query(
        &services,
        "SELECT InstanceName, Active FROM WmiMonitorBrightnessMethods",
    )?;
    let mut path = None;
    while let Some(object) = next(&rows)? {
        if text(&object, w!("InstanceName")).as_deref() == Some(instance) {
            path = text(&object, w!("__PATH"));
            break;
        }
    }
    let path = path.ok_or_else(|| "brightness: WMI has no method for this panel".to_owned())?;
    // SAFETY: the parameters are built from the signature of the method, then handed to it.
    unsafe {
        let mut class = None;
        services
            .GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                Some(&mut class),
                None,
            )
            .map_err(error("class"))?;
        let class = class.ok_or_else(|| "brightness: WMI has no such class".to_owned())?;
        let mut signature = None;
        class
            .GetMethod(
                w!("WmiSetBrightness"),
                0,
                &mut signature,
                std::ptr::null_mut(),
            )
            .map_err(error("method"))?;
        let signature = signature.ok_or_else(|| "brightness: WMI has no such method".to_owned())?;
        let parameters = signature.SpawnInstance(0).map_err(error("parameters"))?;
        // `Timeout` is a uint32 (a variant of 4 bytes), `Brightness` a uint8.
        parameters
            .Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)
            .map_err(error("timeout"))?;
        parameters
            .Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)
            .map_err(error("level"))?;
        services
            .ExecMethod(
                &BSTR::from(path),
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                &parameters,
                None,
                None,
            )
            .map_err(error("set"))
    }
}

/// What a wait for a change of the panel's level ended with.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wait {
    Changed,
    /// Nothing came in the time given.
    Timeout,
    Failed(String),
}

/// A notification query on `WmiMonitorBrightnessEvent`: WMI answers it when the level of a panel
/// changes, whoever changed it (the keys of the keyboard, the power plan, this Module).
pub(super) struct Events {
    rows: IEnumWbemClassObject,
}

impl Events {
    pub(super) fn open() -> Result<Self, String> {
        let services = connect()?;
        // SAFETY: a semisynchronous notification query on a live connection.
        let rows = unsafe {
            services.ExecNotificationQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None::<&IWbemContext>,
            )
        }
        .map_err(error("event query"))?;
        blanket!(&rows)?;
        Ok(Self { rows })
    }

    /// Waits at most `milliseconds` for an event, which wakes it at once.
    pub(super) fn wait(&self, milliseconds: i32) -> Wait {
        let mut object = [None];
        let mut returned = 0;
        // SAFETY: as `next`.
        let outcome: HRESULT = unsafe { self.rows.Next(milliseconds, &mut object, &mut returned) };
        wait_of(outcome, returned)
    }
}

/// What the answer of `IEnumWbemClassObject::Next` means.
fn wait_of(outcome: HRESULT, returned: u32) -> Wait {
    if outcome.0 == TIMED_OUT {
        Wait::Timeout
    } else if outcome.is_err() {
        Wait::Failed(format!(
            "brightness: WMI event: {}",
            windows::core::Error::from(outcome)
        ))
    } else if returned == 0 {
        Wait::Timeout
    } else {
        Wait::Changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_next_is_a_change_a_silence_or_a_failure() {
        assert_eq!(wait_of(HRESULT(0), 1), Wait::Changed);
        assert_eq!(wait_of(HRESULT(TIMED_OUT), 0), Wait::Timeout);
        // S_FALSE with nothing returned is not an event either.
        assert_eq!(wait_of(HRESULT(1), 0), Wait::Timeout);
        assert!(matches!(
            wait_of(HRESULT(0x8004_1010u32 as i32), 0),
            Wait::Failed(_)
        ));
    }
}
