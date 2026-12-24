//! POSIX shell quoting: splitting a pasted command and writing safe arguments.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::{Error, Result, js};

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub words: Vec<String>,
    /// Things a real shell would do that were not done here.
    pub warnings: Vec<String>,
}

/// Splits one command into words, as a POSIX shell would, without running or
/// expanding anything. Also reads the $'…' strings that browsers put in cURL
/// commands. Stops at the first operator (; | & < >).
pub fn split(source: &str) -> Result<Command> {
    split_with(source, |text| text.to_owned())
}

/// `expansion` gives the text for each variable or substitution that a shell
/// would expand, which lets the caller tell it from the same text in quotes.
pub fn split_with(source: &str, expansion: impl Fn(&str) -> String) -> Result<Command> {
    let mut splitter = Splitter { source, expansion, pos: 0, word: None, words: Vec::new(), warnings: Vec::new() };
    splitter.run()?;
    Ok(Command { words: splitter.words, warnings: splitter.warnings })
}

struct Splitter<'a, F> {
    source: &'a str,
    expansion: F,
    pos: usize,
    word: Option<String>,
    words: Vec<String>,
    warnings: Vec<String>,
}

impl<F: Fn(&str) -> String> Splitter<'_, F> {
    fn rest(&self) -> &str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn append(&mut self, text: &str) {
        self.word.get_or_insert_default().push_str(text);
    }

    /// Adds the current character to the word.
    fn take(&mut self) {
        if let Some(c) = self.peek() {
            self.word.get_or_insert_default().push(c);
            self.pos += c.len_utf8();
        }
    }

    fn warn(&mut self, message: String) {
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    fn finish(&mut self) {
        self.words.extend(self.word.take());
    }

    fn fail<T>(&self, reason: &str, at: usize) -> Result<T> {
        Err(Error::at(reason, self.source, at))
    }

    /// Skips an escaped line break (backslash plus newline).
    fn skip_continuation(&mut self) -> bool {
        let length = if self.rest().starts_with("\\\r\n") {
            3
        } else if self.rest().starts_with("\\\n") {
            2
        } else {
            0
        };
        self.pos += length;
        length > 0
    }

    fn run(&mut self) -> Result<()> {
        static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\\[ \t]+\r?\n").unwrap());
        while let Some(c) = self.peek() {
            if self.skip_continuation() {
                continue;
            }
            match c {
                '\\' => {
                    // "\ " at the end of a line is almost always a failed continuation.
                    if let Some(spaces) = SPACES.find(self.rest()).map(|found| found.len()) {
                        self.warn("Hay espacios después de una «\\» al final de una línea; se trató como continuación".into());
                        self.pos += spaces;
                    } else {
                        self.pos += 1;
                        self.append("");
                        self.take();
                    }
                }
                '\'' => {
                    let start = self.pos + 1;
                    let Some(length) = self.source[start..].find('\'') else {
                        return self.fail("comilla simple sin cerrar", self.pos);
                    };
                    let text = &self.source[start..start + length];
                    self.append(text);
                    self.pos = start + length + 1;
                }
                '$' if self.rest().starts_with("$'") => self.read_ansi_c()?,
                '"' => self.read_double()?,
                '$' if self.rest().starts_with("$\"") => {
                    self.pos += 1;
                    self.read_double()?;
                }
                _ if js::is_space(c) => {
                    self.finish();
                    self.pos += c.len_utf8();
                    if c == '\n' && !self.words.is_empty() {
                        if !js::is_blank(self.rest()) {
                            self.warn("Solo se leyó el primer comando; se ignoraron las líneas siguientes".into());
                        }
                        break;
                    }
                }
                '#' if self.word.is_none() => self.pos += self.rest().find('\n').unwrap_or(self.rest().len()),
                ';' | '|' | '&' | '<' | '>' | '(' | ')' => {
                    // 2>/dev/null: the number belongs to the redirection.
                    let number = self.word.as_ref().is_some_and(|word| word.len() == 1 && word.as_bytes()[0].is_ascii_digit());
                    if matches!(c, '<' | '>') && number {
                        self.word = None;
                    }
                    self.finish();
                    let rest = js::trim(self.rest());
                    if rest != ";" {
                        let shown = js::head(rest, 60);
                        let more = if shown.len() < rest.len() { "…" } else { "" };
                        let message = format!("Se ignoró lo que sigue a «{c}»: {shown}{more}");
                        self.warn(message);
                    }
                    break;
                }
                '$' | '`' => self.read_expansion(),
                _ => self.take(),
            }
        }
        self.finish();
        Ok(())
    }

    /// Reads $NAME, ${…}, $(…) or `…`, or just the character there.
    fn read_expansion(&mut self) {
        static EXPANSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\$(?:[A-Za-z0-9_]+|\{[^}]*\}|[?#@*$!-])|^`[^`]*`").unwrap());
        let rest = self.rest();
        let mut length = EXPANSION.find(rest).map(|found| found.len());
        if rest.starts_with("$(") {
            let mut depth = 0;
            for (at, c) in rest.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if c == ')' && depth == 0 {
                    length = Some(at + 1);
                    break;
                }
            }
        }
        let Some(length) = length else { return self.take() };
        let text = rest[..length].to_owned();
        self.warn(if text.starts_with("$(") || text.starts_with('`') {
            format!("La sustitución {text} se dejó como texto")
        } else {
            format!("La variable {text} se dejó como texto")
        });
        let expanded = (self.expansion)(&text);
        self.append(&expanded);
        self.pos += length;
    }

    fn read_double(&mut self) -> Result<()> {
        let start = self.pos;
        self.append("");
        self.pos += 1;
        loop {
            let Some(c) = self.peek() else { return self.fail("comilla doble sin cerrar", start) };
            if c == '"' {
                self.pos += 1;
                return Ok(());
            }
            if self.skip_continuation() {
                continue;
            }
            if c == '\\' && self.rest()[1..].starts_with(['$', '`', '"', '\\']) {
                self.pos += 1;
                self.take();
            } else if c == '$' || c == '`' {
                self.read_expansion();
            } else {
                self.take();
            }
        }
    }

    fn read_ansi_c(&mut self) -> Result<()> {
        static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?s)^\\(?:x([0-9a-fA-F]{1,2})|([0-7]{1,3})|u([0-9a-fA-F]{1,4})|U([0-9a-fA-F]{1,8})|c(.)|(.))").unwrap()
        });
        let start = self.pos;
        self.append("");
        self.pos += 2;
        // \x and octal escapes are bytes, which can add up to one character. \u are units of UTF-16.
        let mut bytes: Vec<u8> = Vec::new();
        let mut units: Vec<u16> = Vec::new();
        loop {
            let found = ESCAPE.captures(self.rest()).map(|found| {
                let text = |at: usize| found.get(at).map(|part| part.as_str().to_owned());
                (found[0].to_owned(), [text(1), text(2), text(3), text(4), text(5), text(6)])
            });
            let byte = found.as_ref().and_then(|(_, [hex, octal, ..])| match (hex, octal) {
                (Some(hex), _) => u32::from_str_radix(hex, 16).ok(),
                (_, Some(octal)) => u32::from_str_radix(octal, 8).ok(),
                _ => None,
            });
            let unit = found.as_ref().and_then(|(_, parts)| u16::from_str_radix(parts[2].as_deref()?, 16).ok());
            if byte.is_none() && !bytes.is_empty() {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                self.append(&text);
                bytes.clear();
            }
            if unit.is_none() && !units.is_empty() {
                let text = String::from_utf16_lossy(&units);
                self.append(&text);
                units.clear();
            }
            match self.peek() {
                None => return self.fail("cadena $'…' sin cerrar", start),
                Some('\'') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('\\') => {}
                Some(_) => {
                    self.take();
                    continue;
                }
            }
            let Some((whole, [.., long, control, short])) = found else { return self.fail("cadena $'…' sin cerrar", start) };
            if let Some(byte) = byte {
                bytes.push(byte as u8);
            } else if let Some(unit) = unit {
                units.push(unit);
            } else if let Some(long) = long {
                let code = u32::from_str_radix(&long, 16).unwrap_or(u32::MAX);
                if code > 0x10ffff {
                    return self.fail(&format!("{whole} no es un punto de código válido"), self.pos);
                }
                self.append(char::from_u32(code).unwrap_or('\u{fffd}').encode_utf8(&mut [0; 4]));
            } else if let Some(control) = control {
                let code = control.to_uppercase().chars().next().map_or(0, |c| c as u32) & 0x1f;
                self.append(char::from(code as u8).encode_utf8(&mut [0; 4]));
            } else {
                let short = short.unwrap_or_default();
                self.append(match short.as_str() {
                    "n" => "\n",
                    "t" => "\t",
                    "r" => "\r",
                    "a" => "\x07",
                    "b" => "\x08",
                    "e" | "E" => "\x1b",
                    "f" => "\x0c",
                    "v" => "\x0b",
                    "\\" | "'" | "\"" | "?" => &short,
                    _ => &whole,
                });
            }
            self.pos += whole.len();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flag {
    /// Long name, without dashes.
    pub name: String,
    /// None for flags without a value.
    pub value: Option<String>,
}

pub struct FlagSpec<'a> {
    /// Long name of each one-letter flag.
    pub short: &'a dyn Fn(char) -> Option<&'static str>,
    /// Whether a flag takes a value. None when the flag is not known.
    pub takes_value: &'a dyn Fn(&str) -> Option<bool>,
    /// What follows the first argument belongs to another program, as in docker run.
    pub stop_at_argument: bool,
    /// Whether -x=value gives "value", as in Docker, instead of "=value".
    pub short_equals: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub flags: Vec<Flag>,
    pub rest: Vec<String>,
    pub unknown: Vec<String>,
}

/// Separates flags from arguments, with the usual -abc, -Xvalue, --name value and --name=value forms.
pub fn parse_flags(words: &[String], spec: &FlagSpec) -> Result<Parsed> {
    let mut out = Parsed::default();
    let mut words = words.iter();
    let missing = |written: &str| Error::new(format!("A {written} le falta su valor"));
    while let Some(word) = words.next() {
        if word == "--" {
            out.rest.extend(words.cloned());
            break;
        }
        if let Some(body) = word.strip_prefix("--") {
            let (name, value) = body.split_once('=').map_or((body, None), |(name, value)| (name, Some(value.to_owned())));
            match (spec.takes_value)(name) {
                None => out.unknown.push(word.clone()),
                Some(takes) => {
                    let value = match value {
                        None if takes => Some(words.next().ok_or_else(|| missing(word))?.clone()),
                        value => value,
                    };
                    out.flags.push(Flag { name: name.into(), value });
                }
            }
        } else if word.len() > 1 && word.starts_with('-') {
            for (at, letter) in word.char_indices().skip(1) {
                let known = (spec.short)(letter).and_then(|name| Some((name, (spec.takes_value)(name)?)));
                let Some((name, takes)) = known else {
                    out.unknown.push(format!("-{letter}"));
                    continue;
                };
                if !takes {
                    out.flags.push(Flag { name: name.into(), value: None });
                    continue;
                }
                let attached = &word[at + letter.len_utf8()..];
                let value = if attached.is_empty() {
                    words.next().ok_or_else(|| missing(&format!("-{letter}")))?.clone()
                } else {
                    attached.strip_prefix('=').filter(|_| spec.short_equals).unwrap_or(attached).to_owned()
                };
                out.flags.push(Flag { name: name.into(), value: Some(value) });
                break;
            }
        } else {
            out.rest.push(word.clone());
            if spec.stop_at_argument {
                out.rest.extend(words.cloned());
                break;
            }
        }
    }
    Ok(out)
}

/// Writes `text` as one word that any POSIX shell reads back exactly.
///
/// Control characters go through printf, because in a pasted command the
/// terminal could interpret them even inside quotes.
pub fn quote(text: &str) -> Result<String> {
    // Controls other than line breaks.
    static CONTROL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\x01-\x09\x0b-\x1f\x7f-\x{9f}]+").unwrap());
    if text.contains('\0') {
        return Err(Error::new("Un argumento de shell no puede contener el carácter nulo (U+0000)"));
    }
    let quoted = |part: &str| if part.is_empty() { String::new() } else { format!("'{}'", part.replace('\'', "'\\''")) };
    let mut out = String::with_capacity(text.len() + 2);
    let mut last = 0;
    for found in CONTROL.find_iter(text) {
        let octal: String = found.as_str().bytes().map(|byte| format!("\\{byte:03o}")).collect();
        out.push_str(&quoted(&text[last..found.start()]));
        out.push_str(&format!("\"$(printf '{octal}')\""));
        last = found.end();
    }
    out.push_str(&quoted(&text[last..]));
    if out.is_empty() {
        out.push_str("''");
    }
    Ok(out)
}

/// Same, without quotes when they are not needed.
pub fn quote_if_needed(text: &str) -> Result<String> {
    static SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_@%+:,./-][A-Za-z0-9_@%+=:,./-]*$").unwrap());
    if SAFE.is_match(text) { Ok(text.to_owned()) } else { quote(text) }
}

/// Table of flags written as "name" or "name=" when it takes a value.
pub fn flag_table(text: &'static str) -> BTreeMap<&'static str, bool> {
    text.split_whitespace().map(|flag| flag.strip_suffix('=').map_or((flag, false), |name| (name, true))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(source: &str) -> Vec<String> {
        split(source).unwrap().words
    }

    #[test]
    fn splits_like_a_shell() {
        let source = r#"curl -H 'A: "b"' "x \"y\" \$z \n" a\ b '' ""c''d # comment"#;
        assert_eq!(words(source), ["curl", "-H", "A: \"b\"", "x \"y\" $z \\n", "a b", "", "cd"]);
    }

    #[test]
    fn joins_continued_lines_also_with_crlf_or_trailing_spaces() {
        assert_eq!(words("a \\\n  b \\\r\n c"), ["a", "b", "c"]);
        let spaced = split("a \\  \n b").unwrap();
        assert_eq!(spaced.words, ["a", "b"]);
        assert_eq!(spaced.warnings.len(), 1);
    }

    #[test]
    fn reads_ansi_c_strings() {
        assert_eq!(words(r"$'a\nb\'c\u00f1\x41\xc3\xb1\\\101'"), ["a\nb'cñAñ\\A"]);
        assert_eq!(words(r"$'\ud83d\ude80\U1F680\cA'"), ["🚀🚀\x01"]);
    }

    #[test]
    fn leaves_expansions_as_text_and_says_so() {
        let Command { words, warnings } = split(r#"echo $HOME "${A}b" "$(id)" '$no'"#).unwrap();
        assert_eq!(words, ["echo", "$HOME", "${A}b", "$(id)", "$no"]);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn keeps_whole_substitutions_and_can_mark_what_a_shell_expands() {
        assert_eq!(words("-v $(pwd):/a `date +%s` \"$(echo (x) y)\" $ 5$"), ["-v", "$(pwd):/a", "`date +%s`", "$(echo (x) y)", "$", "5$"]);
        assert_eq!(split_with("$A \"$A\" '$A' \\$A", |_| "?".into()).unwrap().words, ["?", "?", "$A", "$A"]);
    }

    #[test]
    fn stops_at_operators_and_at_the_end_of_the_command() {
        assert_eq!(split("a b | c").unwrap(), Command { words: vec!["a".into(), "b".into()], warnings: vec!["Se ignoró lo que sigue a «|»: | c".into()] });
        assert_eq!(words("a 2>/dev/null"), ["a"]);
        assert_eq!(words("\n\na b\nc"), ["a", "b"]);
        assert!(split("a;").unwrap().warnings.is_empty());
    }

    #[test]
    fn reports_unclosed_quotes() {
        for source in ["a 'b", "a \"b", "a $'b", "a $'b\\"] {
            assert!(split(source).unwrap_err().message.contains("sin cerrar"), "{source}");
        }
    }

    #[test]
    fn parses_flags_in_all_their_forms() {
        let short = |c| Some(match c {
            'v' => "verbose",
            's' => "silent",
            'X' => "request",
            'd' => "data",
            _ => return None,
        });
        let known = flag_table("verbose silent request= data=");
        let takes_value = |name: &str| known.get(name).copied();
        let spec = |stop_at_argument, short_equals| FlagSpec { short: &short, takes_value: &takes_value, stop_at_argument, short_equals };
        let parse = |text: &[&str], spec: FlagSpec| parse_flags(&text.iter().map(|&word| word.to_owned()).collect::<Vec<_>>(), &spec);
        let parsed = parse(&["-sv", "-XPOST", "-d", "a b", "url", "--request=PUT", "--nope", "-svz", "-d=1", "--", "-x"], spec(false, true)).unwrap();
        let flags: Vec<_> = parsed.flags.iter().map(|flag| (flag.name.as_str(), flag.value.as_deref())).collect();
        assert_eq!(
            flags,
            [
                ("silent", None),
                ("verbose", None),
                ("request", Some("POST")),
                ("data", Some("a b")),
                ("request", Some("PUT")),
                ("silent", None),
                ("verbose", None),
                ("data", Some("1")),
            ]
        );
        assert_eq!(parsed.rest, ["url", "-x"]);
        assert_eq!(parsed.unknown, ["--nope", "-z"]);
        assert_eq!(parse(&["-v", "image", "-v"], spec(true, true)).unwrap().rest, ["image", "-v"]);
        assert_eq!(parse(&["-d=1"], spec(false, false)).unwrap().flags, [Flag { name: "data".into(), value: Some("=1".into()) }]);
        assert!(parse(&["-X"], spec(false, true)).unwrap_err().message.contains("le falta su valor"));
    }

    // Only harmless payloads: this text goes through real shells.
    const SAMPLES: [&str; 13] = [
        "", "a b", "it's", "$(echo x) `echo x` $HOME \"x\" \\ !!", "-n", "line 1\nline 2\n", "\n\n", "tab\there", "\x1b[31mred\x07", "\x03\r\n", "ñ🚀 \u{85}\u{9b}", "''", "~/*?[a]{b,c}",
    ];

    #[cfg(unix)]
    #[test]
    fn is_read_back_exactly_by_real_shells() {
        let arguments: Vec<String> = SAMPLES.iter().map(|text| quote(text).unwrap()).collect();
        for shell in ["sh", "bash"] {
            let script = format!("printf '%s\\0' {}", arguments.join(" "));
            let out = std::process::Command::new(shell).args(["-c", &script]).env("LC_ALL", "C.UTF-8").output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            assert_eq!(text.split_terminator('\0').collect::<Vec<_>>(), SAMPLES, "{shell}");
        }
    }

    #[test]
    fn never_writes_raw_control_characters() {
        for text in SAMPLES {
            assert!(!quote(text).unwrap().chars().any(|c| c.is_control() && c != '\n'), "{text:?}");
        }
    }

    #[test]
    fn omits_quotes_only_when_asked_and_safe() {
        assert_eq!(quote_if_needed("a-b/c.d:80").unwrap(), "a-b/c.d:80");
        assert_eq!(quote("a-b").unwrap(), "'a-b'");
        for text in ["", "a b", "~", "a;b", "=x", "a*", "#a"] {
            assert!(quote_if_needed(text).unwrap().starts_with('\''), "{text}");
        }
        assert!(quote("a\0b").unwrap_err().message.contains("nulo"));
    }
}
