//! Timestamps shared by the learning archive, desktop and AI ledger.

use anyhow::{Result, ensure};
use std::{borrow::Cow, cmp::Ordering, fmt::Write};
use time::{
    Duration, OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description,
};

const NANOS_PER_SECOND: u32 = 1_000_000_000;

/// A UTC instant read from portable data, including the fractional part of a leap second.
/// Fractions above one second sort after the ordinary :59 and before the next :00.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParsedTimestamp {
    whole_second: OffsetDateTime,
    fraction: u32,
}

impl From<OffsetDateTime> for ParsedTimestamp {
    fn from(value: OffsetDateTime) -> Self {
        let fraction = value.nanosecond();
        Self {
            whole_second: value.to_offset(time::UtcOffset::UTC)
                - Duration::nanoseconds(i64::from(fraction)),
            fraction,
        }
    }
}

impl PartialEq<OffsetDateTime> for ParsedTimestamp {
    fn eq(&self, rhs: &OffsetDateTime) -> bool {
        *self == Self::from(*rhs)
    }
}

impl PartialOrd<OffsetDateTime> for ParsedTimestamp {
    fn partial_cmp(&self, rhs: &OffsetDateTime) -> Option<Ordering> {
        Some(self.cmp(&Self::from(*rhs)))
    }
}

impl ParsedTimestamp {
    /// The civil UTC date and time for display. A leap second stays within its original minute.
    pub fn datetime(self) -> OffsetDateTime {
        self.whole_second + Duration::nanoseconds(i64::from(self.fraction % NANOS_PER_SECOND))
    }

    /// Milliseconds since the epoch, including a leap second's extra 1,000 milliseconds.
    pub fn unix_millis(self) -> i64 {
        self.whole_second.unix_timestamp() * 1000 + i64::from(self.fraction / 1_000_000)
    }

    /// Signed elapsed time using the leap second, if present, on its UTC day.
    pub fn duration_since(self, start: OffsetDateTime) -> Duration {
        let end = self.datetime();
        let start = start.to_offset(time::UtcOffset::UTC);
        let mut elapsed = end - start;
        // Old learning data represents :60 as the extra second after :59.
        // A later time of day already includes that second on the starting side.
        if self.fraction >= NANOS_PER_SECOND && end.to_hms() >= start.to_hms() {
            elapsed += Duration::SECOND;
        }
        elapsed
    }
}

/// Read the RFC 3339 spellings used by existing archives and provider timestamps.
pub fn parse_rfc3339(value: &str) -> Result<ParsedTimestamp> {
    ensure!(
        matches!(value.as_bytes().get(10), Some(b'T' | b't' | b' ')),
        "invalid timestamp separator"
    );
    let mut normalized = Cow::Borrowed(value);
    // Older archives may use ISO 8601's Unicode minus sign in the UTC offset.
    if let Some(index) = value.len().checked_sub("−00:00".len())
        && value.get(index..).is_some_and(|tail| tail.starts_with('−'))
    {
        normalized
            .to_mut()
            .replace_range(index..index + '−'.len_utf8(), "-");
    }
    let leap_second = normalized.get(17..19) == Some("60");
    if leap_second {
        normalized.to_mut().replace_range(17..19, "59");
    }
    let mut parsed = ParsedTimestamp::from(OffsetDateTime::parse(&normalized, &Rfc3339)?);
    if leap_second {
        parsed.fraction += NANOS_PER_SECOND;
    }
    Ok(parsed)
}

/// Format stored UTC text with its historical +00:00 suffix and fractional precision.
pub fn format_utc(value: OffsetDateTime) -> String {
    let value = value.to_utc();
    let mut text = value
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]"
        ))
        .expect("date and time contain all required format components");
    let nanos = value.nanosecond();
    if nanos != 0 {
        let (digits, width) = if nanos.is_multiple_of(1_000_000) {
            (nanos / 1_000_000, 3)
        } else if nanos.is_multiple_of(1000) {
            (nanos / 1000, 6)
        } else {
            (nanos, 9)
        };
        write!(text, ".{digits:0width$}").expect("writing to a string is infallible");
    }
    text.push_str("+00:00");
    text
}

/// Convert epoch milliseconds in the range supported by existing databases.
pub fn from_unix_millis(ms: i64) -> Option<OffsetDateTime> {
    let value = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
    (-262_143..=262_142)
        .contains(&value.year())
        .then_some(value)
}

/// Round down to whole epoch milliseconds, also for times before 1970.
pub fn unix_millis(value: OffsetDateTime) -> i64 {
    value.unix_timestamp_nanos().div_euclid(1_000_000) as i64
}

/// Current UTC time in Unix milliseconds.
pub fn now_ms() -> i64 {
    unix_millis(OffsetDateTime::now_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn canonical_utc_writes_preserve_subsecond_precision_and_numeric_offset() {
        let base = datetime!(2026-11-30 09:00 +09:00);
        for (nanos, fraction) in [
            (0, ""),
            (100_000_000, ".100"),
            (100_100_000, ".100100"),
            (100_100_010, ".100100010"),
        ] {
            let at = base + Duration::nanoseconds(nanos);
            let stored = format_utc(at);
            assert_eq!(stored, format!("2026-11-30T00:00:00{fraction}+00:00"));
            assert_eq!(parse_rfc3339(&stored).unwrap(), at);
        }
    }

    #[test]
    fn leap_second_retains_its_position_fraction_and_elapsed_time() {
        let value = parse_rfc3339("2017-01-01 08:59:60.25000000012+09:00").unwrap();
        let before = datetime!(2016-12-31 23:59:59.999 UTC);
        let after = datetime!(2017-01-01 00:00:00 UTC);
        assert!(value > before && value < after);
        assert_eq!(value.duration_since(before), Duration::milliseconds(251));
        assert_eq!(value.duration_since(after), Duration::milliseconds(250));
        assert_eq!(value.unix_millis(), unix_millis(after) + 250);
        // Older data can also encode :60 outside a published leap-second date.
        assert!(parse_rfc3339("2026-11-30T12:00:60.1Z").is_ok());
    }

    #[test]
    fn archived_offsets_and_epoch_boundaries_preserve_validity() {
        let parsed = parse_rfc3339("1969-12-31t18:59:59.99999999999−05:00").unwrap();
        assert_eq!(parsed.unix_millis(), -1);
        assert_eq!(unix_millis(parsed.datetime()), -1);
        assert_eq!(
            from_unix_millis(-1),
            Some(datetime!(1969-12-31 23:59:59.999 UTC))
        );
        assert_eq!(from_unix_millis(i64::MAX), None);
        assert!(parse_rfc3339("9999-12-31T23:59:59.9z").is_ok());
        for invalid in [
            "2026-11-30_12:00:00Z",
            "2026-11-30T12:00:00",
            "2026-11-31T12:00:00Z",
            "2026-11-30T12:00:00+24:00",
            "2026-11-30T12:00:00Z[UTC]",
        ] {
            assert!(parse_rfc3339(invalid).is_err(), "{invalid}");
        }
    }
}
