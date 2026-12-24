mod sequence;

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::js;
use crate::text::group;
use crate::ui::{DiffLine, LineKind, Span, Ui};
use sequence::diff;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    pub ignore_space: bool,
    pub ignore_case: bool,
}

#[derive(Debug, Default)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
}

/// Lines longer than this are compared as a whole.
const MAX_INLINE: usize = 2000;

pub fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = js::lines(text);
    // A final line break ends the last line instead of opening an empty one.
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// Gives the same number to elements that count as equal.
struct Numbering {
    options: Options,
    known: HashMap<String, u32>,
}

impl Numbering {
    fn new(options: Options) -> Self {
        Self { options, known: HashMap::new() }
    }

    fn number(&mut self, items: &[&str]) -> Vec<u32> {
        let one = |item: &&str| {
            let mut key = if self.options.ignore_space {
                item.split(js::is_space).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
            } else {
                (*item).to_owned()
            };
            if self.options.ignore_case {
                key = key.to_lowercase();
            }
            let next = self.known.len() as u32;
            *self.known.entry(key).or_insert(next)
        };
        items.iter().map(one).collect()
    }
}

pub fn diff_texts(left: &str, right: &str, options: Options) -> Diff {
    let (a, b) = (split_lines(left), split_lines(right));
    let mut numbering = Numbering::new(options);
    let changes = diff(&numbering.number(&a), &numbering.number(&b));
    let mut out = Diff::default();
    let (mut next_a, mut next_b) = (0, 0);
    let mut same = |lines: &mut Vec<DiffLine>, until: usize, after: (usize, usize)| {
        while next_a < until {
            lines.push(DiffLine { kind: LineKind::Same, left: next_a as u32 + 1, right: next_b as u32 + 1, spans: vec![Span::new(b[next_b])] });
            next_a += 1;
            next_b += 1;
        }
        (next_a, next_b) = after;
    };
    for change in changes {
        same(&mut out.lines, change.a.start, (change.a.end, change.b.end));
        // Lines in the same position of a replacement are compared word by word.
        let paired = change.a.len().min(change.b.len());
        let (mut old, mut new): (Vec<_>, Vec<_>) = (0..paired)
            .map(|i| match diff_line(a[change.a.start + i], b[change.b.start + i], options) {
                Some((old, new)) => (Some(old), Some(new)),
                None => (None, None),
            })
            .unzip();
        for i in change.a.clone() {
            let spans = old.get_mut(i - change.a.start).and_then(Option::take).unwrap_or_else(|| vec![Span::new(a[i])]);
            out.lines.push(DiffLine { kind: LineKind::Removed, left: i as u32 + 1, right: 0, spans });
        }
        for i in change.b.clone() {
            let spans = new.get_mut(i - change.b.start).and_then(Option::take).unwrap_or_else(|| vec![Span::new(b[i])]);
            out.lines.push(DiffLine { kind: LineKind::Added, left: 0, right: i as u32 + 1, spans });
        }
        out.removed += change.a.len();
        out.added += change.b.len();
    }
    same(&mut out.lines, a.len(), (0, 0));
    out
}

/// Highlights the words that differ, or nothing if the lines have little in common.
pub fn diff_line(left: &str, right: &str, options: Options) -> Option<(Vec<Span>, Vec<Span>)> {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_]+|\s+|[^\p{L}\p{M}\p{N}_\s]").unwrap());
    if left.len() > MAX_INLINE || right.len() > MAX_INLINE {
        return None;
    }
    let words = |line| WORDS.find_iter(line).map(|word| word.as_str()).collect::<Vec<_>>();
    let (a, b) = (words(left), words(right));
    let mut numbering = Numbering::new(options);
    let changes = diff(&numbering.number(&a), &numbering.number(&b));
    let spans = |items: &[&str], ranges: &mut dyn Iterator<Item = std::ops::Range<usize>>| {
        let mut out = Vec::new();
        let mut add = |text: String, marked| {
            if !text.is_empty() {
                out.push(Span { marked, ..Span::new(text) });
            }
        };
        let mut last = 0;
        for range in ranges {
            add(items[last..range.start].concat(), false);
            add(items[range.clone()].concat(), true);
            last = range.end;
        }
        add(items[last..].concat(), false);
        out
    };
    let old = spans(&a, &mut changes.iter().map(|change| change.a.clone()));
    let new = spans(&b, &mut changes.iter().map(|change| change.b.clone()));
    let length = |text: &str| js::trim(text).chars().count();
    let common: usize = old.iter().filter(|span| !span.marked).map(|span| length(&span.text)).sum();
    (common * 4 >= length(left).max(length(right))).then_some((old, new))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Lines(std::ops::Range<usize>),
    Hidden(std::ops::Range<usize>),
}

/// Hides the runs of equal lines that are far from any change.
pub fn collapse(lines: &[DiffLine], context: usize) -> Vec<Block> {
    let mut visible = vec![false; lines.len()];
    let mut from = 0;
    for (i, _) in lines.iter().enumerate().filter(|(_, line)| line.kind != LineKind::Same) {
        let end = (i + context + 1).min(lines.len());
        visible[from.max(i.saturating_sub(context)).min(end)..end].fill(true);
        from = end;
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let end = start + visible[start..].iter().take_while(|&&shown| shown == visible[start]).count();
        // Hiding one or two lines would take as much room as showing them.
        if visible[start] || end - start <= 2 {
            match blocks.last_mut() {
                Some(Block::Lines(range)) => range.end = end,
                _ => blocks.push(Block::Lines(start..end)),
            }
        } else {
            blocks.push(Block::Hidden(start..end));
        }
        start = end;
    }
    blocks
}

const CONTEXT: usize = 3;

/// Unified patch, as `diff -u` writes it. Empty when there are no changes.
pub fn to_patch(diff: &Diff) -> String {
    // Not made from `collapse`: with more context on one side than on the
    // other, `patch` believes that the change is at an end of the file.
    let mut hunks: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, _) in diff.lines.iter().enumerate().filter(|(_, line)| line.kind != LineKind::Same) {
        let end = (i + CONTEXT + 1).min(diff.lines.len());
        match hunks.last_mut() {
            Some(last) if i.saturating_sub(CONTEXT) <= last.end => last.end = end,
            _ => hunks.push(i.saturating_sub(CONTEXT)..end),
        }
    }
    let mut out = String::new();
    let (mut at, mut left, mut right) = (0, 0, 0);
    for hunk in hunks {
        left += hunk.start - at;
        right += hunk.start - at;
        let lines = &diff.lines[hunk.clone()];
        let left_count = lines.iter().filter(|line| line.kind != LineKind::Added).count();
        let right_count = lines.iter().filter(|line| line.kind != LineKind::Removed).count();
        let range = |start: usize, count: usize| format!("{},{count}", if count == 0 { start } else { start + 1 });
        out.push_str(&format!("@@ -{} +{} @@\n", range(left, left_count), range(right, right_count)));
        for line in lines {
            out.push(match line.kind {
                LineKind::Added => '+',
                LineKind::Removed => '-',
                _ => ' ',
            });
            line.spans.iter().for_each(|span| out.push_str(&span.text));
            out.push('\n');
        }
        (at, left, right) = (hunk.end, left + left_count, right + right_count);
    }
    if out.is_empty() { out } else { format!("--- original\n+++ nuevo\n{out}") }
}

/// Rows drawn at once, so that a large difference stays light.
const PAGE: usize = 400;

pub fn show(ui: &mut Ui) {
    let mut limit = ui.state::<usize>().max(PAGE);
    if ui.clicked("more") {
        limit += PAGE * 3;
    } else {
        limit = PAGE;
    }
    if ui.clicked("swap") {
        let (left, right) = (ui.text("left"), ui.text("right"));
        ui.set_text("left", &right);
        ui.set_text("right", &left);
    }
    let options = Options { ignore_space: ui.is_checked("space"), ignore_case: ui.is_checked("case") };
    let (left, right) = (ui.text("left"), ui.text("right"));
    let diff = diff_texts(&left, &right, options);
    let changed = diff.added + diff.removed > 0;
    ui.split(|ui| {
        ui.panel("left", "Original").lines(9);
        ui.panel("right", "Nuevo").lines(9);
    });
    let everything = ui.flow(|ui| {
        ui.check("space", "Ignorar espacios", false);
        ui.check("case", "Ignorar mayúsculas", false);
        let everything = ui.check("everything", "Mostrar todo", false);
        ui.button("swap", "Intercambiar", "swap");
        if changed {
            ui.copy_button("patch", "Copiar como parche", to_patch(&diff));
        }
        everything
    });
    ui.keep(limit);
    if left.is_empty() && right.is_empty() {
        return;
    }
    if !changed {
        ui.status(if options == Options::default() { "Los textos son iguales." } else { "Los textos son iguales con estas opciones." });
        return;
    }
    let lines = |count: usize| format!("{} {}", group(count as u64), if count == 1 { "línea" } else { "líneas" });
    ui.status(&format!("+{}   −{}", lines(diff.added), lines(diff.removed)));
    let blocks = if everything { vec![Block::Lines(0..diff.lines.len())] } else { collapse(&diff.lines, CONTEXT) };
    let total: usize = blocks.iter().map(|block| if let Block::Lines(range) = block { range.len() } else { 0 }).sum();
    let mut shown = Vec::new();
    let mut room = limit;
    for block in blocks {
        match block {
            _ if room == 0 => break,
            Block::Lines(range) => {
                let count = range.len().min(room);
                shown.extend_from_slice(&diff.lines[range.start..range.start + count]);
                room -= count;
            }
            Block::Hidden(range) => {
                let text = format!("{} sin cambios", lines(range.len()));
                shown.push(DiffLine { kind: LineKind::Hidden, left: 0, right: 0, spans: vec![Span::new(text)] });
            }
        }
    }
    ui.diff(shown);
    if total > limit {
        ui.flow(|ui| {
            ui.button("more", "Mostrar más", "");
            ui.note(&format!("Se ven {} de {} filas.", group(limit as u64), group(total as u64)));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const EXACT: Options = Options { ignore_space: false, ignore_case: false };

    fn text(line: &DiffLine) -> String {
        line.spans.iter().map(|span| &*span.text).collect()
    }

    #[test]
    fn numbers_the_lines_and_highlights_the_changed_words() {
        let diff = diff_texts("uno\ndos tres\nfin\n", "uno\ndos cuatro\nfin\nmás", EXACT);
        assert_eq!((diff.added, diff.removed), (2, 1));
        let rows: Vec<_> = diff.lines.iter().map(|line| (line.kind, line.left, line.right)).collect();
        use LineKind::{Added, Removed, Same};
        assert_eq!(rows, [(Same, 1, 1), (Removed, 2, 0), (Added, 0, 2), (Same, 3, 3), (Added, 0, 4)]);
        assert_eq!(diff.lines[1].spans, [Span::new("dos "), Span { marked: true, ..Span::new("tres") }]);
    }

    #[test]
    fn ignores_spaces_and_case_when_asked() {
        assert_eq!(diff_texts("a  b\nX ", " a b\nx", EXACT).added, 2);
        let same = diff_texts("a  b\nX ", " a b\nx", Options { ignore_space: true, ignore_case: true });
        assert_eq!((same.added, same.removed), (0, 0));
        assert_eq!(diff_texts("ab", "a b", Options { ignore_space: true, ignore_case: false }).added, 1);
    }

    #[test]
    fn does_not_highlight_lines_with_little_in_common() {
        assert_eq!(diff_line("hola mundo", "x = 1", EXACT), None);
        let (_, new) = diff_line("const a = 1;", "const b = 1;", EXACT).unwrap();
        assert_eq!(new.into_iter().filter(|span| span.marked).map(|span| span.text).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn treats_every_line_ending_the_same_and_has_no_phantom_last_line() {
        assert_eq!(split_lines("a\r\nb\rc\n"), ["a", "b", "c"]);
        assert!(diff_texts("a\r\nb", "a\nb\n", EXACT).lines.iter().all(|line| line.kind == LineKind::Same));
        assert!(diff_texts("", "", EXACT).lines.is_empty());
    }

    #[test]
    fn collapses_the_equal_lines_far_from_changes() {
        let mut lines: Vec<String> = (0..30).map(|i| format!("l{i}")).collect();
        let old = lines.join("\n");
        lines[15] = "x".into();
        let diff = diff_texts(&old, &lines.join("\n"), EXACT);
        assert_eq!(collapse(&diff.lines, 3), [Block::Hidden(0..12), Block::Lines(12..20), Block::Hidden(20..31)]);
        assert_eq!(collapse(&diff.lines, 13), [Block::Lines(0..31)]);
    }

    #[cfg(unix)]
    #[test]
    fn writes_patches_that_the_patch_command_applies() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut seed = 11u32;
        let mut next = |limit: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % limit
        };
        let path = std::env::temp_dir().join(format!("tools-diff-{}", std::process::id()));
        for _ in 0..60 {
            let a: Vec<String> = (0..40).map(|_| format!("line {}", next(20))).collect();
            let mut b = Vec::new();
            for line in &a {
                if next(10) > 0 {
                    b.push(line.clone());
                    if next(7) == 0 {
                        b.push("new".into());
                    }
                }
            }
            let file = |lines: &[String]| lines.iter().map(|line| format!("{line}\n")).collect::<String>();
            std::fs::write(&path, file(&a)).unwrap();
            let patch = to_patch(&diff_texts(&a.join("\n"), &b.join("\n"), EXACT));
            if !patch.is_empty() {
                let mut child = Command::new("patch").args(["-s", "--fuzz=0"]).arg(&path).stdin(Stdio::piped()).spawn().unwrap();
                child.stdin.take().unwrap().write_all(patch.as_bytes()).unwrap();
                assert!(child.wait().unwrap().success());
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), file(&b));
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(to_patch(&diff_texts("a", "a", EXACT)), "");
    }

    #[test]
    fn shows_a_page_of_a_large_difference() {
        let mut tool = Driver::new(show);
        let left: String = (0..1000).map(|i| format!("{i}\n")).collect();
        tool.type_in("left", &left).type_in("right", "x");
        assert_eq!(tool.view.find("diff").unwrap().diff.len(), PAGE);
        tool.click("more");
        assert_eq!(tool.view.find("diff").unwrap().diff.len(), 1001);
        assert!(tool.view.find("more").is_none());
        tool.click("swap").type_in("right", "x");
        assert_eq!(&*tool.view.find("status").unwrap().text, "Los textos son iguales.");
        assert_eq!(text(&diff_texts("a", "a", EXACT).lines[0]), "a");
    }
}
