use std::sync::LazyLock;

use crate::fuzzy::normalize;
use crate::js;
use crate::ui::{Cell, Tone, Ui};

#[derive(Debug, PartialEq, Eq)]
pub struct Status {
    pub code: u16,
    pub name: &'static str,
    /// What it means, in one or two sentences.
    pub meaning: &'static str,
    /// What to check or how to use it. Can be empty.
    pub tip: &'static str,
    /// Who uses it, when it is not in the IANA registry.
    pub unofficial: &'static str,
}

const CLASSES: [&str; 5] = ["Informativos", "Éxito", "Redirecciones", "Errores del cliente", "Errores del servidor"];

/// One status in each line, with its fields separated by tabs.
pub static STATUSES: LazyLock<Vec<Status>> = LazyLock::new(|| {
    let lines = include_str!("../../data/http.txt").lines();
    let read = |line: &'static str| {
        let mut parts = line.split('\t');
        let code = parts.next()?.parse().ok()?;
        Some(Status { code, name: parts.next()?, meaning: parts.next()?, tip: parts.next()?, unofficial: parts.next()? })
    };
    lines.filter_map(read).collect()
});

fn class(status: &Status) -> usize {
    usize::from(status.code / 100) - 1
}

/// Every word has to appear. "4", "40" and "4xx" match codes that start that way.
pub fn search(query: &str) -> Vec<&'static Status> {
    let query = normalize(query);
    let words: Vec<&str> = query.split(js::is_space).filter(|word| !word.is_empty()).collect();
    if words.is_empty() {
        return STATUSES.iter().collect();
    }
    let mut found: Vec<(bool, &Status)> = Vec::new();
    for status in STATUSES.iter() {
        let all_in = |text: &str| words.iter().all(|word| matches_code(status.code, word) || text.contains(word));
        if all_in(&normalize(status.name)) {
            found.push((false, status));
        } else if all_in(&normalize(&format!("{} {} {} {} {}", status.name, CLASSES[class(status)], status.meaning, status.tip, status.unofficial))) {
            found.push((true, status));
        }
    }
    // By code inside each group, as they already were.
    found.sort_by_key(|(only_in_text, _)| *only_in_text);
    found.into_iter().map(|(_, status)| status).collect()
}

fn matches_code(code: u16, word: &str) -> bool {
    let digits = word.trim_end_matches('x');
    word.len() <= 3 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && matches!(word.as_bytes()[0], b'1'..=b'5') && code.to_string().starts_with(digits)
}

pub fn show(ui: &mut Ui) {
    ui.input("query", "", 0).placeholder("404, 5xx, redirección, tiempo de espera…").label = "Buscar código HTTP".into();
    let query = ui.text("query");
    let found = search(&query);
    // While searching, the best match goes first, so the groups would only get in the way.
    if js::is_blank(&query) {
        for (at, name) in CLASSES.iter().enumerate() {
            ui.heading(&format!("{}xx: {name}", at + 1));
            show_list(ui, &format!("class:{at}"), found.iter().copied().filter(|status| class(status) == at));
        }
    } else if found.is_empty() {
        ui.note(&format!("No hay ningún código para «{query}»."));
    } else {
        show_list(ui, "found", found.into_iter());
    }
}

fn show_list(ui: &mut Ui, id: &str, list: impl Iterator<Item = &'static Status>) {
    let rows = list.map(|status| {
        let tone = [Tone::Normal, Tone::Accent, Tone::Normal, Tone::Warning, Tone::Danger][class(status)];
        let origin = if status.unofficial.is_empty() { String::new() } else { format!("  ({}, no estándar)", status.unofficial) };
        let code = Cell { mono: true, ..Cell::bold(status.code.to_string()).tone(tone) };
        let mut text = Cell::bold(format!("{}{origin}", status.name)).note(status.meaning);
        text.extra = status.tip.into();
        vec![code, text].into()
    });
    let rows = rows.collect();
    ui.table(id, &[], &[42.0, 1.0], rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(query: &str) -> Vec<u16> {
        search(query).iter().map(|status| status.code).collect()
    }

    #[test]
    fn finds_by_code_or_by_its_beginning() {
        assert_eq!(codes("404"), [404]);
        assert_eq!(codes("50"), [500, 501, 502, 503, 504, 505, 506, 507, 508]);
        assert_eq!(codes("3xx"), [300, 301, 302, 303, 304, 305, 307, 308]);
        assert_eq!(codes("").len(), STATUSES.len());
    }

    #[test]
    fn finds_by_name_first_then_by_meaning_without_accents() {
        assert_eq!(codes("not found")[0], 404);
        assert!(codes("redireccion permanente").contains(&308));
        assert_eq!(codes("VALIDACIÓN"), [422]);
        assert_eq!(codes("cloudflare 52").len(), 7);
        assert!([301, 302, 303, 307, 308].iter().all(|code| codes("redireccion").contains(code)));
        assert!(codes("zzz").is_empty());
    }

    #[test]
    fn has_every_registered_code_once_and_in_order() {
        assert!(STATUSES.is_sorted_by(|a, b| a.code < b.code));
        assert_eq!(STATUSES.len(), include_str!("../../data/http.txt").lines().count());
        // The list of Node, without 509, which was never registered.
        let node = [
            100, 101, 102, 103, 200, 201, 202, 203, 204, 205, 206, 207, 208, 226, 300, 301, 302, 303, 304, 305, 307, 308, 400, 401, 402, 403, 404, 405, 406, 407, 408, 409, 410, 411, 412, 413, 414, 415, 416, 417, 418, 421, 422, 423,
            424, 425, 426, 428, 429, 431, 451, 500, 501, 502, 503, 504, 505, 506, 507, 508, 510, 511,
        ];
        assert!(node.iter().all(|code| STATUSES.iter().any(|status| status.code == *code)));
    }
}
