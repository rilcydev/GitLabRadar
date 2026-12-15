//! Formatting helpers ported from the Electron renderer's
//! `src/renderer/utils/format.ts` (which itself ported the vanilla menubar
//! window). Strict parity port — no bug fixes, no behaviour changes.
//!
//! Ported surface: `formatTime` → [`age`], `formatDateTime` →
//! [`full_datetime`], `getAgeInfo` → [`age_class`], `getUntagAgeInfo` →
//! [`untag_age_class`], the menubar footer's TSX `formatUpdatedAt` →
//! [`updated_time`]. Every threshold, rounding rule and output string is
//! byte-faithful; the ported `format.test.ts` cases live in the tests below
//! with identical expected strings.
//!
//! Not ported: `simpleMarkdown` and its private helpers
//! (`escapeForMarkdown`/`extractUrlScheme`). They produce sanitised HTML for
//! Electron's `dangerouslySetInnerHTML`; GPUI never interprets markup, so
//! there is no HTML sink to sanitise. (Task 20 renders the PO release
//! descriptions through the hand-rolled `simpleMarkdown` port in `po.rs` —
//! headers, bold, italic, inline code, links, bullets as styled GPUI text
//! runs; the pinned gpui-kit 1.0.0 ships no Markdown component.) The
//! empty-string guards
//! (`if (!dateString) return ''`) likewise vanish: these functions take
//! `jiff::Timestamp`, which is always a valid instant.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

/// CSS item/badge class pair (TS `AgeInfo`), byte-faithful to the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgeInfo {
    pub item_class: &'static str,
    pub badge_class: &'static str,
}

/// Formats an instant as a short relative age: "now", "<N>m", "<N>h", or
/// "<N>d" (TS `formatTime`). Each unit rolls over once the finer-grained
/// unit's floored value reaches its threshold (exactly 60 minutes reports
/// "1h", not "60m"; exactly 24 hours reports "1d", not "24h").
pub fn age(created_at: Timestamp) -> String {
    age_at(Timestamp::now(), created_at)
}

/// [`age`] against a caller-supplied "now" (the TS function reads the wall
/// clock; tests freeze it).
pub fn age_at(now: Timestamp, created_at: Timestamp) -> String {
    // TS: Math.floor(diff / 60000) etc. over the millisecond delta.
    // div_euclid is the same floor for both signs; negative deltas (future
    // dates) land in the `minutes < 1` branch and report "now", matching
    // TS's NaN-free negative path.
    let diff_ms = (now - created_at).as_millis();
    let minutes = diff_ms.div_euclid(60_000);
    let hours = diff_ms.div_euclid(3_600_000);
    let days = diff_ms.div_euclid(86_400_000);

    if minutes < 1 {
        "now".to_string()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else if hours < 24 {
        format!("{hours}h")
    } else {
        format!("{days}d")
    }
}

/// Formats an instant as fr-FR "dd/mm/yyyy HH:MM" in the system time zone
/// (TS `formatDateTime`, which formatted in local time).
pub fn full_datetime(ts: Timestamp) -> String {
    full_datetime_in(ts, TimeZone::system())
}

/// [`full_datetime`] against a caller-supplied zone (TS tests pinned
/// `TZ=UTC`; the Rust tests pass the zone explicitly instead of mutating
/// process state).
pub fn full_datetime_in(ts: Timestamp, tz: TimeZone) -> String {
    // fr-FR formatting here is purely numeric (2-digit day/month, 24-hour
    // clock), so strftime covers it with no locale machinery.
    ZonedDateTime::new(ts, tz)
        .strftime("%d/%m/%Y %H:%M")
        .to_string()
}

/// Formats an instant as an en-US 12-hour clock time "HH:MM AM/PM" in the
/// system time zone: the menubar footer's "Updated at …" label (TSX
/// `formatUpdatedAt`: `toLocaleTimeString('en-US', { hour: '2-digit',
/// minute: '2-digit' })`).
pub fn updated_time(ts: Timestamp) -> String {
    updated_time_in(ts, TimeZone::system())
}

/// [`updated_time`] against a caller-supplied zone (the TSX formatted in the
/// browser's locale/zone; tests pass the zone explicitly, as for
/// [`full_datetime_in`]).
pub fn updated_time_in(ts: Timestamp, tz: TimeZone) -> String {
    // %I zero-pads the 12-hour hour; %p yields the en-US "AM"/"PM" suffix.
    ZonedDateTime::new(ts, tz).strftime("%I:%M %p").to_string()
}

/// Classifies an item's age from its creation instant into a CSS
/// item/badge class pair (TS `getAgeInfo`). Thresholds: <24h fresh, <48h
/// warning, <7d alert, <30d danger, else critical.
pub fn age_class(created_at: Timestamp) -> AgeInfo {
    age_class_at(Timestamp::now(), created_at)
}

/// [`age_class`] against a caller-supplied "now".
pub fn age_class_at(now: Timestamp, created_at: Timestamp) -> AgeInfo {
    // TS keeps these as f64 throughout; exact for any realistic delta.
    let diff_ms = (now - created_at).as_millis() as f64;
    let hours = diff_ms / 3_600_000.0;
    let days = hours / 24.0;

    if hours < 24.0 {
        AgeInfo {
            item_class: "mr-age-fresh",
            badge_class: "fresh",
        }
    } else if hours < 48.0 {
        AgeInfo {
            item_class: "mr-age-warning",
            badge_class: "warning",
        }
    } else if days < 7.0 {
        AgeInfo {
            item_class: "mr-age-alert",
            badge_class: "alert",
        }
    } else if days < 30.0 {
        AgeInfo {
            item_class: "mr-age-danger",
            badge_class: "danger",
        }
    } else {
        AgeInfo {
            item_class: "mr-age-critical",
            badge_class: "critical",
        }
    }
}

/// Classifies a tag's age from its last-tagged instant, using thresholds
/// expressed in days rather than hours (TS `getUntagAgeInfo`): <1d fresh,
/// <3d warning, <7d alert, <30d danger, else critical.
pub fn untag_age_class(last_tag_date: Timestamp) -> AgeInfo {
    untag_age_class_at(Timestamp::now(), last_tag_date)
}

/// [`untag_age_class`] against a caller-supplied "now".
pub fn untag_age_class_at(now: Timestamp, last_tag_date: Timestamp) -> AgeInfo {
    let diff_ms = (now - last_tag_date).as_millis() as f64;
    let hours = diff_ms / 3_600_000.0;
    let days = hours / 24.0;

    if days < 1.0 {
        AgeInfo {
            item_class: "mr-age-fresh",
            badge_class: "fresh",
        }
    } else if days < 3.0 {
        AgeInfo {
            item_class: "mr-age-warning",
            badge_class: "warning",
        }
    } else if days < 7.0 {
        AgeInfo {
            item_class: "mr-age-alert",
            badge_class: "alert",
        }
    } else if days < 30.0 {
        AgeInfo {
            item_class: "mr-age-danger",
            badge_class: "danger",
        }
    } else {
        AgeInfo {
            item_class: "mr-age-critical",
            badge_class: "critical",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr as _;

    /// TS tests freeze the clock at `vi.setSystemTime(new Date(NOW))`.
    const NOW: &str = "2026-08-04T12:00:00Z";

    fn ts(s: &str) -> Timestamp {
        Timestamp::from_str(s).expect("test timestamp parses")
    }

    fn age_of(s: &str) -> String {
        age_at(ts(NOW), ts(s))
    }

    // ---- formatTime (TS describe('formatTime')) ----

    #[test]
    fn format_time_returns_now_for_less_than_a_minute_ago() {
        // 59.999s ago -> minutes = floor(59999/60000) = 0
        assert_eq!(age_of("2026-08-04T11:59:20.001Z"), "now");
    }

    #[test]
    fn format_time_returns_now_at_0ms_diff() {
        assert_eq!(age_of(NOW), "now");
    }

    #[test]
    fn format_time_returns_minutes_just_above_the_1_minute_boundary() {
        // exactly 60000ms ago -> minutes = 1
        assert_eq!(age_of("2026-08-04T11:59:00Z"), "1m");
    }

    #[test]
    fn format_time_returns_minutes_just_below_the_hour_boundary() {
        // 59 minutes ago -> minutes = 59
        assert_eq!(age_of("2026-08-04T11:01:00Z"), "59m");
    }

    #[test]
    fn format_time_rolls_over_to_hours_exactly_at_the_60_minute_mark() {
        // exactly 3600000ms ago -> minutes = 60 (not < 60), hours = 1
        assert_eq!(age_of("2026-08-04T11:00:00Z"), "1h");
    }

    #[test]
    fn format_time_returns_hours_just_below_the_24h_boundary() {
        assert_eq!(age_of("2026-08-03T13:00:00Z"), "23h");
    }

    #[test]
    fn format_time_rolls_over_to_days_exactly_at_the_24_hour_mark() {
        // exactly 24h ago -> hours = 24 (not < 24), days = 1
        assert_eq!(age_of("2026-08-03T12:00:00Z"), "1d");
    }

    #[test]
    fn format_time_returns_days_for_multi_day_differences() {
        assert_eq!(age_of("2026-07-28T12:00:00Z"), "7d");
    }

    // ---- getAgeInfo (TS describe('getAgeInfo')) ----

    #[test]
    fn age_info_reports_fresh_for_a_recent_item() {
        // hours < 24
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-08-04T09:00:00Z")),
            AgeInfo {
                item_class: "mr-age-fresh",
                badge_class: "fresh"
            }
        );
    }

    #[test]
    fn age_info_is_still_fresh_just_under_the_24h_boundary() {
        // 23h59m ago -> hours = 23.9833... < 24
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-08-03T12:00:01Z")).badge_class,
            "fresh"
        );
    }

    #[test]
    fn age_info_rolls_over_to_warning_exactly_at_the_24h_boundary() {
        // exactly 24h ago -> hours = 24, not < 24, falls into hours < 48
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-08-03T12:00:00Z")).badge_class,
            "warning"
        );
    }

    #[test]
    fn age_info_reports_warning_between_24h_and_48h() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-08-03T00:00:00Z")).badge_class,
            "warning"
        );
    }

    #[test]
    fn age_info_rolls_over_to_alert_exactly_at_the_48h_boundary() {
        // exactly 48h ago -> hours = 48, not < 48; days = 2, < 7 -> alert
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-08-02T12:00:00Z")).badge_class,
            "alert"
        );
    }

    #[test]
    fn age_info_reports_alert_for_an_older_item() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-07-31T12:00:00Z")).badge_class,
            "alert"
        );
    }

    #[test]
    fn age_info_is_still_alert_1ms_short_of_the_7_day_boundary() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-07-28T12:00:00.001Z")).badge_class,
            "alert"
        );
    }

    #[test]
    fn age_info_rolls_over_to_danger_exactly_at_the_7_day_boundary() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-07-28T12:00:00Z")).badge_class,
            "danger"
        );
    }

    #[test]
    fn age_info_reports_danger_between_7_and_30_days() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-07-20T12:00:00Z")).badge_class,
            "danger"
        );
    }

    #[test]
    fn age_info_rolls_over_to_critical_exactly_at_the_30_day_boundary() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-07-05T12:00:00Z")).badge_class,
            "critical"
        );
    }

    #[test]
    fn age_info_reports_critical_for_a_much_older_item() {
        assert_eq!(
            age_class_at(ts(NOW), ts("2026-06-01T12:00:00Z")).badge_class,
            "critical"
        );
    }

    // ---- getUntagAgeInfo (TS describe('getUntagAgeInfo')) ----

    #[test]
    fn untag_age_info_reports_fresh_for_less_than_1_day() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-08-04T09:00:00Z")).badge_class,
            "fresh"
        );
    }

    #[test]
    fn untag_age_info_rolls_over_to_warning_exactly_at_the_1_day_boundary() {
        // exactly 1 day ago -> days = 1, not < 1 -> warning
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-08-03T12:00:00Z")).badge_class,
            "warning"
        );
    }

    #[test]
    fn untag_age_info_reports_warning_between_1_and_3_days() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-08-02T12:00:00Z")).badge_class,
            "warning"
        );
    }

    #[test]
    fn untag_age_info_rolls_over_to_alert_exactly_at_the_3_day_boundary() {
        // exactly 3 days ago -> days = 3, not < 3 -> alert
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-08-01T12:00:00Z")).badge_class,
            "alert"
        );
    }

    #[test]
    fn untag_age_info_reports_alert_between_3_and_7_days() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-07-30T12:00:00Z")).badge_class,
            "alert"
        );
    }

    #[test]
    fn untag_age_info_rolls_over_to_danger_exactly_at_the_7_day_boundary() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-07-28T12:00:00Z")).badge_class,
            "danger"
        );
    }

    #[test]
    fn untag_age_info_reports_danger_between_7_and_30_days() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-07-20T12:00:00Z")).badge_class,
            "danger"
        );
    }

    #[test]
    fn untag_age_info_rolls_over_to_critical_exactly_at_the_30_day_boundary() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-07-05T12:00:00Z")).badge_class,
            "critical"
        );
    }

    #[test]
    fn untag_age_info_reports_critical_for_a_much_older_tag() {
        assert_eq!(
            untag_age_class_at(ts(NOW), ts("2026-01-01T12:00:00Z")).badge_class,
            "critical"
        );
    }

    // ---- formatDateTime (TS describe('formatDateTime'), TZ=UTC) ----

    #[test]
    fn full_datetime_formats_an_iso_date_as_fr_fr_dd_mm_yyyy_hh_mm() {
        assert_eq!(
            full_datetime_in(ts("2026-08-04T09:05:00Z"), TimeZone::UTC),
            "04/08/2026 09:05"
        );
    }

    #[test]
    fn full_datetime_zero_pads_single_digit_day_month_hour_minute() {
        assert_eq!(
            full_datetime_in(ts("2026-01-02T03:04:00Z"), TimeZone::UTC),
            "02/01/2026 03:04"
        );
    }

    #[test]
    fn full_datetime_localizes_into_the_given_zone() {
        // The same instant reads differently in another zone (TS formatted
        // in local time; the zone here stands in for the system zone).
        assert_eq!(
            full_datetime_in(
                ts("2026-08-04T09:05:00Z"),
                TimeZone::fixed(jiff::tz::Offset::constant(-5))
            ),
            "04/08/2026 04:05"
        );
    }

    // ---- formatUpdatedAt (TSX footer, TZ=UTC) ----

    #[test]
    fn updated_time_formats_an_iso_time_as_en_us_hh_mm_am() {
        assert_eq!(
            updated_time_in(ts("2026-08-04T09:05:00Z"), TimeZone::UTC),
            "09:05 AM"
        );
    }

    #[test]
    fn updated_time_pads_pm_hours_and_switches_the_meridiem() {
        assert_eq!(
            updated_time_in(ts("2026-08-04T15:07:00Z"), TimeZone::UTC),
            "03:07 PM"
        );
    }

    #[test]
    fn updated_time_localizes_into_the_given_zone() {
        assert_eq!(
            updated_time_in(
                ts("2026-08-04T09:05:00Z"),
                TimeZone::fixed(jiff::tz::Offset::constant(-5))
            ),
            "04:05 AM"
        );
    }
}
