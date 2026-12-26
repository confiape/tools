use std::time::Duration;

use jiff::civil::Date;
use jiff::{ToSpan, ZonedDateTime};

use crate::ui::{Cell, Row, Tone, Ui};

const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
const MONTHS: [&str; 12] =
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];

/// First year with the holidays of the Decreto Legislativo 713, of November 1991.
const FIRST_YEAR: i16 = 1992;
/// Years that can be seen.
const YEARS: std::ops::RangeInclusive<i16> = 1900..=2199;

#[derive(Debug, Clone, Copy)]
enum When {
    /// Month and day.
    Fixed(i8, i8),
    /// Days from Easter Sunday.
    Easter(i32),
}

struct Holiday {
    when: When,
    name: &'static str,
    /// First and last year. If a law moves it, end this one and add another, so the past stays as it was.
    from: i16,
    until: i16,
}

const fn holiday(when: When, name: &'static str) -> Holiday {
    Holiday { when, name, from: FIRST_YEAR, until: i16::MAX }
}

/// National holidays of Peru: article 6 of the Decreto Legislativo 713 and the laws that changed it, in the order of the year.
const HOLIDAYS: &[Holiday] = &[
    holiday(When::Fixed(1, 1), "Año Nuevo"),
    holiday(When::Easter(-3), "Jueves Santo"),
    holiday(When::Easter(-2), "Viernes Santo"),
    holiday(When::Fixed(5, 1), "Día del Trabajo"),
    // Ley 31788, published on June 15, 2023, when the day had passed.
    Holiday { from: 2024, ..holiday(When::Fixed(6, 7), "Batalla de Arica y Día de la Bandera") },
    holiday(When::Fixed(6, 29), "San Pedro y San Pablo"),
    // Ley 31822, of July 2023.
    Holiday { from: 2023, ..holiday(When::Fixed(7, 23), "Día de la Fuerza Aérea del Perú") },
    holiday(When::Fixed(7, 28), "Fiestas Patrias"),
    holiday(When::Fixed(7, 29), "Fiestas Patrias"),
    // Ley 31530, published on July 26, 2022.
    Holiday { from: 2022, ..holiday(When::Fixed(8, 6), "Batalla de Junín") },
    holiday(When::Fixed(8, 30), "Santa Rosa de Lima"),
    holiday(When::Fixed(10, 8), "Combate de Angamos"),
    holiday(When::Fixed(11, 1), "Todos los Santos"),
    holiday(When::Fixed(12, 8), "Inmaculada Concepción"),
    // Ley 31381, published on December 31, 2021.
    Holiday { from: 2022, ..holiday(When::Fixed(12, 9), "Batalla de Ayacucho") },
    holiday(When::Fixed(12, 25), "Navidad"),
];

/// Easter Sunday in the Gregorian calendar, with the method of Meeus, Jones and Butcher.
fn easter(year: i16) -> Date {
    let year = i32::from(year);
    let (a, b, c) = (year % 19, year / 100, year % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let sum = h + l - 7 * m + 114;
    jiff::civil::date(year as i16, (sum / 31) as i8, (sum % 31 + 1) as i8)
}

/// Holidays of a month, in order.
pub fn holidays(year: i16, month: i8) -> Vec<(Date, &'static str)> {
    let date = |holiday: &Holiday| match holiday.when {
        When::Fixed(month, day) => jiff::civil::date(year, month, day),
        When::Easter(days) => easter(year).saturating_add(days.days()),
    };
    let known = HOLIDAYS.iter().filter(|holiday| (holiday.from..=holiday.until).contains(&year));
    let mut found: Vec<_> = known.map(|holiday| (date(holiday), holiday.name)).filter(|(date, _)| date.month() == month).collect();
    found.sort_by_key(|(date, _)| *date);
    found
}

fn weekday(date: Date) -> &'static str {
    DAYS[date.weekday().to_monday_zero_offset() as usize]
}

/// Three letters, which also fit in a phone.
fn short(day: &str) -> &str {
    day.char_indices().nth(3).map_or(day, |(end, _)| &day[..end])
}

fn month_name(date: Date) -> &'static str {
    MONTHS[date.month() as usize - 1]
}

/// The weeks from Monday, with empty cells out of the month.
fn weeks(first: Date, today: Date, holidays: &[(Date, &str)]) -> Vec<Row> {
    let mut cells = vec![Cell::default(); first.weekday().to_monday_zero_offset() as usize];
    for day in 1..=first.days_in_month() {
        let date = jiff::civil::date(first.year(), first.month(), day);
        let names: Vec<&str> = holidays.iter().filter(|(known, _)| *known == date).map(|(_, name)| *name).collect();
        let mut note = format!("{} {day} de {}", weekday(date), month_name(date));
        if date == today {
            note.push_str(", hoy");
        }
        if !names.is_empty() {
            note.push_str(&format!(", feriado: {}", names.join(" y ")));
        }
        let tone = if names.is_empty() { Tone::Normal } else { Tone::Danger };
        cells.push(Cell { bold: date == today, ..Cell::new(day.to_string()).note(note).tone(tone) });
    }
    cells.resize(cells.len().next_multiple_of(7), Cell::default());
    cells.chunks(7).map(|week| Row::from(week.to_vec())).collect()
}

/// Months from the year 0, to move between them.
fn month_number(date: Date) -> i32 {
    i32::from(date.year()) * 12 + i32::from(date.month()) - 1
}

fn draw(ui: &mut Ui, today: Date) {
    let current = month_number(today);
    let limits = (i32::from(*YEARS.start()) * 12, i32::from(*YEARS.end()) * 12 + 11);
    // None follows today, also when the month ends with the tool open.
    let mut chosen: Option<i32> = ui.state();
    let month = chosen.unwrap_or(current);
    if ui.clicked("previous") {
        chosen = Some((month - 1).max(limits.0));
    } else if ui.clicked("next") {
        chosen = Some((month + 1).min(limits.1));
    } else if ui.clicked("today") {
        chosen = None;
    }
    let month = chosen.unwrap_or(current);
    let first = jiff::civil::date((month / 12) as i16, (month % 12 + 1) as i8, 1);
    let holidays = holidays(first.year(), first.month());

    ui.flow(|ui| {
        ui.button("previous", "Anterior", "").disabled(month <= limits.0);
        ui.button("today", "Hoy", "").disabled(month == current);
        ui.button("next", "Siguiente", "").disabled(month >= limits.1);
    });
    let title = format!("{} de {}", month_name(first), first.year());
    ui.month("month", &title, &DAYS.map(short), weeks(first, today, &holidays));
    if first.year() < FIRST_YEAR {
        ui.note(&format!("Antes de {FIRST_YEAR} los feriados eran otros, y aquí no están."));
    } else {
        if holidays.is_empty() {
            ui.note("Este mes no tiene feriados nacionales.");
        } else {
            let row = |(date, name): &(Date, &str)| Row::from(vec![Cell::new(format!("{} {}", weekday(*date), date.day())).tone(Tone::Danger), Cell::new(*name)]);
            ui.table("holidays", &["Feriados", ""], &[120.0, 1.0], holidays.iter().map(row).collect());
        }
        ui.note("Feriados nacionales del Perú según la ley vigente. No están los días no laborables que decreta el Gobierno cada año, ni los feriados regionales.");
    }
    ui.keep(chosen);
}

pub fn show(ui: &mut Ui) {
    let now = ZonedDateTime::now();
    draw(ui, now.date());
    // At midnight, today is another day. Not in one go, because a suspended device does not count the time.
    let midnight = now.tomorrow().and_then(|day| day.start_of_day()).map_or(3600, |midnight| midnight.timestamp().as_second() - now.timestamp().as_second());
    ui.refresh_after(Duration::from_secs(midnight.clamp(1, 600) as u64));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Driver, Kind};
    use jiff::civil::date;

    fn days(year: i16, month: i8) -> Vec<i8> {
        holidays(year, month).iter().map(|(date, _)| date.day()).collect()
    }

    #[test]
    fn finds_easter() {
        for (year, month, day) in [(1900, 4, 15), (1961, 4, 2), (1999, 4, 4), (2000, 4, 23), (2008, 3, 23), (2024, 3, 31), (2025, 4, 20), (2026, 4, 5), (2027, 3, 28), (2038, 4, 25), (2076, 4, 19)] {
            assert_eq!(easter(year), date(year, month, day));
        }
        for year in YEARS {
            let easter = easter(year);
            assert_eq!(weekday(easter), "domingo");
            assert!((date(year, 3, 22)..=date(year, 4, 25)).contains(&easter), "{easter}");
        }
    }

    #[test]
    fn has_the_holidays_of_the_law() {
        let of_year = |year| (1..=12).map(|month| days(year, month)).collect::<Vec<_>>();
        let none = Vec::<i8>::new;
        assert_eq!(of_year(2026), [vec![1], none(), none(), vec![2, 3], vec![1], vec![7, 29], vec![23, 28, 29], vec![6, 30], none(), vec![8], vec![1], vec![8, 9, 25]]);
        assert_eq!(days(2027, 3), [25, 26]);
        // The two days in different months.
        assert_eq!((days(2010, 3), days(2010, 4)), (vec![], vec![1, 2]));
        assert_eq!((days(2018, 3), days(2018, 4)), (vec![29, 30], vec![]));
        assert_eq!((days(2021, 4), days(2029, 3)), (vec![1, 2], vec![29, 30]));
    }

    #[test]
    fn the_new_ones_start_with_their_law() {
        for (month, day, first) in [(6, 7, 2024), (7, 23, 2023), (8, 6, 2022), (12, 9, 2022)] {
            assert!(!days(first - 1, month).contains(&day) && days(first, month).contains(&day), "{day}/{month}");
        }
        assert_eq!((1..=12).map(|month| days(2021, month).len()).sum::<usize>(), 12);
        assert_eq!((1..=12).map(|month| days(2024, month).len()).sum::<usize>(), 16);
        assert!((1..=12).all(|month| days(1991, month).is_empty()));
    }

    #[test]
    fn weeks_start_on_monday() {
        for (year, month, before, rows) in [(2026, 7, 2, 5), (2026, 2, 6, 5), (2027, 2, 0, 4), (2026, 8, 5, 6), (2024, 2, 3, 5)] {
            let first = date(year, month, 1);
            let weeks = weeks(first, date(2000, 1, 1), &[]);
            let cells: Vec<&str> = weeks.iter().flat_map(|week| &week.cells).map(|cell| cell.text.as_str()).collect();
            assert_eq!((weeks.len(), cells.len()), (rows, rows * 7));
            assert_eq!(cells.iter().position(|text| *text == "1"), Some(before));
            assert_eq!(cells.iter().filter(|text| !text.is_empty()).count(), first.days_in_month() as usize);
        }
    }

    #[test]
    fn marks_today_and_the_holidays() {
        let tool = Driver::new(|ui| draw(ui, date(2026, 7, 28)));
        let month = tool.view.find("month").unwrap();
        assert_eq!((month.kind, &*month.label), (Kind::Month, "julio de 2026"));
        let marked: Vec<_> = month.rows.iter().flat_map(|row| &row.cells).filter(|cell| cell.bold || cell.tone != Tone::Normal).map(|cell| (&*cell.note, cell.bold)).collect();
        assert_eq!(
            marked,
            [
                ("jueves 23 de julio, feriado: Día de la Fuerza Aérea del Perú", false),
                ("martes 28 de julio, hoy, feriado: Fiestas Patrias", true),
                ("miércoles 29 de julio, feriado: Fiestas Patrias", false)
            ]
        );
        let list: Vec<_> = tool.view.find("holidays").unwrap().rows.iter().map(|row| (&*row.cells[0].text, &*row.cells[1].text)).collect();
        assert_eq!(list, [("jueves 23", "Día de la Fuerza Aérea del Perú"), ("martes 28", "Fiestas Patrias"), ("miércoles 29", "Fiestas Patrias")]);
    }

    #[test]
    fn moves_between_months() {
        let mut tool = Driver::new(|ui| draw(ui, date(2026, 12, 26)));
        let title = |tool: &Driver| tool.view.find("month").unwrap().label.clone();
        assert!(tool.view.find("today").unwrap().disabled);
        assert_eq!(title(tool.click("next")), "enero de 2027");
        assert_eq!(title(tool.click("next")), "febrero de 2027");
        assert!(tool.view.find("holidays").is_none());
        assert_eq!(title(tool.click("today")), "diciembre de 2026");
        assert_eq!(title(tool.click("previous")), "noviembre de 2026");
        for _ in 0..12 {
            tool.click("previous");
        }
        assert_eq!(title(&tool), "noviembre de 2025");
    }

    #[test]
    fn stops_at_the_limits() {
        let mut tool = Driver::new(|ui| draw(ui, date(1900, 1, 5)));
        assert!(tool.view.find("previous").unwrap().disabled);
        assert!(tool.press("previous").view.find("month").unwrap().label.ends_with("1900"));
        let mut tool = Driver::new(|ui| draw(ui, date(2199, 12, 5)));
        assert!(tool.view.find("next").unwrap().disabled);
        assert!(tool.press("next").view.find("month").unwrap().label.ends_with("2199"));
    }

    #[test]
    fn looks_again_when_the_day_changes() {
        let tool = Driver::new(show);
        assert!(tool.view.refresh.unwrap() <= Duration::from_secs(600));
    }
}
