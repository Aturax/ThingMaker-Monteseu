//! A prompt the provider refused because the account is spent, read for the
//! time it comes back.
//!
//! A refused prompt is the one moment a session is sure to need the reset
//! time, and the one moment the usual readings (Claude's `_claude/rateLimit`,
//! Codex's `account/rateLimits/updated`) may not have arrived: Claude reports
//! its rate-limit state only once a turn has reported usage, and a refused
//! turn reports none. So the error itself is read, in order of trust:
//!
//! 1. **Claude's structured data.** Since adapter 0.9x the error's `data`
//!    carries the SDK's `rateLimit` (`status`, `resetsAt` in Unix seconds,
//!    `rateLimitType`, `utilization`) with the per-window readings nested
//!    under it (`five_hour: {utilization, resetsAt, status}`, …), and a
//!    top-level ISO `resetsAt`. Seen on a spent Max plan, 15 December 2026:
//!
//!    ```text
//!    You've hit your 5-hour limit · resets 5:10pm (Europe/Madrid):
//!    {"poolId":"plan","meterId":"five_hour","resetsAt":"2026-12-15T16:10:00.000Z",
//!     "errorKind":"rate_limit","rateLimit":{"status":"rejected","resetsAt":1797351000,
//!     "rateLimitType":"five_hour",…,{"five_hour":{"utilization":1.07,"resetsAt":1797351000,
//!     "status":"rejected"},"seven_day":{"utilization":0.12,"resetsAt":1797732000,"status":"allowed"}}}}
//!    ```
//!
//! 2. **The words.** Claude's `resets 5:10pm (Europe/Madrid)`, and Codex's
//!    `…or try again at 5:10 PM.`, `try again at Dec 16 at 5:10 PM` or
//!    `try again at Dec 16, 2026 at 5:10 PM` (the formats Codex 0.177 builds
//!    its `UsageLimitReached` message with; its turn error carries no time
//!    of its own, only `codexErrorInfo: usageLimitExceeded`).

use serde_json::Value;

use crate::{
    agents::{
        Provider,
        claude::usage_probe::{days_from_civil, parse_iso8601},
        events::{QuotaSnapshot, QuotaStatus, QuotaWindow},
    },
    transport::jsonrpc::RpcError,
};

/// Whether an error the agent returned says the account is spent.
pub fn is_limit_error(error: &RpcError) -> bool {
    let kind = error.data.as_ref().and_then(|data| data.get("errorKind")).and_then(Value::as_str);
    kind == Some("rate_limit") || crate::agents::claude::quota::looks_like_rate_limit(&error.message)
}

/// The quota a refused prompt reports, when the refusal is the account being
/// spent and it names when it comes back. `None` otherwise: an unknown reset
/// is left unknown rather than guessed.
pub fn quota_from_limit_error(provider: Provider, error: &RpcError, now_unix_ms: u64) -> Option<QuotaSnapshot> {
    if !is_limit_error(error) {
        return None;
    }
    let mut windows = error.data.as_ref().map(windows_from_data).unwrap_or_default();
    if windows.is_empty()
        && let Some(at) = reset_from_text(&error.message, now_unix_ms / 1000)
    {
        windows.push(QuotaWindow { kind: "unknown".into(), used_percent: Some(100.0), window_minutes: None, resets_at: Some(at) });
    }
    if windows.iter().all(|window| window.resets_at.is_none()) {
        return None;
    }
    Some(QuotaSnapshot { provider, status: QuotaStatus::Rejected, windows, plan: None, observed_at_unix_ms: now_unix_ms })
}

/// When the account comes back, in Unix ms, read from the same places as
/// [`quota_from_limit_error`] so the typed refusal and the published quota can
/// never disagree: the latest reset among the windows that are full, else the
/// earliest one named. `None` when the error is not a limit or names no time.
pub fn reset_at_unix_ms(error: &RpcError, now_unix_ms: u64) -> Option<u64> {
    if !is_limit_error(error) {
        return None;
    }
    let windows = error.data.as_ref().map(windows_from_data).unwrap_or_default();
    if windows.is_empty() {
        return reset_from_text(&error.message, now_unix_ms / 1000).and_then(|at| at.checked_mul(1000));
    }
    let named = |full_only: bool| {
        windows.iter().filter(move |window| !full_only || window.used_percent.unwrap_or(0.0) >= 100.0).filter_map(|window| window.resets_at)
    };
    named(true).max().or_else(|| named(false).min()).and_then(|at| at.checked_mul(1000))
}

fn windows_from_data(data: &Value) -> Vec<QuotaWindow> {
    let mut windows: Vec<QuotaWindow> = Vec::new();
    if let Some(limit) = data.get("rateLimit").filter(|value| value.is_object()) {
        let hit = limit.get("rateLimitType").and_then(Value::as_str);
        collect_windows(limit, None, hit, 0, &mut windows);
        // The limit itself, when no nested reading named its window.
        if let Some(at) = seconds(limit.get("resetsAt"))
            && !windows.iter().any(|window| Some(window.kind.as_str()) == hit)
        {
            let rejected = limit.get("status").and_then(Value::as_str) == Some("rejected");
            windows.push(window(hit.unwrap_or("unknown"), at, rejected, limit.get("utilization")));
        }
    }
    if windows.is_empty()
        && let Some(at) = seconds(data.get("resetsAt"))
    {
        let kind = data.get("meterId").and_then(Value::as_str).unwrap_or("unknown");
        windows.push(window(kind, at, true, None));
    }
    windows
}

/// Every nested object with a `resetsAt`, named by its key: the per-window
/// readings, wherever this adapter version put them.
fn collect_windows(value: &Value, key: Option<&str>, hit: Option<&str>, depth: usize, out: &mut Vec<QuotaWindow>) {
    let Some(object) = value.as_object() else { return };
    if let (Some(key), Some(at)) = (key, seconds(object.get("resetsAt"))) {
        let rejected = object.get("status").and_then(Value::as_str) == Some("rejected") || Some(key) == hit;
        if !out.iter().any(|window| window.kind == key) {
            out.push(window(key, at, rejected, object.get("utilization")));
        }
        return;
    }
    if depth >= 3 {
        return;
    }
    for (name, child) in object {
        collect_windows(child, Some(name), hit, depth + 1, out);
    }
}

fn window(kind: &str, resets_at: u64, rejected: bool, utilization: Option<&Value>) -> QuotaWindow {
    // A refused window is full whatever fraction it reports (1.07 is 107%,
    // not 1.07%); another is reported as the SDK's fraction.
    let used_percent = if rejected { Some(100.0) } else { utilization.and_then(Value::as_f64).map(|u| if u <= 1.0 { u * 100.0 } else { u }) };
    let window_minutes = match kind {
        "five_hour" | "primary" => Some(300),
        kind if kind.starts_with("seven_day") => Some(10_080),
        _ => None,
    };
    QuotaWindow { kind: kind.to_string(), used_percent, window_minutes, resets_at: Some(resets_at) }
}

/// Unix seconds from a number of seconds (or milliseconds) or an ISO string.
fn seconds(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => {
            let at = number.as_u64().or_else(|| number.as_f64().map(|f| f as u64))?;
            Some(if at > 100_000_000_000 { at / 1000 } else { at })
        }
        Value::String(text) => parse_iso8601(text),
        _ => None,
    }
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// `resets 12:20am`, `resets at 3pm`, `try again at 5:10 PM`,
/// `try again at Dec 16 at 5:10 PM`, `… Dec 16, 2026 at 5:10 PM` → the
/// Unix time meant, read on this machine's clock.
///
/// A bare clock is the next time it comes round. The zone the message names
/// is not applied (there is no tz database here); the machine the desktop
/// runs on is overwhelmingly the one the account is used from.
pub fn reset_from_text(message: &str, now_unix_seconds: u64) -> Option<u64> {
    let lower = message.to_lowercase();
    let after = ["try again at", "reset"]
        .iter()
        .filter_map(|anchor| lower.find(anchor).map(|at| &lower[at + anchor.len()..]))
        .next()?;
    // Stop at the end of the sentence or where the structured data starts.
    let after = &after[..after.find(['(', '{', '\n']).unwrap_or(after.len())];
    let date = month_day(after);
    let clock_text = match after.rfind(" at ") {
        Some(at) if date.is_some() => &after[at + 4..],
        _ => match date {
            // `Dec 16, 2026 5:10 PM`: the clock follows the date.
            Some((_, _, _, end)) => &after[end..],
            None => after,
        },
    };
    let (hour, minute) = clock(clock_text)?;
    let offset = local_offset_seconds(now_unix_seconds);
    match date {
        None => Some(next_local_clock(now_unix_seconds, hour, minute)),
        Some((month, day, year, _)) => {
            let local_now = now_unix_seconds as i64 + offset;
            let this_year = civil_year(local_now.div_euclid(86_400));
            let mut year = year.unwrap_or(this_year);
            let at = |year: i64| days_from_civil(year, month, day) * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 - offset;
            // `Jan 2` read on 31 December is next year's.
            if at(year) < now_unix_seconds as i64 - 86_400 && date.and_then(|d| d.2).is_none() {
                year += 1;
            }
            u64::try_from(at(year)).ok()
        }
    }
}

/// `dec 16`, `dec 16th, 2026` → (month, day, year, end of the match).
fn month_day(text: &str) -> Option<(u32, u32, Option<i64>, usize)> {
    for (index, name) in MONTHS.iter().enumerate() {
        let mut search = 0;
        while let Some(found) = text[search..].find(name) {
            let start = search + found;
            search = start + name.len();
            if start > 0 && text.as_bytes()[start - 1].is_ascii_alphabetic() {
                continue;
            }
            let rest = &text[start..];
            let word_end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
            let tail = rest[word_end..].trim_start_matches(['.', ' ']);
            let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
            let Ok(day) = digits.parse::<u32>() else { continue };
            if !(1..=31).contains(&day) {
                continue;
            }
            let mut end = text.len() - tail.len() + digits.len();
            let after_day = text[end..].trim_start_matches(|c: char| c.is_ascii_alphabetic());
            end = text.len() - after_day.len();
            let mut year = None;
            if let Some(rest) = after_day.strip_prefix(", ") {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if digits.len() == 4 {
                    year = digits.parse().ok();
                    end = text.len() - rest.len() + 4;
                }
            }
            return Some((index as u32 + 1, day, year, end));
        }
    }
    None
}

/// The first `5:10 pm`, `3pm`, `14:05` in the text.
fn clock(text: &str) -> Option<(u32, u32)> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = &text[start..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == ':').collect();
    let mut parts = digits.split(':');
    let mut hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = match parts.next() {
        Some(text) => text.parse().ok()?,
        None => 0,
    };
    if hour > 23 || minute > 59 {
        return None;
    }
    let suffix = rest[digits.len()..].trim_start();
    if (suffix.starts_with("pm") || suffix.starts_with("p.m.")) && hour < 12 {
        hour += 12;
    } else if (suffix.starts_with("am") || suffix.starts_with("a.m.")) && hour == 12 {
        hour = 0;
    }
    Some((hour, minute))
}

/// The year of a day count from 1970-01-01 (Howard Hinnant's days-to-civil).
fn civil_year(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + i64::from(month <= 2)
}

/// The next time the local clock reads `hour:minute`, as unix seconds.
pub fn next_local_clock(now_unix_seconds: u64, hour: u32, minute: u32) -> u64 {
    let offset = local_offset_seconds(now_unix_seconds);
    let local = now_unix_seconds as i64 + offset;
    let midnight = local - local.rem_euclid(86_400);
    let target = midnight + i64::from(hour) * 3600 + i64::from(minute) * 60;
    let target = if target <= local { target + 86_400 } else { target };
    (target - offset).max(0) as u64
}

/// This machine's UTC offset in seconds, from the C library rather than a
/// crate: the desktop has no tz dependency.
pub fn local_offset_seconds(now_unix_seconds: u64) -> i64 {
    // `localtime_r` fills a `tm` whose `tm_gmtoff` is exactly this.
    #[cfg(unix)]
    {
        unsafe {
            let time = now_unix_seconds as libc::time_t;
            let mut out: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&time, &mut out).is_null() {
                return 0;
            }
            out.tm_gmtoff as i64
        }
    }
    #[cfg(not(unix))]
    {
        let _ = now_unix_seconds;
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error(message: &str, data: Option<Value>) -> RpcError {
        RpcError { code: -32603, message: message.to_string(), data }
    }

    /// The refusal in the 15 December 2026 report, with the nested readings
    /// under the key this build used.
    fn claude_refusal() -> RpcError {
        error(
            "Internal error: You've hit your 5-hour limit · resets 5:10pm (Europe/Madrid)",
            Some(json!({
                "poolId": "plan", "meterId": "five_hour", "resetsAt": "2026-12-15T16:10:00.000Z", "errorKind": "rate_limit",
                "rateLimit": {
                    "status": "rejected", "resetsAt": 1797351000u64, "rateLimitType": "five_hour", "overageStatus": "rejected",
                    "overageDisabledReason": "org_level_disabled", "isUsingOverage": false,
                    "windows": {
                        "five_hour": { "utilization": 1.07, "resetsAt": 1797351000u64, "status": "rejected", "surpassedThreshold": 1 },
                        "seven_day": { "utilization": 0.12, "resetsAt": 1797732000u64, "status": "allowed" }
                    }
                }
            })),
        )
    }

    #[test]
    fn the_typed_refusal_reads_the_full_window_not_the_later_one() {
        // five_hour is full (resets 1797351000), seven_day is not (1797732000).
        assert_eq!(reset_at_unix_ms(&claude_refusal(), 1_797_300_000_000), Some(1_797_351_000_000));
        // The top-level ISO time alone, which a plain integer read cannot take.
        let iso = error("Internal error: limit", Some(json!({ "errorKind": "rate_limit", "meterId": "five_hour", "resetsAt": "2026-12-15T16:10:00.000Z" })));
        assert_eq!(reset_at_unix_ms(&iso, 1_797_300_000_000), Some(1_797_351_000_000));
        // Not a limit: nothing to read.
        assert_eq!(reset_at_unix_ms(&error("Internal error: boom", None), 1_797_300_000_000), None);
    }

    #[test]
    fn claudes_refusal_names_the_window_that_is_full() {
        let quota = quota_from_limit_error(Provider::Claude, &claude_refusal(), 1_797_340_000_000).expect("a reset");
        assert_eq!(quota.status, QuotaStatus::Rejected);
        assert_eq!(quota.provider, Provider::Claude);
        assert_eq!(quota.available_again_at(), Some(1_797_351_000));
        let five = quota.windows.iter().find(|w| w.kind == "five_hour").unwrap();
        assert_eq!(five.used_percent, Some(100.0));
        assert_eq!(five.window_minutes, Some(300));
        let week = quota.windows.iter().find(|w| w.kind == "seven_day").unwrap();
        assert!((week.used_percent.unwrap() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn claudes_limit_alone_or_the_iso_time_alone_is_enough() {
        let flat = error("Internal error: You've hit your 5-hour limit", Some(json!({
            "errorKind": "rate_limit", "rateLimit": { "status": "rejected", "resetsAt": 1797351000u64, "rateLimitType": "five_hour" }
        })));
        assert_eq!(quota_from_limit_error(Provider::Claude, &flat, 0).unwrap().available_again_at(), Some(1_797_351_000));
        let iso = error("Internal error: limit", Some(json!({ "errorKind": "rate_limit", "meterId": "five_hour", "resetsAt": "2026-12-15T16:10:00.000Z" })));
        let quota = quota_from_limit_error(Provider::Claude, &iso, 0).unwrap();
        assert_eq!(quota.available_again_at(), Some(1_797_351_000));
        assert_eq!(quota.windows[0].kind, "five_hour");
    }

    #[test]
    fn other_errors_and_unknown_resets_give_nothing() {
        assert_eq!(quota_from_limit_error(Provider::Claude, &error("Internal error: ENOENT", None), 0), None);
        let unknown = error("Internal error: You've hit your usage limit.", Some(json!({ "errorKind": "rate_limit" })));
        assert_eq!(quota_from_limit_error(Provider::Codex, &unknown, 1_797_340_000_000), None);
    }

    #[test]
    fn codexs_words_give_its_reset() {
        // 2026-12-15T12:00:00Z.
        let now = 1_797_336_000u64;
        let refusal = error(
            "Internal error: You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/codex/settings/usage to purchase more credits or try again at 5:10 PM.",
            Some(json!({ "errorKind": "rate_limit" })),
        );
        let quota = quota_from_limit_error(Provider::Codex, &refusal, now * 1000).expect("a reset");
        let at = quota.available_again_at().unwrap();
        assert!(at > now && at <= now + 86_400);
        assert_eq!((at as i64 + local_offset_seconds(at)).rem_euclid(86_400), 17 * 3600 + 10 * 60);
    }

    #[test]
    fn a_dated_reset_lands_on_that_day() {
        let now = 1_797_336_000u64; // 2026-12-15T12:00:00Z
        for message in ["Try again at Dec 17 at 5:10 PM.", "try again at Dec 17, 2026 at 5:10 PM.", "Try again at Dec 17th, 2026 5:10 PM."] {
            let at = reset_from_text(message, now).unwrap_or_else(|| panic!("{message}"));
            let local = at as i64 + local_offset_seconds(at);
            assert_eq!(local.rem_euclid(86_400), 17 * 3600 + 10 * 60, "{message}");
            assert_eq!(local.div_euclid(86_400), days_from_civil(2026, 12, 17), "{message}");
        }
        // Read on 31 December, `Jan 2` is next year's.
        let new_year_eve = 1_798_718_400u64; // 2026-12-31T12:00:00Z
        let at = reset_from_text("try again at Jan 2 at 9:00 AM", new_year_eve).unwrap();
        assert!(at > new_year_eve && at < new_year_eve + 3 * 86_400);
    }

    #[test]
    fn clocks_read_both_ways() {
        let now = 1_758_067_200;
        for message in ["resets 12:20am (Europe/Madrid)", "resets at 3pm", "resets 14:05", "Resets 9:30 AM", "try again at 5:10 p.m."] {
            let at = reset_from_text(message, now).unwrap_or_else(|| panic!("{message}"));
            assert!(at > now && at <= now + 86_400, "{message}");
        }
        assert_eq!(reset_from_text("You've hit your usage limit.", now), None);
    }
}
