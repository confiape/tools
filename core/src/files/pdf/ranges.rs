//! Page ranges as people write them: "1-3, 5, 8-".

use crate::error::{Error, Result};

/// Pages from 0, in the order written and without repeating them.
pub fn parse(text: &str, count: usize) -> Result<Vec<usize>> {
    let mut pages = Vec::new();
    for group in groups(text, count)? {
        for page in group {
            pages.push(page);
        }
    }
    let mut seen = vec![false; count];
    pages.retain(|&page| !std::mem::replace(&mut seen[page], true));
    Ok(pages)
}

/// The same, with the pages of each comma apart.
pub fn groups(text: &str, count: usize) -> Result<Vec<Vec<usize>>> {
    let mut groups = Vec::new();
    for part in text.split([',', ';']).map(str::trim).filter(|part| !part.is_empty()) {
        let part = part.replace(['–', '—'], "-");
        let number = |text: &str| -> Result<usize> {
            let text = text.trim();
            let value: usize = text.parse().map_err(|_| Error::new(format!("«{part}» no es una página ni un rango. Ejemplo: 1-3, 5, 8-")))?;
            match value {
                0 => Err(Error::new("Las páginas empiezan en 1")),
                value if value > count => Err(Error::new(format!("No hay página {value}: el PDF tiene {count}"))),
                value => Ok(value - 1),
            }
        };
        groups.push(match part.split_once('-') {
            None => vec![number(&part)?],
            Some((from, to)) => {
                if from.trim().is_empty() && to.trim().is_empty() {
                    number("")?;
                }
                let from = if from.trim().is_empty() { 0 } else { number(from)? };
                let to = if to.trim().is_empty() { count.saturating_sub(1) } else { number(to)? };
                // "5-1" is the same pages backwards.
                if from <= to { (from..=to).collect() } else { (to..=from).rev().collect() }
            }
        });
    }
    if groups.is_empty() { Err(Error::new("Escribe las páginas. Ejemplo: 1-3, 5, 8-")) } else { Ok(groups) }
}

/// Short text for a list of pages: "1-3, 5".
pub fn describe(pages: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut rest = pages;
    while let Some(&first) = rest.first() {
        let length = rest.iter().enumerate().take_while(|&(i, &page)| page == first + i).count();
        out.push(if length == 1 { format!("{}", first + 1) } else { format!("{}-{}", first + 1, first + length) });
        rest = &rest[length..];
    }
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_ranges() {
        for (text, pages) in [
            ("1-3, 5, 8-", vec![0, 1, 2, 4, 7, 8, 9]),
            (" 2 ", vec![1]),
            ("-3", vec![0, 1, 2]),
            ("10,1", vec![9, 0]),
            ("3-1", vec![2, 1, 0]),
            ("1-2,2-3", vec![0, 1, 2]),
            ("1–2;4,,", vec![0, 1, 3]),
        ] {
            assert_eq!(parse(text, 10).unwrap(), pages, "{text}");
        }
        assert_eq!(groups("1-2, 2-3", 5).unwrap(), [vec![0, 1], vec![1, 2]]);
    }

    #[test]
    fn explains_mistakes() {
        for (text, message) in [("", "Escribe"), ("a", "no es una página"), ("0", "empiezan en 1"), ("11", "No hay página 11"), ("1-99", "No hay página 99"), ("-", "no es"), ("1-2-3", "no es"), ("99999999999999999999", "no es")] {
            let error = parse(text, 10).unwrap_err().message;
            assert!(error.contains(message), "{text}: {error}");
        }
    }

    #[test]
    fn describes_pages() {
        assert_eq!(describe(&[0, 1, 2, 4, 7, 8]), "1-3, 5, 8-9");
        assert_eq!(describe(&[3, 0]), "4, 1");
    }
}
