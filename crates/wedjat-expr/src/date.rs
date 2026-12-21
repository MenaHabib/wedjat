// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Fixed and relative date/time values.
//!
//! A value is `[date] [time] [adjustment ...]`, case-insensitive:
//!
//! * date: `today`, `start of week|month|year`, `end of week|month|year`, or a fixed date
//!   (`2026-12-21`, `2026/12/21`, `21 Dec 2026`); `now` alone means today at the current time.
//! * time: `now`, `start of minute|hour|day`, `end of minute|hour|day`, or `HH:MM[:SS]`.
//!   Without a time, the start of the day is used.
//! * adjustments: `+N unit` / `-N unit` with units `second(s)`, `minute(s)`, `hour(s)`,
//!   `day(s)`, `week(s)`, `month(s)`, `year(s)` (also `sec(s)`, `min(s)`).
//!
//! Weeks start on Monday and end on Sunday. ISO date-times (`2026-12-21T13:45:00`) are also
//! accepted. Relative values are evaluated once, when a search starts.

use jiff::civil::{Date, DateTime, Time};
use jiff::{Span, ZonedDateTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePart {
    Today,
    StartOfWeek,
    StartOfMonth,
    StartOfYear,
    EndOfWeek,
    EndOfMonth,
    EndOfYear,
    Fixed(Date),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePart {
    Now,
    StartOfMinute,
    StartOfHour,
    StartOfDay,
    EndOfMinute,
    EndOfHour,
    EndOfDay,
    Fixed(Time),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

/// A parsed date/time specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateSpec {
    pub date: DatePart,
    pub time: Option<TimePart>,
    pub adjustments: Vec<(i64, Unit)>,
}

impl DateSpec {
    /// Parses a date/time value.
    pub fn parse(input: &str) -> Result<Self, String> {
        let lower = input.trim().to_lowercase();
        let tokens: Vec<&str> = lower.split_whitespace().collect();
        if tokens.is_empty() {
            return Err("empty date".into());
        }
        let (date, mut time, mut i) = if tokens[0] == "now" {
            (DatePart::Today, Some(TimePart::Now), 1)
        } else if let Some((part, used)) = relative_date(&tokens) {
            (part, None, used)
        } else if let Some((date, t, used)) = fixed_date(&tokens) {
            (date, t, used)
        } else {
            return Err(format!("unrecognised date '{}'", input.trim()));
        };
        if time.is_none()
            && let Some((t, used)) = time_part(&tokens[i..])
        {
            time = Some(t);
            i += used;
        }
        let mut adjustments = Vec::new();
        while i < tokens.len() {
            let (adj, used) = adjustment(&tokens[i..])
                .ok_or_else(|| format!("unrecognised date adjustment near '{}'", tokens[i]))?;
            adjustments.push(adj);
            i += used;
        }
        Ok(DateSpec {
            date,
            time,
            adjustments,
        })
    }

    /// Evaluates the value relative to `now`, in `now`'s time zone.
    pub fn resolve(&self, now: &ZonedDateTime) -> Result<ZonedDateTime, String> {
        let err = |e: jiff::Error| e.to_string();
        let today = now.date();
        let monday_offset = i64::from(today.weekday().to_monday_zero_offset());
        let date = match self.date {
            DatePart::Today => today,
            DatePart::StartOfWeek => today.checked_sub(days(monday_offset)?).map_err(err)?,
            DatePart::EndOfWeek => today.checked_add(days(6 - monday_offset)?).map_err(err)?,
            DatePart::StartOfMonth => today.first_of_month(),
            DatePart::EndOfMonth => today.last_of_month(),
            DatePart::StartOfYear => Date::new(today.year(), 1, 1).map_err(err)?,
            DatePart::EndOfYear => Date::new(today.year(), 12, 31).map_err(err)?,
            DatePart::Fixed(d) => d,
        };
        let t = now.time();
        let time = match self.time.unwrap_or(TimePart::StartOfDay) {
            TimePart::Now => Ok(t),
            TimePart::StartOfMinute => Time::new(t.hour(), t.minute(), 0, 0),
            TimePart::StartOfHour => Time::new(t.hour(), 0, 0, 0),
            TimePart::StartOfDay => Ok(Time::midnight()),
            TimePart::EndOfMinute => Time::new(t.hour(), t.minute(), 59, 999_999_999),
            TimePart::EndOfHour => Time::new(t.hour(), 59, 59, 999_999_999),
            TimePart::EndOfDay => Time::new(23, 59, 59, 999_999_999),
            TimePart::Fixed(ft) => Ok(ft),
        }
        .map_err(err)?;
        let mut dt = DateTime::from_parts(date, time);
        for &(n, unit) in &self.adjustments {
            dt = dt.checked_add(span(n, unit)?).map_err(err)?;
        }
        dt.to_zoned_datetime(now.time_zone().clone()).map_err(err)
    }
}

fn days(n: i64) -> Result<Span, String> {
    Span::new().try_days(n).map_err(|e| e.to_string())
}

fn span(n: i64, unit: Unit) -> Result<Span, String> {
    let s = Span::new();
    match unit {
        Unit::Second => s.try_seconds(n),
        Unit::Minute => s.try_minutes(n),
        Unit::Hour => s.try_hours(n),
        Unit::Day => s.try_days(n),
        Unit::Week => s.try_weeks(n),
        Unit::Month => s.try_months(n),
        Unit::Year => s.try_years(n),
    }
    .map_err(|e| format!("date adjustment out of range: {e}"))
}

fn relative_date(tokens: &[&str]) -> Option<(DatePart, usize)> {
    if tokens[0] == "today" {
        return Some((DatePart::Today, 1));
    }
    if tokens.len() >= 3 && tokens[1] == "of" {
        let part = match (tokens[0], tokens[2]) {
            ("start", "week") => DatePart::StartOfWeek,
            ("start", "month") => DatePart::StartOfMonth,
            ("start", "year") => DatePart::StartOfYear,
            ("end", "week") => DatePart::EndOfWeek,
            ("end", "month") => DatePart::EndOfMonth,
            ("end", "year") => DatePart::EndOfYear,
            _ => return None,
        };
        return Some((part, 3));
    }
    None
}

fn parse_ymd(s: &str) -> Option<Date> {
    let sep = if s.contains('-') { '-' } else { '/' };
    let mut it = s.split(sep);
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 {
        return None;
    }
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()
}

fn parse_hms(s: &str) -> Option<Time> {
    let mut it = s.split(':');
    let h: i8 = it.next()?.parse().ok()?;
    let m: i8 = it.next()?.parse().ok()?;
    let sec: i8 = match it.next() {
        Some(x) => x.parse().ok()?,
        None => 0,
    };
    if it.next().is_some() {
        return None;
    }
    Time::new(h, m, sec, 0).ok()
}

fn month_number(name: &str) -> Option<i8> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    if name.len() < 3 {
        return None;
    }
    let pos = MONTHS.iter().position(|m| name.starts_with(m))?;
    i8::try_from(pos + 1).ok()
}

fn fixed_date(tokens: &[&str]) -> Option<(DatePart, Option<TimePart>, usize)> {
    if let Some((d, t)) = tokens[0].split_once('t')
        && let (Some(date), Some(time)) = (parse_ymd(d), parse_hms(t))
    {
        return Some((DatePart::Fixed(date), Some(TimePart::Fixed(time)), 1));
    }
    if let Some(d) = parse_ymd(tokens[0]) {
        return Some((DatePart::Fixed(d), None, 1));
    }
    if tokens.len() >= 3 {
        let day: i8 = tokens[0].parse().ok()?;
        let month = month_number(tokens[1])?;
        let year: i16 = tokens[2].parse().ok()?;
        return Date::new(year, month, day)
            .ok()
            .map(|d| (DatePart::Fixed(d), None, 3));
    }
    None
}

fn time_part(tokens: &[&str]) -> Option<(TimePart, usize)> {
    let first = *tokens.first()?;
    if first == "now" {
        return Some((TimePart::Now, 1));
    }
    if tokens.len() >= 3 && tokens[1] == "of" {
        let part = match (tokens[0], tokens[2]) {
            ("start", "minute") => TimePart::StartOfMinute,
            ("start", "hour") => TimePart::StartOfHour,
            ("start", "day") => TimePart::StartOfDay,
            ("end", "minute") => TimePart::EndOfMinute,
            ("end", "hour") => TimePart::EndOfHour,
            ("end", "day") => TimePart::EndOfDay,
            _ => return None,
        };
        return Some((part, 3));
    }
    parse_hms(first).map(|t| (TimePart::Fixed(t), 1))
}

/// Parses `+N unit`, `-N unit`, `+ N unit`, `+Nunit`.
fn adjustment(tokens: &[&str]) -> Option<((i64, Unit), usize)> {
    let mut used = 0;
    let mut text = String::new();
    // Gather up to three tokens: sign, number, unit (some may be joined).
    while used < tokens.len() && used < 3 {
        text.push_str(tokens[used]);
        used += 1;
        if let Some(adj) = parse_adjustment(&text) {
            return Some((adj, used));
        }
    }
    None
}

fn parse_adjustment(text: &str) -> Option<(i64, Unit)> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let digits_end = rest.find(|c: char| !c.is_ascii_digit())?;
    if digits_end == 0 {
        return None;
    }
    let n: i64 = rest[..digits_end].parse().ok()?;
    let unit = match &rest[digits_end..] {
        "s" | "sec" | "secs" | "second" | "seconds" => Unit::Second,
        "min" | "mins" | "minute" | "minutes" => Unit::Minute,
        "h" | "hr" | "hrs" | "hour" | "hours" => Unit::Hour,
        "d" | "day" | "days" => Unit::Day,
        "w" | "week" | "weeks" => Unit::Week,
        "month" | "months" => Unit::Month,
        "y" | "year" | "years" => Unit::Year,
        _ => return None,
    };
    Some((sign * n, unit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    fn dt(y: i16, mo: i8, d: i8, h: i8, mi: i8, s: i8) -> DateTime {
        DateTime::from_parts(
            Date::new(y, mo, d).unwrap(),
            Time::new(h, mi, s, 0).unwrap(),
        )
    }

    fn now() -> ZonedDateTime {
        // Wednesday 18 June 2025, 09:15:30, in UTC so tests do not depend on the machine.
        dt(2025, 6, 18, 9, 15, 30)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
    }

    fn r(s: &str) -> DateTime {
        DateSpec::parse(s)
            .unwrap()
            .resolve(&now())
            .unwrap()
            .datetime()
    }

    #[test]
    fn relative_dates() {
        assert_eq!(r("Today"), dt(2025, 6, 18, 0, 0, 0));
        assert_eq!(r("start of week"), dt(2025, 6, 16, 0, 0, 0));
        assert_eq!(r("start of month"), dt(2025, 6, 1, 0, 0, 0));
        assert_eq!(r("start of year"), dt(2025, 1, 1, 0, 0, 0));
        assert_eq!(r("end of week").date(), Date::new(2025, 6, 22).unwrap());
        assert_eq!(r("end of month").date(), Date::new(2025, 6, 30).unwrap());
        assert_eq!(r("end of year").date(), Date::new(2025, 12, 31).unwrap());
    }

    #[test]
    fn relative_times() {
        assert_eq!(r("now"), dt(2025, 6, 18, 9, 15, 30));
        assert_eq!(r("today now"), dt(2025, 6, 18, 9, 15, 30));
        assert_eq!(r("today start of minute"), dt(2025, 6, 18, 9, 15, 0));
        assert_eq!(r("today start of hour"), dt(2025, 6, 18, 9, 0, 0));
        let eod = r("today end of day");
        assert_eq!((eod.hour(), eod.minute(), eod.second()), (23, 59, 59));
        let eoh = r("today end of hour");
        assert_eq!((eoh.hour(), eoh.minute(), eoh.second()), (9, 59, 59));
    }

    #[test]
    fn adjustments() {
        assert_eq!(r("Today -2 days"), dt(2025, 6, 16, 0, 0, 0));
        assert_eq!(r("start of week -1 week"), dt(2025, 6, 9, 0, 0, 0));
        assert_eq!(r("Start of Month +1 day"), dt(2025, 6, 2, 0, 0, 0));
        assert_eq!(r("today -3 years"), dt(2022, 6, 18, 0, 0, 0));
        assert_eq!(r("now -2 hours +30 mins"), dt(2025, 6, 18, 7, 45, 30));
        assert_eq!(r("today + 1 month"), dt(2025, 7, 18, 0, 0, 0));
        assert_eq!(r("today -1week"), dt(2025, 6, 11, 0, 0, 0));
    }

    #[test]
    fn fixed_dates() {
        assert_eq!(r("2011-04-07"), dt(2011, 4, 7, 0, 0, 0));
        assert_eq!(r("2011/04/07 08:30"), dt(2011, 4, 7, 8, 30, 0));
        assert_eq!(r("3 Feb 2012"), dt(2012, 2, 3, 0, 0, 0));
        assert_eq!(r("3 February 2012"), dt(2012, 2, 3, 0, 0, 0));
        assert_eq!(r("2012-02-03T10:11:12"), dt(2012, 2, 3, 10, 11, 12));
        assert_eq!(r("2011-04-07 +1 day"), dt(2011, 4, 8, 0, 0, 0));
    }

    #[test]
    fn rejects_garbage() {
        assert!(DateSpec::parse("").is_err());
        assert!(DateSpec::parse("yesterday-ish").is_err());
        assert!(DateSpec::parse("today +3 fortnights").is_err());
        assert!(DateSpec::parse("2011-02-30").is_err());
    }
}
