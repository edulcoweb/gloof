//! Date and time by product blocks, port of `assets/shared/datetime.js`: same tokens, same
//! defaults, same normalization. Localized names (days, months, AM/PM) come from the Windows user
//! locale instead of `Intl`.

use std::time::Duration;

pub const DEFAULT_BLOCKS: [&str; 10] = [
    "day_2",
    "separator_slash",
    "month_2",
    "separator_slash",
    "year_4",
    "space",
    "space",
    "hour_24",
    "separator_colon",
    "minute_2",
];

const TOKENS: [&str; 19] = [
    "weekday_short",
    "weekday_long",
    "day_2",
    "month_2",
    "month_short",
    "month_long",
    "year_2",
    "year_4",
    "hour_24",
    "hour_12",
    "minute_2",
    "second_2",
    "period",
    "space",
    "separator_colon",
    "separator_slash",
    "separator_dash",
    "separator_comma",
    "separator_dot",
];

const MAX_BLOCKS: usize = 32;

fn literal(block: &str) -> Option<&'static str> {
    Some(match block {
        "space" => " ",
        "separator_colon" => ":",
        "separator_slash" => "/",
        "separator_dash" => "-",
        "separator_comma" => ",",
        "separator_dot" => ".",
        _ => return None,
    })
}

fn is_valid(block: &str) -> bool {
    if TOKENS.contains(&block) {
        return true;
    }
    block.strip_prefix("literal:").is_some_and(|text| {
        !text.is_empty() && text.chars().count() <= 32 && !text.chars().any(char::is_control)
    })
}

/// Valid blocks of the `blocks` option, 32 at most; defaults if none is valid.
pub fn normalize(blocks: Option<&serde_json::Value>) -> Vec<String> {
    let valid: Vec<String> = blocks
        .and_then(serde_json::Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|block| is_valid(block))
                .take(MAX_BLOCKS)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if valid.is_empty() {
        DEFAULT_BLOCKS
            .iter()
            .map(|block| (*block).to_owned())
            .collect()
    } else {
        valid
    }
}

/// A local instant and its names in the user's locale.
#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub weekday_short: String,
    pub weekday_long: String,
    pub month_short: String,
    pub month_long: String,
    pub period: String,
}

pub fn format(blocks: &[String], moment: &Moment) -> String {
    blocks
        .iter()
        .map(|block| {
            if let Some(text) = block.strip_prefix("literal:") {
                return text.to_owned();
            }
            if let Some(text) = literal(block) {
                return text.to_owned();
            }
            let hour_12 = match moment.hour % 12 {
                0 => 12,
                hour => hour,
            };
            match block.as_str() {
                "weekday_short" => moment.weekday_short.clone(),
                "weekday_long" => moment.weekday_long.clone(),
                "day_2" => format!("{:02}", moment.day),
                "month_2" => format!("{:02}", moment.month),
                "month_short" => moment.month_short.clone(),
                "month_long" => moment.month_long.clone(),
                "year_2" => format!("{:02}", moment.year % 100),
                "year_4" => moment.year.to_string(),
                "hour_24" => format!("{:02}", moment.hour),
                "hour_12" => format!("{hour_12:02}"),
                "minute_2" => format!("{:02}", moment.minute),
                "second_2" => format!("{:02}", moment.second),
                "period" => moment.period.clone(),
                _ => String::new(),
            }
        })
        .collect()
}

/// The blocks as tokens of a text Module, for the compact form on a side edge of the Dock
/// (`fit_text`): `space` separates groups, the separators may break a line, the rest are
/// values.
pub fn tokens(blocks: &[String], moment: &Moment) -> Vec<crate::fit_text::Token> {
    use crate::fit_text::{Kind, Token};
    blocks
        .iter()
        .map(|block| {
            let kind = match block.as_str() {
                "space" => Kind::Space,
                block if block.starts_with("separator_") => Kind::Separator,
                _ => Kind::Value,
            };
            Token::new(format(std::slice::from_ref(block), moment), kind)
        })
        .collect()
}

/// Refresh: every second if seconds are displayed, otherwise every minute.
pub fn cadence(blocks: &[String]) -> Duration {
    if blocks.iter().any(|block| block == "second_2") {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(60)
    }
}

/// Whether the blocks show the time of day: otherwise the calendar's header does.
pub fn shows_time(blocks: &[String]) -> bool {
    blocks
        .iter()
        .any(|block| matches!(block.as_str(), "hour_24" | "hour_12" | "minute_2"))
}

/// Current local instant, names included, in the Windows user locale.
pub fn now() -> Moment {
    use windows::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx};
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::core::PCWSTR;
    // SAFETY: structure filled in by Windows.
    let time = unsafe { GetLocalTime() };
    let picture = |format: &str, date: bool| {
        let format: Vec<u16> = format.encode_utf16().chain(Some(0)).collect();
        let mut buffer = [0u16; 64];
        // SAFETY: local buffers; default user locale (null pointer).
        let written = unsafe {
            if date {
                GetDateFormatEx(
                    PCWSTR::null(),
                    Default::default(),
                    Some(&time),
                    PCWSTR(format.as_ptr()),
                    Some(&mut buffer),
                    PCWSTR::null(),
                )
            } else {
                GetTimeFormatEx(
                    PCWSTR::null(),
                    Default::default(),
                    Some(&time),
                    PCWSTR(format.as_ptr()),
                    Some(&mut buffer),
                )
            }
        };
        let length = (written.max(1) as usize - 1).min(buffer.len());
        String::from_utf16_lossy(&buffer[..length])
    };
    Moment {
        year: time.wYear,
        month: time.wMonth,
        day: time.wDay,
        hour: time.wHour,
        minute: time.wMinute,
        second: time.wSecond,
        weekday_short: picture("ddd", true),
        weekday_long: picture("dddd", true),
        month_short: picture("MMM", true),
        month_long: picture("MMMM", true),
        period: picture("tt", false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn moment() -> Moment {
        Moment {
            year: 2026,
            month: 9,
            day: 2,
            hour: 15,
            minute: 7,
            second: 5,
            weekday_short: "Wed".into(),
            weekday_long: "Wednesday".into(),
            month_short: "Sep".into(),
            month_long: "September".into(),
            period: "PM".into(),
        }
    }

    #[test]
    fn defaults_match_the_shared_runtime() {
        let blocks = normalize(None);
        assert_eq!(format(&blocks, &moment()), "02/09/2026  15:07");
        assert_eq!(cadence(&blocks), Duration::from_secs(60));
    }

    #[test]
    fn tokens_literals_and_twelve_hour_clock() {
        let blocks = normalize(Some(&json!([
            "hour_12",
            "separator_colon",
            "minute_2",
            "separator_colon",
            "second_2",
            "space",
            "period",
            "literal: — ",
            "year_4",
            "separator_dash",
            "month_2",
            "separator_slash",
            "year_2",
            "separator_dot",
            "weekday_long",
            "month_long"
        ])));
        assert_eq!(
            format(&blocks, &moment()),
            "03:07:05 PM — 2026-09/26.WednesdaySeptember"
        );
        assert_eq!(cadence(&blocks), Duration::from_secs(1));
        assert!(shows_time(&blocks));
        assert!(shows_time(&normalize(None)));
        let tokens = tokens(&normalize(None), &moment());
        let kinds: Vec<_> = tokens.iter().map(|token| token.kind).collect();
        {
            use crate::fit_text::Kind::{Separator as P, Space as S, Value as V};
            assert_eq!(kinds, [V, P, V, P, V, S, S, V, P, V]);
        }
        assert_eq!(
            tokens
                .iter()
                .map(|token| token.text.as_str())
                .collect::<String>(),
            "02/09/2026  15:07"
        );
        assert!(!shows_time(&normalize(Some(&json!([
            "weekday_short",
            "day_2"
        ])))));
        let midnight = Moment {
            hour: 0,
            ..moment()
        };
        assert_eq!(
            format(&normalize(Some(&json!(["hour_12"]))), &midnight),
            "12"
        );
    }

    #[test]
    fn invalid_blocks_are_dropped_and_empty_falls_back() {
        assert_eq!(
            normalize(Some(&json!([
                "nope",
                3,
                "literal:",
                "literal:\u{7}",
                "day_2"
            ]))),
            ["day_2"]
        );
        assert_eq!(
            normalize(Some(&json!(["nope"]))).len(),
            DEFAULT_BLOCKS.len()
        );
        assert_eq!(normalize(Some(&json!("day_2"))).len(), DEFAULT_BLOCKS.len());
        let long: Vec<&str> = std::iter::repeat_n("space", 40).collect();
        assert_eq!(normalize(Some(&json!(long))).len(), MAX_BLOCKS);
        assert!(!is_valid(&format!("literal:{}", "x".repeat(33))));
    }
}
