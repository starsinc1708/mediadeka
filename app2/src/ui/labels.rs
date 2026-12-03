use chrono::{Datelike, NaiveDate};

use crate::localization::{Locale, active, format_count, format_for, text_for};

pub(in crate::ui) fn counted(count: usize, stem: &str) -> String {
    count_label(active(), count as u64, stem)
}

fn count_label(locale: Locale, count: u64, stem: &str) -> String {
    format_count(locale, count, stem)
}

pub(in crate::ui) fn track_count(count: usize) -> String {
    counted(count, "count.track")
}

pub(in crate::ui) fn connection_count(count: usize) -> String {
    counted(count, "count.connection")
}

pub(in crate::ui) fn play_count(count: u64) -> String {
    count_label(active(), count, "count.play")
}

const MONTHS: [&str; 12] = [
    "date.january",
    "date.february",
    "date.march",
    "date.april",
    "date.may",
    "date.june",
    "date.july",
    "date.august",
    "date.september",
    "date.october",
    "date.november",
    "date.december",
];

fn month_name(locale: Locale, month: u32) -> Option<&'static str> {
    MONTHS
        .get(usize::try_from(month).ok()?.checked_sub(1)?)
        .map(|key| text_for(locale, key))
}

pub(in crate::ui) fn day_month(day: u32, month: u32) -> String {
    let locale = active();
    let month = month_name(locale, month).unwrap_or_default();
    format_for(
        locale,
        "date.day-month",
        &[("day", &day), ("month", &month)],
    )
}

pub(in crate::ui) fn calendar_date(year: i32, month: u32, day: u32) -> String {
    calendar_date_for(active(), year, month, day)
}

fn calendar_date_for(locale: Locale, year: i32, month: u32, day: u32) -> String {
    let month = month_name(locale, month).unwrap_or_default();
    format_for(
        locale,
        "date.long",
        &[("year", &year), ("month", &month), ("day", &day)],
    )
}

pub(in crate::ui) fn readable_date(value: &str) -> String {
    readable_date_for(active(), value)
}

fn readable_date_for(locale: Locale, value: &str) -> String {
    value
        .get(..10)
        .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        .map_or_else(
            || value.to_owned(),
            |date| calendar_date_for(locale, date.year(), date.month(), date.day()),
        )
}

pub(in crate::ui) fn readable_date_time(
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> String {
    let locale = active();
    let date = calendar_date_for(locale, year as i32, month, day);
    let time = match locale {
        Locale::Russian => format!("{hour:02}:{minute:02}"),
        Locale::English => {
            let meridiem = if hour < 12 { "AM" } else { "PM" };
            let clock_hour = (hour + 11) % 12 + 1;
            format!("{clock_hour}:{minute:02} {meridiem}")
        }
    };
    format_for(
        locale,
        "date.with-time",
        &[("date", &date), ("time", &time)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_keep_the_same_calendar_fields_in_each_language() {
        assert_eq!(
            readable_date_for(Locale::Russian, "2026-11-24"),
            "24 нояб. 2026"
        );
        assert_eq!(
            readable_date_for(Locale::English, "2026-11-24"),
            "Nov 24, 2026"
        );
        assert_eq!(
            readable_date_for(Locale::Russian, "2026-01-05T12:00"),
            "5 янв. 2026"
        );
        assert_eq!(
            readable_date_for(Locale::English, "not a date"),
            "not a date"
        );
    }

    #[test]
    fn count_labels_group_and_conjugate_in_each_language() {
        let cases = [
            (Locale::Russian, 1, "1 трек"),
            (Locale::Russian, 4, "4 трека"),
            (Locale::Russian, 12, "12 треков"),
            (Locale::Russian, 21, "21 трек"),
            (Locale::English, 1, "1 track"),
            (Locale::English, 21, "21 tracks"),
            (Locale::English, 1_000, "1,000 tracks"),
        ];
        for (locale, count, expected) in cases {
            assert_eq!(count_label(locale, count, "count.track"), expected);
        }
    }
}
