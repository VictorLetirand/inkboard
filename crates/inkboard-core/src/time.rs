//! The system clock and the civil calendar, in universal time.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds since 1970. Not for the browser, which has no system clock here.
pub fn unix_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A duration in whole milliseconds.
pub fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The date (`20261127`) and the time (`101500`) of `seconds` since 1970.
pub fn date_and_time(seconds: u64) -> (String, String) {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // the civil calendar from a count of days (Howard Hinnant's method), for dates after 1970
    let shifted = days + 719_468;
    let (era, in_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era = (in_era - in_era / 1_460 + in_era / 36_524 - in_era / 146_096) / 365;
    let in_year = in_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * in_year + 2) / 153;
    let day = in_year - (153 * from_march + 2) / 5 + 1;
    let month = if from_march < 10 { from_march + 3 } else { from_march - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (format!("{year:04}{month:02}{day:02}"), format!("{:02}{:02}{:02}", rest / 3_600, rest % 3_600 / 60, rest % 60))
}

#[cfg(test)]
mod tests {
    use super::date_and_time;

    #[test]
    fn dates_follow_the_calendar() {
        let at = |s| {
            let (date, time) = date_and_time(s);
            format!("{date} {time}")
        };
        assert_eq!(at(0), "19700101 000000");
        assert_eq!(at(1_369_353_600), "20130524 000000");
        assert_eq!(at(1_709_164_799), "20240228 235959");
        assert_eq!(at(1_709_251_200), "20240301 000000", "after a leap day");
    }
}
