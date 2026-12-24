use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::text::group;
use crate::ui::Ui;
use crate::{collate, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    None,
    Natural,
    Text,
    Number,
    Length,
    Reverse,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub trim: bool,
    pub remove_blank: bool,
    pub dedupe: bool,
    /// Applies to sorting and to finding duplicates.
    pub ignore_case: bool,
    pub order: Order,
    pub descending: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Processed {
    pub output: String,
    pub before: usize,
    pub after: usize,
}

/// First number of the line. Reads "1.5" and "1,5", but not thousands separators.
pub fn first_number(line: &str) -> Option<f64> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?[0-9]+(?:[.,][0-9]+)?(?:[eE][+-]?[0-9]+)?").unwrap());
    NUMBER.find(line)?.as_str().replacen(',', ".", 1).parse().ok()
}

/// Applies, in this order: trim, remove blanks, remove duplicates and sort.
pub fn process_lines(text: &str, options: Options) -> Processed {
    if text.is_empty() {
        return Processed { output: String::new(), before: 0, after: 0 };
    }
    let mut lines = js::lines(text);
    let ending = lines.len() > 1 && lines.last() == Some(&"");
    if ending {
        lines.pop();
    }
    let before = lines.len();
    let key = |line: &str| if options.ignore_case { line.to_lowercase() } else { line.to_owned() };
    if options.trim {
        lines.iter_mut().for_each(|line| *line = js::trim(line));
    }
    if options.remove_blank {
        lines.retain(|line| !js::is_blank(line));
    }
    if options.dedupe {
        let mut seen = HashSet::new();
        lines.retain(|line| seen.insert(key(line)));
    }
    let descending = options.descending;
    match options.order {
        Order::None => {}
        Order::Reverse => lines.reverse(),
        Order::Natural => sort(&mut lines, descending, |line| collate::key(line, options.ignore_case), Ord::cmp),
        Order::Text => sort(&mut lines, descending, key, |a, b| js::compare(a, b)),
        Order::Length => sort(&mut lines, descending, |line| line.chars().count(), Ord::cmp),
        Order::Number => {
            // Lines without a number go last in both directions.
            let missing = if descending { f64::NEG_INFINITY } else { f64::INFINITY };
            sort(&mut lines, descending, |line| first_number(line).unwrap_or(missing), |a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        }
    }
    let mut output = lines.join("\n");
    if ending && !lines.is_empty() {
        output.push('\n');
    }
    Processed { output, before, after: lines.len() }
}

/// Stable in both directions: equal lines keep their order.
fn sort<K>(lines: &mut Vec<&str>, descending: bool, key: impl Fn(&str) -> K, compare: impl Fn(&K, &K) -> Ordering) {
    let mut keyed: Vec<(K, &str)> = lines.iter().map(|line| (key(line), *line)).collect();
    keyed.sort_by(|a, b| if descending { compare(&b.0, &a.0) } else { compare(&a.0, &b.0) });
    *lines = keyed.into_iter().map(|(_, line)| line).collect();
}

const ORDERS: [(Order, &str); 6] = [
    (Order::None, "Sin ordenar"),
    (Order::Natural, "Alfabético (item9, item10)"),
    (Order::Text, "Por código de carácter"),
    (Order::Number, "Por el primer número"),
    (Order::Length, "Por longitud"),
    (Order::Reverse, "Al revés de como están"),
];

pub fn show(ui: &mut Ui) {
    ui.default_choice("order", 1);
    let options = ui.flow(|ui| {
        let order = ORDERS[ui.select("order", "Orden", &ORDERS.map(|(_, name)| name))].0;
        Options {
            order,
            descending: ui.check_if("descending", "Descendente", false, !matches!(order, Order::None | Order::Reverse)),
            dedupe: ui.check("dedupe", "Quitar repetidas", true),
            ignore_case: ui.check("ignore-case", "Ignorar mayúsculas", false),
            remove_blank: ui.check("blank", "Quitar vacías", true),
            trim: ui.check("trim", "Recortar espacios", false),
        }
    });
    let Processed { output, before, after } = process_lines(&ui.text("source"), options);
    ui.split(|ui| {
        ui.panel("source", "Entrada").lines(16).placeholder("item10\nitem9\nitem9");
        ui.output("Resultado", output).lines(16);
    });
    if before > 0 {
        let count = format!("{} {}", group(before as u64), if before == 1 { "línea" } else { "líneas" });
        let left = if after == before { String::new() } else { format!(", quedan {}", group(after as u64)) };
        ui.note(&format!("{count}{left}."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Options = Options { trim: false, remove_blank: false, dedupe: false, ignore_case: false, order: Order::None, descending: false };

    fn run(lines: &[&str], options: Options) -> Vec<String> {
        process_lines(&lines.join("\n"), options).output.split('\n').map(str::to_owned).collect()
    }

    #[test]
    fn changes_nothing_without_options_except_line_endings() {
        assert_eq!(process_lines("a\r\n b\n\n", NONE), Processed { output: "a\n b\n\n".into(), before: 3, after: 3 });
        assert_eq!(process_lines("", NONE).before, 0);
        assert_eq!(process_lines("\n", NONE), Processed { output: "\n".into(), before: 1, after: 1 });
    }

    #[test]
    fn trims_removes_blanks_and_duplicates_in_that_order() {
        assert_eq!(run(&[" a", "a ", "", "  ", "A", "b"], Options { trim: true, remove_blank: true, dedupe: true, ..NONE }), ["a", "A", "b"]);
        assert_eq!(run(&[" a", "a", "A"], Options { dedupe: true, ..NONE }), [" a", "a", "A"]);
        assert_eq!(run(&["A", "a", "b"], Options { dedupe: true, ignore_case: true, ..NONE }), ["A", "b"]);
        assert_eq!(process_lines("\n \n", Options { remove_blank: true, ..NONE }), Processed { output: String::new(), before: 2, after: 0 });
    }

    #[test]
    fn sorts_as_a_person_expects_with_accents_and_numbers() {
        let list = ["item10", "ñu", "item9", "nube", "oso", "Árbol", "avión"];
        let natural = Options { order: Order::Natural, ..NONE };
        assert_eq!(run(&list, natural), ["Árbol", "avión", "item9", "item10", "nube", "ñu", "oso"]);
        assert_eq!(run(&list, Options { descending: true, ..natural }), ["oso", "ñu", "nube", "item10", "item9", "avión", "Árbol"]);
    }

    #[test]
    fn sorts_by_character_code() {
        let text = Options { order: Order::Text, ..NONE };
        assert_eq!(run(&["b", "B", "a10", "a9"], text), ["B", "a10", "a9", "b"]);
        assert_eq!(run(&["b", "B", "a"], Options { ignore_case: true, ..text }), ["a", "b", "B"]);
    }

    #[test]
    fn sorts_by_number_with_the_lines_without_one_at_the_end() {
        let list = ["x 10", "sin", "-2", "1,5", "1e3", "3"];
        let number = Options { order: Order::Number, ..NONE };
        assert_eq!(run(&list, number), ["-2", "1,5", "3", "x 10", "1e3", "sin"]);
        assert_eq!(run(&list, Options { descending: true, ..number }), ["1e3", "x 10", "3", "1,5", "-2", "sin"]);
    }

    #[test]
    fn sorts_by_length_and_reverses() {
        assert_eq!(run(&["ccc", "🚀", "bb"], Options { order: Order::Length, ..NONE }), ["🚀", "bb", "ccc"]);
        assert_eq!(run(&["a", "c", "b"], Options { order: Order::Reverse, ..NONE }), ["b", "c", "a"]);
    }

    #[test]
    fn reads_the_first_number_of_a_line() {
        assert_eq!(["a", "v2.5b", "-3,25 €", "1e-2"].map(first_number), [None, Some(2.5), Some(-3.25), Some(0.01)]);
    }
}
