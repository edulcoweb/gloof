//! The spike: reads this machine's screens once and prints them
//! (`cargo test -p loof-core --bin gloof-core brightness_spike -- --ignored --nocapture`). It only
//! reads: it never sets a brightness, over WMI or over DDC/CI.

use windows::Win32::System::Com::COINIT_MULTITHREADED;

use super::model::percent_of;
use super::{screens, wmi};
use crate::service_supervisor::ComApartment;

#[test]
#[ignore = "reads the screens of this machine, WMI and DDC/CI"]
fn brightness_spike() {
    let _apartment = ComApartment::initialize(COINIT_MULTITHREADED).expect("apartment");
    println!("--- screens (EnumDisplayMonitors + EDID)");
    for screen in screens::screens() {
        println!("{screen:?}");
    }
    println!("--- WMI ROOT-WMI WmiMonitorBrightness");
    match wmi::panels() {
        Ok(panels) => println!("panels: {panels:?}"),
        Err(error) => println!("no panel: {error}"),
    }
    println!("--- WMI event query WmiMonitorBrightnessEvent, 300 ms");
    match wmi::Events::open() {
        Ok(events) => println!("opened; wait: {:?}", events.wait(300)),
        Err(error) => println!("not opened: {error}"),
    }
    println!("--- DDC/CI (dxva2), read only");
    for (device, _) in screens::layout() {
        let started = std::time::Instant::now();
        match screens::read_range(&device) {
            Ok((min, current, max)) => println!(
                "{device}: min {min} current {current} max {max} = {:?} % in {:?}",
                percent_of(min, current, max),
                started.elapsed()
            ),
            Err(error) => println!("{device}: {error} (in {:?})", started.elapsed()),
        }
    }
}
