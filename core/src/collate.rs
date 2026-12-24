//! Alphabetical order as a Spanish reader expects: ñ after n, accents and case
//! only to break ties, and numbers by their value.
//!
//! It follows the order of the browsers for the Latin alphabet, punctuation and
//! common symbols. Letters of other alphabets go after z, by code.

use std::cmp::Ordering;

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::js;
use crate::text::plain;

/// From first to last. They go before digits and letters.
const SYMBOLS: &str = "\t\n\u{b}\u{c}\r _‗-‐‑‒–—―⁓,;⁏:!‼⁉¡?⁈⁇¿‽.․‥…·⁕⁖⁘⁙⁚⁛⁜⁝⁞'‘’‚‛‹›\"“”„‟«»()[]{}⁅⁆‖§¶⁋@*⁎⁑/\\&⁊#%‰‱†‡•‣‧⁃⁌⁍′″‴⁗‵‶‷‸※‿⁔⁀⁐⁁⁂`´^¯¨¸°©®+±÷×<=>¬|¦~⁒⁄¤¢$£¥₠₡₢₣₤₥₦₩₪₫€₭₮₯₰₱₲₳₴₵₶₷₸₹₺₻₼₽₾₿₧₨";

const OTHER_SYMBOL: u32 = 500;
const DIGIT: u32 = 1000;
const LETTER: u32 = 2000;
const OTHER: u32 = 10_000;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    letters: Vec<u32>,
    accents: Vec<u32>,
    /// Empty when the case does not matter.
    upper: Vec<bool>,
}

pub fn key(text: &str, ignore_case: bool) -> Key {
    let mut key = Key { letters: Vec::with_capacity(text.len()), accents: Vec::new(), upper: Vec::new() };
    let mut chars = text.nfd().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            // The length goes first, so that a longer number is bigger.
            let mut digits = vec![c];
            while let Some(next) = chars.next_if(char::is_ascii_digit) {
                digits.push(next);
            }
            let zeros = digits.iter().take_while(|&&digit| digit == '0').count();
            let digits = &digits[zeros..];
            key.letters.push(DIGIT + digits.len() as u32);
            key.letters.extend(digits.iter().map(|&digit| DIGIT + digit as u32));
            continue;
        }
        if is_combining_mark(c) {
            match key.letters.last_mut() {
                // ñ is a letter, not an n with an accent.
                Some(last) if c == '\u{303}' && *last == letter('n') => *last += 5,
                _ => key.accents.push(key.letters.len() as u32 * 0x1000 + (c as u32 & 0xfff)),
            }
            continue;
        }
        let lower = c.to_lowercase().next().unwrap_or(c);
        if lower != c {
            key.upper.resize(key.letters.len(), false);
            key.upper.push(true);
        }
        if lower == 'þ' {
            key.letters.push(letter('z') + 5);
        } else if let Some(letters) = plain(lower) {
            key.accents.push(key.letters.len() as u32 * 0x1000 + 1);
            key.letters.extend(letters.chars().map(letter));
        } else if lower.is_ascii_lowercase() {
            key.letters.push(letter(lower));
        } else if let Some(at) = SYMBOLS.chars().position(|symbol| symbol == lower) {
            key.letters.push(at as u32);
        } else if lower.is_alphanumeric() {
            key.letters.push(OTHER + lower as u32);
        } else if js::is_space(lower) {
            key.letters.push(5);
        } else if !lower.is_control() {
            key.letters.push(OTHER_SYMBOL);
        }
    }
    if ignore_case {
        key.upper.clear();
    }
    key
}

fn letter(c: char) -> u32 {
    LETTER + (c as u32 - 'a' as u32) * 10
}

pub fn compare(a: &str, b: &str) -> Ordering {
    key(a, false).cmp(&key(b, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_as_the_browsers_do() {
        // Output of Intl.Collator("es", { numeric: true }).
        let sorted = [
            "", " a", "_x", "-1", "¿qué?", "(b)", "@w", "€5", "0", "1", "1a", "2", "10", "10a", "a", "A", "á", "Á", "a b", "a1", "a01b", "a2", "ab", "Ab", "æ", "áf", "nube", "nz", "ñ", "Ñ", "ñu", "o", "ø", "oz", "straße", "strasst", "z", "þ", "α",
        ];
        let mut list = sorted;
        list.reverse();
        list.sort_by(|a, b| compare(a, b));
        assert_eq!(list, sorted);
        assert_eq!(key("Árbol", true), key("ÁRBOL", true));
        assert_ne!(key("Árbol", true), key("arbol", true));
    }
}
