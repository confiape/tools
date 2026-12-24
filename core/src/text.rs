//! Text helpers shared by several tools.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Letters that Unicode does not split into a base letter and an accent.
pub fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'ß' => "ss",
        'ẞ' => "SS",
        'æ' => "ae",
        'Æ' => "AE",
        'œ' => "oe",
        'Œ' => "OE",
        'ø' => "o",
        'Ø' => "O",
        'đ' | 'ð' => "d",
        'Đ' | 'Ð' => "D",
        'þ' => "th",
        'Þ' => "Th",
        'ł' => "l",
        'Ł' => "L",
        'ı' => "i",
        'ħ' => "h",
        'Ħ' => "H",
        _ => return None,
    })
}

fn is_latin(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'a'..='z' | 'ª' | 'º' | '\u{c0}'..='\u{2b8}' | '\u{1d00}'..='\u{1dbf}' | '\u{1e00}'..='\u{1eff}' | '\u{2c60}'..='\u{2c7f}' | '\u{a722}'..='\u{a7ff}' | '\u{ab30}'..='\u{ab64}' | '\u{ff21}'..='\u{ff5a}')
        && c != '×'
        && c != '÷'
}

/// Removes accents: "Ñandú" becomes "Nandu". Other alphabets are kept.
pub fn remove_accents(text: &str) -> String {
    let mut latin = false;
    let kept = text.nfd().filter(|&c| {
        if is_combining_mark(c) {
            return !latin;
        }
        latin = is_latin(c);
        true
    });
    let mut out = String::with_capacity(text.len());
    for c in kept.nfc() {
        match plain(c) {
            Some(letters) => out.push_str(letters),
            None => out.push(c),
        }
    }
    out
}

/// Integer with the thousands separator of Spanish, used from five digits on.
pub fn group(value: u64) -> String {
    group_digits(&value.to_string())
}

/// Same, for a number of any size already written in decimal.
pub fn group_digits(digits: &str) -> String {
    if digits.len() < 5 {
        return digits.to_owned();
    }
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_accents_only_from_latin_letters() {
        assert_eq!(remove_accents("Ñandú CIGÜEÑA, ça va? Łódź straße Ærø ệ"), "Nandu CIGUENA, ca va? Lodz strasse AEro e");
        assert_eq!(remove_accents("й が हिन्दी ά"), "й が हिन्दी ά");
    }

    #[test]
    fn groups_thousands_as_in_spanish() {
        assert_eq!(group(1234), "1234");
        assert_eq!(group(12345), "12.345");
        assert_eq!(group(1234567), "1.234.567");
    }
}
