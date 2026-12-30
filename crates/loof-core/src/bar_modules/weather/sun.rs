//! Sunrise and sunset, computed locally from the place and the date (the sunrise equation, to
//! within a minute or two): no second request, and nothing to ask of a service for what the
//! calendar and the place already say.

use super::zone::days_from_civil;

/// Days from 1970-01-01 to 2000-01-01, the epoch of the equation.
const DAYS_TO_J2000: i64 = 10_957;
/// The Julian date of 1970-01-01 00:00 UTC.
const JULIAN_OF_UNIX_EPOCH: f64 = 2_440_587.5;
/// The sun's centre is on the horizon at sunrise when its upper limb shows: 0.833° of refraction
/// and radius below the geometric horizon.
const HORIZON: f64 = -0.833;

/// The instants (seconds since 1970, UTC) of sunrise and sunset on the solar day of the civil date
/// `(year, month, day)` at `latitude` and `longitude` (degrees, east positive). `None` in a polar
/// day or night, when the sun does not rise or does not set.
pub(super) fn sunrise_sunset(
    date: (i32, u32, u32),
    latitude: f64,
    longitude: f64,
) -> Option<(i64, i64)> {
    let n = (days_from_civil(date.0, date.1, date.2) - DAYS_TO_J2000) as f64;
    // The mean solar time of the place's noon, then the sun's position at it.
    let mean_noon = n - longitude / 360.;
    let anomaly = (357.5291 + 0.985_600_28 * mean_noon)
        .rem_euclid(360.)
        .to_radians();
    let centre =
        1.9148 * anomaly.sin() + 0.02 * (2. * anomaly).sin() + 0.0003 * (3. * anomaly).sin();
    let ecliptic_longitude = (anomaly.to_degrees() + centre + 180. + 102.9372)
        .rem_euclid(360.)
        .to_radians();
    let transit =
        2_451_545. + mean_noon + 0.0053 * anomaly.sin() - 0.0069 * (2. * ecliptic_longitude).sin();
    let declination = (ecliptic_longitude.sin() * 23.4397_f64.to_radians().sin()).asin();
    let latitude = latitude.to_radians();
    let hour_angle_cos = (HORIZON.to_radians().sin() - latitude.sin() * declination.sin())
        / (latitude.cos() * declination.cos());
    if !(-1. ..=1.).contains(&hour_angle_cos) {
        return None;
    }
    let half_day = hour_angle_cos.acos().to_degrees() / 360.;
    let epoch = |julian: f64| ((julian - JULIAN_OF_UNIX_EPOCH) * 86_400.).round() as i64;
    Some((epoch(transit - half_day), epoch(transit + half_day)))
}

#[cfg(test)]
mod tests {
    use super::super::zone::{epoch_of, utc};
    use super::*;

    /// Minutes between two instants.
    fn minutes(from: i64, to: i64) -> i64 {
        (to - from) / 60
    }

    #[test]
    fn at_the_equator_at_an_equinox_the_sun_is_up_about_twelve_hours_from_six() {
        let (rise, set) = sunrise_sunset((2024, 3, 20), 0., 0.).unwrap();
        let rise_clock = utc(rise);
        assert_eq!(rise_clock.hour, 6, "{rise_clock:?}");
        assert!(rise_clock.minute <= 15 || rise_clock.minute >= 50);
        let length = minutes(rise, set);
        assert!((715..=735).contains(&length), "{length}");
    }

    #[test]
    fn lyon_has_long_summer_days_and_short_winter_ones() {
        let (lat, lon) = (45.764, 4.8357);
        let (rise, set) = sunrise_sunset((2024, 6, 21), lat, lon).unwrap();
        let summer = minutes(rise, set);
        assert!((935..=950).contains(&summer), "summer {summer}");
        // Sunrise on the longest day is around 03:30 UTC (05:30 in Lyon), sunset around 19:30 UTC.
        assert!((3..=4).contains(&utc(rise).hour), "{:?}", utc(rise));
        assert!((19..=20).contains(&utc(set).hour), "{:?}", utc(set));
        let (rise, set) = sunrise_sunset((2024, 12, 21), lat, lon).unwrap();
        let winter = minutes(rise, set);
        assert!((515..=535).contains(&winter), "winter {winter}");
        // Sunrise is on the same UTC day as the date asked for.
        assert_eq!(utc(rise).date(), (2024, 12, 21));
    }

    #[test]
    fn a_place_east_of_greenwich_has_its_noon_earlier_in_utc() {
        let (rise_east, _) = sunrise_sunset((2024, 3, 20), 0., 90.).unwrap();
        let (rise_west, _) = sunrise_sunset((2024, 3, 20), 0., -90.).unwrap();
        // 90° of longitude is six hours: the sun rises there six hours earlier in UTC.
        let apart = minutes(rise_east, rise_west) - 24 * 60 / 2;
        assert!(apart.abs() <= 3, "{apart}");
        assert!(rise_east < epoch_of(2024, 3, 20, 3, 0));
    }

    #[test]
    fn near_a_pole_the_sun_may_not_rise_or_not_set() {
        assert_eq!(sunrise_sunset((2024, 12, 21), 80., 0.), None);
        assert_eq!(sunrise_sunset((2024, 6, 21), 80., 0.), None);
        assert!(sunrise_sunset((2024, 3, 20), 80., 0.).is_some());
    }
}
