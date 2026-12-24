use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::fuzzy::normalize;
use crate::js;
use crate::json::{self, Node, Scalar};
use crate::ui::{Cell, Row, Ui};

/// Stored instead of a zone name so the entry follows the device when it travels.
pub const LOCAL: &str = "local";

pub const DEFAULT_ZONES: [&str; 5] = [LOCAL, "UTC", "America/Lima", "Europe/Madrid", "America/New_York"];

/// Every selectable zone. Zones that this system does not know are left out.
static ZONES: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../../data/zones.txt").lines().filter(|zone| is_valid(zone)).collect());

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64)
}

pub fn local_zone() -> String {
    TimeZone::system().iana_name().map_or_else(|| "UTC".into(), str::to_owned)
}

fn is_valid(zone: &str) -> bool {
    zone == "UTC" || (zone.contains('/') && TimeZone::get(zone).is_ok())
}

/// Removes unknown zones and those that resolve to one already in the list.
pub fn clean_zones<'a>(zones: impl IntoIterator<Item = &'a str>, local: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut is_new = |zone: &str| (zone == LOCAL || is_valid(zone)) && seen.insert(if zone == LOCAL { local.to_owned() } else { zone.to_owned() });
    zones.into_iter().filter(|zone| is_new(zone)).map(str::to_owned).collect()
}

/// Reads the saved list; anything missing or corrupt yields the defaults.
pub fn load_zones(saved: Option<&str>, local: &str) -> Vec<String> {
    match saved.map(json::parse) {
        Some(Ok(Node::Array(items))) => {
            let name = |item: &Node| match item {
                Node::Literal(raw) => match json::scalar(raw) {
                    Scalar::String(name) => Some(name),
                    _ => None,
                },
                _ => None,
            };
            let names: Vec<String> = items.iter().filter_map(name).collect();
            clean_zones(names.iter().map(String::as_str), local)
        }
        _ => clean_zones(DEFAULT_ZONES, local),
    }
}

fn save_zones(ui: &Ui, zones: &[String]) {
    let list = Node::Array(zones.iter().map(|zone| Node::string(zone)).collect());
    ui.env.set_setting("zones", &json::stringify(&list, json::MINIFIED));
}

fn wall_clock(zone: &str, now: i64) -> jiff::ZonedDateTime {
    let zone = if zone == "UTC" { TimeZone::UTC } else { TimeZone::get(zone).unwrap_or(TimeZone::UTC) };
    Timestamp::from_millisecond(now).unwrap_or_default().to_zoned_datetime(zone)
}

pub fn offset_minutes(zone: &str, now: i64) -> i32 {
    (f64::from(wall_clock(zone, now).offset().seconds()) / 60.0).round() as i32
}

pub fn format_offset(minutes: i32) -> String {
    let abs = minutes.abs();
    format!("UTC{}{:02}:{:02}", if minutes < 0 { '−' } else { '+' }, abs / 60, abs % 60)
}

/// Difference to the local zone, such as "+5 h 30 min".
pub fn format_difference(minutes: i32) -> String {
    let abs = minutes.abs();
    let parts = match (abs / 60, abs % 60) {
        (0, 0) => return "misma hora".into(),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    };
    format!("{}{parts}", if minutes < 0 { '−' } else { '+' })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reading {
    pub time: String,
    pub date: String,
    pub offset: String,
    pub difference: String,
}

pub fn read_clock(zone: &str, local: &str, now: i64) -> Reading {
    const DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
    const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"];
    let wall = wall_clock(zone, now);
    let offset = offset_minutes(zone, now);
    let day = DAYS[wall.weekday().to_monday_zero_offset() as usize];
    Reading {
        time: format!("{:02}:{:02}:{:02}", wall.hour(), wall.minute(), wall.second()),
        date: format!("{day}, {} {} {}", wall.day(), MONTHS[wall.month() as usize - 1], wall.year()),
        offset: format_offset(offset),
        difference: format_difference(offset - offset_minutes(local, now)),
    }
}

/// "America/Argentina/Buenos_Aires" gives "Buenos Aires" and "America / Argentina".
pub fn zone_label(zone: &str) -> (String, String) {
    let zone = zone.replace('_', " ");
    match zone.rsplit_once('/') {
        Some((region, city)) => (city.into(), region.replace('/', " / ")),
        None => (zone, String::new()),
    }
}

pub fn search_zones(zones: &[&'static str], query: &str, limit: usize) -> Vec<&'static str> {
    let query = normalize(query);
    let words: Vec<&str> = query.split(|c| js::is_space(c) || c == '_' || c == '/').filter(|word| !word.is_empty()).collect();
    let is_match = |zone: &&&'static str| {
        let text = normalize(&zone.replace(['_', '/'], " "));
        words.iter().all(|word| text.contains(word))
    };
    let mut matches: Vec<&'static str> = zones.iter().filter(is_match).copied().collect();
    // Zones whose city starts with the query go first.
    if let Some(first) = words.first() {
        matches.sort_by_key(|zone| !normalize(&zone_label(zone).0).starts_with(first));
    }
    matches.truncate(limit);
    matches
}

pub fn show(ui: &mut Ui) {
    let now = now();
    let local = local_zone();
    let mut zones = load_zones(ui.env.setting("zones").as_deref(), &local);
    let resolve = |zone: &str| if zone == LOCAL { local.clone() } else { zone.to_owned() };
    let find = |zones: &[String], query: &str| -> Vec<&'static str> {
        let shown: HashSet<String> = zones.iter().map(|zone| resolve(zone)).collect();
        if js::is_blank(query) { Vec::new() } else { search_zones(&ZONES, query, 50).into_iter().filter(|zone| !shown.contains(*zone)).collect() }
    };
    let first = || find(&zones, &ui.text("search")).first().map(|zone| (*zone).to_owned());
    let added = if ui.clicked("search:enter") { first() } else { ui.clicked_with("add:") };
    if let Some(zone) = added {
        zones.push(if zone == local { LOCAL.into() } else { zone });
        save_zones(ui, &zones);
        ui.set_text("search", "");
    } else if let Some(zone) = ui.clicked_with("remove:") {
        zones.retain(|other| *other != zone);
        save_zones(ui, &zones);
    } else if ui.clicked("reset") {
        zones = clean_zones(DEFAULT_ZONES, &local);
        save_zones(ui, &zones);
    }

    ui.query("search", "Agregar zona").placeholder("Ciudad o región, por ejemplo Tokyo");
    let query = ui.text("search");
    if !js::is_blank(&query) {
        let matches = find(&zones, &query);
        if matches.is_empty() {
            ui.note("Ninguna zona sin agregar coincide. Los nombres están en inglés, como «London».");
        } else {
            let row = |zone: &&'static str| {
                let (city, region) = zone_label(zone);
                let add = Cell { button: format!("add:{zone}"), ..Cell::new("Agregar") };
                Row::from(vec![Cell::new(city).note(region), Cell::mono(format_offset(offset_minutes(zone, now))), add])
            };
            ui.table("matches", &[], &[1.0, 90.0, 90.0], matches.iter().map(row).collect());
        }
    }
    if zones.is_empty() {
        ui.note("No hay zonas en la lista.");
    } else {
        let row = |zone: &String| {
            let id = resolve(zone);
            let (city, region) = zone_label(&id);
            let reading = read_clock(&id, &local, now);
            let place = [&*region, if zone == LOCAL { "hora local" } else { "" }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
            let difference = if id == local { String::new() } else { format!(", {}", reading.difference) };
            let remove = Cell { button: format!("remove:{zone}"), ..Cell::new(format!("Quitar {city}")) };
            Row::from(vec![Cell::bold(city).note(place), Cell::mono(reading.time), Cell::new(reading.date).note(format!("{}{difference}", reading.offset)), remove])
        };
        ui.clocks("clocks", zones.iter().map(row).collect());
    }
    ui.flow(|ui| {
        ui.button("reset", "Restablecer zonas", "");
    });
    // Just after each second starts.
    ui.refresh_after(Duration::from_millis(1000 - now.rem_euclid(1000) as u64));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    /// Milliseconds of a UTC date.
    fn utc(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn follows_daylight_saving_time() {
        let (winter, summer) = (utc("2026-01-15T12:00:00.999Z"), utc("2026-07-15T12:00:00Z"));
        for (zone, now, minutes) in [
            ("Europe/Madrid", winter, 60),
            ("Europe/Madrid", summer, 120),
            ("America/New_York", winter, -300),
            ("America/New_York", summer, -240),
            ("UTC", winter, 0),
            ("Asia/Kathmandu", winter, 345),
        ] {
            assert_eq!(offset_minutes(zone, now), minutes, "{zone}");
        }
    }

    #[test]
    fn formats_offsets_and_differences() {
        assert_eq!([345, -210, 0].map(format_offset), ["UTC+05:45", "UTC−03:30", "UTC+00:00"]);
        assert_eq!([0, 645, -300, -30].map(format_difference), ["misma hora", "+10 h 45 min", "−5 h", "−30 min"]);
    }

    #[test]
    fn shows_time_date_and_difference_also_across_midnight() {
        let now = utc("2026-12-31T23:05:09Z");
        let lima = read_clock("America/Lima", "America/Lima", now);
        assert_eq!((&*lima.time, &*lima.offset, &*lima.difference), ("18:05:09", "UTC−05:00", "misma hora"));
        let tokyo = read_clock("Asia/Tokyo", "America/Lima", now);
        assert_eq!((&*tokyo.time, &*tokyo.difference, &*tokyo.date), ("08:05:09", "+14 h", "vie, 1 ene 2027"));
        assert_eq!(read_clock("UTC", "UTC", utc("2026-01-01T00:00:00Z")).time, "00:00:00");
    }

    #[test]
    fn starts_with_the_defaults_without_repeating_the_local_zone() {
        assert_eq!(load_zones(None, "Asia/Tokyo"), DEFAULT_ZONES);
        assert_eq!(load_zones(None, "America/Lima"), ["local", "UTC", "Europe/Madrid", "America/New_York"]);
        assert!(!load_zones(None, "UTC").contains(&"UTC".to_owned()));
    }

    #[test]
    fn restores_a_saved_list_and_survives_corrupt_data() {
        assert_eq!(load_zones(Some(r#"["Asia/Tokyo"]"#), "UTC"), ["Asia/Tokyo"]);
        assert_eq!(load_zones(Some("[]"), "UTC"), [""; 0]);
        assert_eq!(load_zones(Some("{oops"), "Asia/Tokyo"), DEFAULT_ZONES);
        assert_eq!(load_zones(Some(r#"{"a":1}"#), "Asia/Tokyo"), DEFAULT_ZONES);
        assert_eq!(load_zones(Some(r#"["Mars/Base",3,null,"UTC","UTC"]"#), "Asia/Tokyo"), ["UTC"]);
    }

    #[test]
    fn offers_every_zone_once_including_utc() {
        assert!(ZONES.contains(&"UTC") && ZONES.contains(&"America/Lima") && ZONES.len() > 400);
        assert_eq!(ZONES.iter().collect::<HashSet<_>>().len(), ZONES.len());
    }

    #[test]
    fn searches_by_city_or_region() {
        assert_eq!(search_zones(&ZONES, "new york", 50), ["America/New_York"]);
        assert_eq!(search_zones(&ZONES, "BOGOTÁ", 50), ["America/Bogota"]);
        assert_eq!(search_zones(&ZONES, "lima", 50)[0], "America/Lima");
        assert!(search_zones(&ZONES, "nada-de-esto", 50).is_empty());
        assert_eq!(search_zones(&ZONES, "", 10).len(), 10);
    }

    #[test]
    fn labels_zones() {
        assert_eq!(zone_label("America/Argentina/Buenos_Aires"), ("Buenos Aires".into(), "America / Argentina".into()));
        assert_eq!(zone_label("UTC"), ("UTC".into(), String::new()));
    }

    #[test]
    fn refreshes_each_second_and_offers_what_is_searched() {
        let mut tool = Driver::new(show);
        assert!(tool.view.refresh.unwrap() <= Duration::from_secs(1));
        tool.type_in("search", "tokyo");
        assert_eq!(tool.view.find("matches").unwrap().rows.len(), 1);
        tool.press("search:enter");
        assert_eq!(&*tool.view.find("search").unwrap().text, "");
    }
}
