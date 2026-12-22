// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Choosing a date and time: a button that opens a calendar, quick choices and "so long before
//! the search".

use crate::theme::CONTROL;
use egui::{Button, DragValue, RichText, Ui, vec2};
use jiff::civil::{Date, Time};
use wedjat_expr::date::{DatePart, DateSpec, TimePart};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Quick choices: what is shown, and the value. They are worked out when a search starts.
const QUICK: [(&str, &str); 9] = [
    ("Today", "today"),
    ("Yesterday", "today -1 day"),
    ("7 days ago", "today -7 days"),
    ("30 days ago", "today -30 days"),
    ("1 year ago", "today -1 year"),
    ("1 hour ago", "now -1 hour"),
    ("Start of week", "start of week"),
    ("Start of month", "start of month"),
    ("Start of year", "start of year"),
];

const UNITS: [&str; 5] = ["hour", "day", "week", "month", "year"];

/// What the popup shows, kept while it is open.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    /// The first day of the month in the calendar.
    month: Date,
    time: Time,
    /// "So long before the search": the number and the unit.
    count: u32,
    unit: usize,
}

/// The value for `count` units before the search.
fn ago(count: u32, unit: usize) -> String {
    let start = if unit == 0 { "now" } else { "today" };
    let plural = if count == 1 { "" } else { "s" };
    format!("{start} -{count} {}{plural}", UNITS[unit])
}

/// The count and unit of a value made by [`ago`].
fn read_ago(value: &str) -> Option<(u32, usize)> {
    let mut words = value.split_whitespace();
    let start = words.next()?;
    let count = words.next()?.strip_prefix('-')?.parse().ok()?;
    let unit = words.next()?.trim_end_matches('s');
    let unit = UNITS.iter().position(|u| *u == unit)?;
    let known = words.next().is_none() && (start == "now") == (unit == 0);
    (known && (start == "now" || start == "today")).then_some((count, unit))
}

/// The date and time of a value that names a fixed day.
fn fixed(value: &str) -> Option<(Date, Time)> {
    let spec = DateSpec::parse(value).ok()?;
    let DatePart::Fixed(date) = spec.date else {
        return None;
    };
    let time = match spec.time {
        Some(TimePart::Fixed(t)) => t,
        None | Some(TimePart::StartOfDay) => Time::midnight(),
        _ => return None,
    };
    spec.adjustments.is_empty().then_some((date, time))
}

/// How a value is shown on the button.
fn describe(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return "Any time".into();
    }
    if let Some((label, _)) = QUICK.iter().find(|q| q.1.eq_ignore_ascii_case(value)) {
        return (*label).into();
    }
    if let Some((count, unit)) = read_ago(value) {
        let plural = if count == 1 { "" } else { "s" };
        return format!("{count} {}{plural} ago", UNITS[unit]);
    }
    match fixed(value) {
        Some((d, t)) => {
            let month = &MONTHS[d.month() as usize - 1][..3];
            let day = format!("{} {month} {}", d.day(), d.year());
            if t == Time::midnight() {
                day
            } else {
                format!("{day}, {:02}:{:02}", t.hour(), t.minute())
            }
        }
        None => value.into(),
    }
}

fn write_fixed(date: Date, time: Time) -> String {
    if time == Time::midnight() {
        date.to_string()
    } else {
        format!("{date} {:02}:{:02}", time.hour(), time.minute())
    }
}

/// The first day in the calendar: the Monday on or before the first of the month.
fn first_cell(month: Date) -> Date {
    let back = i64::from(month.weekday().to_monday_zero_offset());
    month
        .checked_sub(jiff::Span::new().days(back))
        .unwrap_or(month)
}

/// A button showing the date; it opens the choices.
pub fn date_field(ui: &mut Ui, id: &str, value: &mut String, width: f32) {
    let text = describe(value);
    let mut label = RichText::new(text);
    if value.trim().is_empty() {
        label = label.weak();
    } else if DateSpec::parse(value).is_err() {
        label = label.color(ui.visuals().error_fg_color);
    }
    let button = ui
        .add(
            Button::new(label)
                .truncate()
                .right_text(RichText::new("⏷").weak())
                .min_size(vec2(width, CONTROL)),
        )
        .on_hover_text("Choose a date and time");
    let state = ui.scope_id().with(("date", id));
    if button.clicked() {
        // Begin with what is chosen, else with today.
        let (date, time) =
            fixed(value).unwrap_or((jiff::ZonedDateTime::now().date(), Time::midnight()));
        let (count, unit) = read_ago(value).unwrap_or((7, 1));
        let shown = Shown {
            month: date.first_of_month(),
            time,
            count,
            unit,
        };
        ui.data_mut(|d| d.insert_temp(state, shown));
    }
    egui::Popup::from_toggle_button_response(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let Some(mut shown) = ui.data(|d| d.get_temp::<Shown>(state)) else {
                ui.close();
                return;
            };
            choices(ui, value, &mut shown);
            ui.data_mut(|d| d.insert_temp(state, shown));
        });
}

/// The contents of the popup.
fn choices(ui: &mut Ui, value: &mut String, shown: &mut Shown) {
    const DAY: egui::Vec2 = vec2(46.0, 26.0);
    const GAP: f32 = 2.0;
    let width = 7.0 * DAY.x + 6.0 * GAP;
    ui.set_width(width);

    let chosen = fixed(value);
    let today = jiff::ZonedDateTime::now().date();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let mut go = 0i32;
        for (label, months, hint) in [("«", -12, "Previous year"), ("◀", -1, "Previous month")] {
            if ui
                .add(Button::new(label).min_size(DAY))
                .on_hover_text(hint)
                .clicked()
            {
                go = months;
            }
        }
        let title = format!(
            "{} {}",
            MONTHS[shown.month.month() as usize - 1],
            shown.month.year()
        );
        let middle = vec2(width - 4.0 * (DAY.x + GAP) - GAP, DAY.y);
        ui.add_sized(middle, egui::Label::new(RichText::new(title).strong()));
        for (label, months, hint) in [("▶", 1, "Next month"), ("»", 12, "Next year")] {
            if ui
                .add(Button::new(label).min_size(DAY))
                .on_hover_text(hint)
                .clicked()
            {
                go = months;
            }
        }
        if go != 0
            && let Ok(m) = shown.month.checked_add(jiff::Span::new().months(go))
            && (1900..=2200).contains(&m.year())
        {
            shown.month = m;
        }
    });

    egui::Grid::new("days")
        .spacing(vec2(GAP, GAP))
        .min_col_width(DAY.x)
        .show(ui, |ui| {
            for day in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                ui.add_sized(
                    vec2(DAY.x, 18.0),
                    egui::Label::new(RichText::new(day).small().weak()),
                );
            }
            ui.end_row();
            let mut day = first_cell(shown.month);
            for _ in 0..6 {
                for _ in 0..7 {
                    let mut text = RichText::new(day.day().to_string());
                    if day.month() != shown.month.month() {
                        text = text.weak();
                    }
                    if day == today {
                        text = text.strong().underline();
                    }
                    let is_chosen = chosen.is_some_and(|c| c.0 == day);
                    let cell = Button::selectable(is_chosen, text).min_size(DAY);
                    if ui.add(cell).clicked() {
                        *value = write_fixed(day, shown.time);
                        shown.month = day.first_of_month();
                    }
                    day = day.tomorrow().unwrap_or(day);
                }
                ui.end_row();
            }
        });

    ui.horizontal(|ui| {
        ui.add_enabled_ui(chosen.is_some(), |ui| {
            ui.label("At");
            let (mut hour, mut minute) = (shown.time.hour(), shown.time.minute());
            let two = |n: f64, _: std::ops::RangeInclusive<usize>| format!("{n:02.0}");
            let mut changed = ui
                .add(
                    DragValue::new(&mut hour)
                        .range(0..=23)
                        .speed(0.1)
                        .custom_formatter(two),
                )
                .on_hover_text("Hour: drag, or click and type")
                .changed();
            ui.label(":");
            changed |= ui
                .add(
                    DragValue::new(&mut minute)
                        .range(0..=59)
                        .speed(0.2)
                        .custom_formatter(two),
                )
                .on_hover_text("Minute: drag, or click and type")
                .changed();
            if changed && let Ok(time) = Time::new(hour, minute, 0, 0) {
                shown.time = time;
                if let Some((date, _)) = chosen {
                    *value = write_fixed(date, time);
                }
            }
        });
        if chosen.is_none() {
            ui.label(RichText::new("choose a day first").small().weak());
        }
    });

    ui.separator();
    ui.label(
        RichText::new("Counted from the time of the search:")
            .small()
            .weak(),
    );
    egui::Grid::new("quick")
        .spacing(vec2(GAP, GAP))
        .show(ui, |ui| {
            for row in QUICK.chunks(3) {
                for (label, quick) in row {
                    let active = value.trim().eq_ignore_ascii_case(quick);
                    let cell = vec2((width - 2.0 * GAP) / 3.0, DAY.y);
                    let button = Button::selectable(active, *label).min_size(cell);
                    if ui.add(button).clicked() {
                        *value = (*quick).into();
                    }
                }
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut changed = ui
            .add(DragValue::new(&mut shown.count).range(1..=9999).speed(0.1))
            .on_hover_text("Drag, or click and type")
            .changed();
        let active = read_ago(value).is_some();
        for (i, unit) in UNITS.iter().enumerate() {
            let plural = if shown.count == 1 { "" } else { "s" };
            let label = RichText::new(format!("{unit}{plural}")).small();
            if ui
                .selectable_label(active && shown.unit == i, label)
                .clicked()
            {
                shown.unit = i;
                changed = true;
            }
        }
        ui.label(RichText::new("ago").small());
        if changed {
            *value = ago(shown.count, shown.unit);
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Done").clicked() {
            ui.close();
        }
        if ui.button("Any time").clicked() {
            value.clear();
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn values_are_understood_and_shown() {
        for (value, shown) in [
            ("", "Any time"),
            ("today", "Today"),
            ("today -7 days", "7 days ago"),
            ("today -1 month", "1 month ago"),
            ("now -3 hours", "3 hours ago"),
            ("2026-12-21", "21 Dec 2026"),
            ("2026-12-21 14:05", "21 Dec 2026, 14:05"),
            // Values from the command line that the calendar can't show stay as they are.
            ("start of month +3 days", "start of month +3 days"),
        ] {
            assert_eq!(describe(value), shown, "{value}");
            assert!(
                value.is_empty() || DateSpec::parse(value).is_ok(),
                "{value}"
            );
        }
        for (_, value) in QUICK {
            assert!(DateSpec::parse(value).is_ok(), "{value}");
        }
        for unit in 0..UNITS.len() {
            for count in [1, 12] {
                let value = ago(count, unit);
                assert!(DateSpec::parse(&value).is_ok(), "{value}");
                assert_eq!(read_ago(&value), Some((count, unit)));
            }
        }
    }

    #[test]
    fn calendar_starts_on_a_monday() {
        assert_eq!(first_cell(date(2026, 12, 1)), date(2026, 11, 30));
        assert_eq!(first_cell(date(2027, 2, 1)), date(2027, 2, 1));
        assert_eq!(first_cell(date(2026, 11, 1)), date(2026, 10, 26));
    }

    #[test]
    fn chosen_days_are_read_back() {
        let time = Time::constant(9, 5, 0, 0);
        let day = date(2024, 2, 29);
        assert_eq!(fixed(&write_fixed(day, time)), Some((day, time)));
        let all_day = write_fixed(day, Time::midnight());
        assert_eq!(fixed(&all_day), Some((day, Time::midnight())));
    }
}
