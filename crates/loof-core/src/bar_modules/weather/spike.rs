//! The spike: asks MET Norway's Locationforecast once for Lyon and prints what the Module
//! makes of the answer (`cargo test -p loof-core --bin gloof-core weather_spike -- --ignored
//! --nocapture`). One request, with the User-Agent of gloof, to api.met.no only.

use super::http::{Fetcher, Service, http_date, user_agent};
use super::model;
use super::zone::{Windows, Zone};

#[test]
#[ignore = "calls api.met.no once"]
fn weather_spike() {
    let place = (45.7640, 4.8357);
    println!("User-Agent: {}", user_agent());
    let reply = Service::new()
        .get(place, None)
        .expect("the service answers");
    println!(
        "status {} bytes {} expires {:?} last-modified {:?}",
        reply.status,
        reply.body.len(),
        reply.expires,
        reply.last_modified
    );
    println!("expires parses: {:?}", reply.expires.is_some());
    assert_eq!(reply.status, 200);
    let forecast = model::parse(&reply.body).expect("a forecast");
    println!(
        "{} instants, first {:?}",
        forecast.entries.len(),
        forecast.entries.first()
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let status = model::status(&forecast, place, now, now, &Windows);
    println!("{status:#?}");
    let _ = http_date("Thu, 01 Jan 1970 00:00:00 GMT");
    println!("imperial: {}", Windows.imperial());
}
