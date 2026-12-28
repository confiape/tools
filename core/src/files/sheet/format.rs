//! The formats of Excel: how a number is written, or the date that it stands for.

const DAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
const MONTHS: [&str; 12] =
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
const DAY: f64 = 86_400.0;
/// The day after 31 December 9999, the last one of Excel.
const MAX_DATE: f64 = 2_958_466.0;
/// Longer ones are not from a person.
const MAX_CODE: usize = 1_000;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    /// '0', '#' or '?'.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// Whether a positive exponent has its sign.
    Exponent(bool),
    /// The text of the cell.
    Whole,
    General,
    Year(usize),
    Month(usize),
    Day(usize),
    Hour(usize),
    Minute(usize),
    Second(usize),
    /// Digits after the seconds.
    Fraction(usize),
    HalfDay,
    /// Hours, minutes or seconds that do not start again, as in "[h]:mm".
    Elapsed(char, usize),
}

impl Token {
    fn is_date(&self) -> bool {
        matches!(self, Self::Year(_) | Self::Month(_) | Self::Day(_))
    }

    fn is_time(&self) -> bool {
        matches!(self, Self::Hour(_) | Self::Minute(_) | Self::Second(_) | Self::Fraction(_) | Self::HalfDay | Self::Elapsed(..))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Section {
    tokens: Vec<Token>,
    /// Such as ">=" and 100.
    condition: Option<(String, f64)>,
}

impl Section {
    fn has(&self, test: impl Fn(&Token) -> bool) -> bool {
        self.tokens.iter().any(test)
    }

    fn accepts(&self, value: f64) -> bool {
        self.condition.as_ref().is_none_or(|(sign, limit)| match sign.as_str() {
            "<" => value < *limit,
            "<=" => value <= *limit,
            ">" => value > *limit,
            ">=" => value >= *limit,
            "<>" => value != *limit,
            _ => value == *limit,
        })
    }
}

/// How the cells of a style are written.
#[derive(Debug, Clone, PartialEq)]
pub struct Format(Vec<Section>);

impl Default for Format {
    fn default() -> Self {
        Self(vec![Section { tokens: vec![Token::General], condition: None }])
    }
}

/// The formats that files name only by their number. The dates and the currency depend on each computer.
pub fn built_in(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 | 6 => "\"$\"#,##0;-\"$\"#,##0",
        7 | 8 => "\"$\"#,##0.00;-\"$\"#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 | 27..=31 | 36 | 50..=54 | 57 | 58 => "dd/mm/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 | 32 | 34 | 55 => "h:mm",
        21 | 33 | 35 | 56 => "h:mm:ss",
        22 => "dd/mm/yyyy h:mm",
        37 | 38 => "#,##0;(#,##0)",
        39 | 40 => "#,##0.00;(#,##0.00)",
        41 => "#,##0;-#,##0;\"-\";@",
        42 => "\"$\"#,##0;-\"$\"#,##0;\"$\"\"-\";@",
        43 => "#,##0.00;-#,##0.00;\"-\";@",
        44 => "\"$\"#,##0.00;-\"$\"#,##0.00;\"$\"\"-\";@",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => "General",
    }
}

impl Format {
    pub fn parse(code: &str) -> Self {
        if code.trim().is_empty() || code.len() > MAX_CODE {
            return Self::default();
        }
        // The date and the time as the system writes them.
        let upper = code.to_ascii_uppercase();
        if upper.starts_with("[$-F800]") {
            return Self(vec![section("dddd, d \"de\" mmmm \"de\" yyyy").0]);
        }
        if upper.starts_with("[$-F400]") {
            return Self(vec![section("h:mm:ss").0]);
        }
        let mut sections = Vec::new();
        let mut rest = code;
        while sections.len() < 4 {
            let (read, end) = section(rest);
            sections.push(read);
            match rest.get(end + 1..) {
                Some(next) => rest = next,
                None => break,
            }
        }
        Self(sections)
    }

    pub fn text(&self, text: &str) -> String {
        let section = match &self.0[..] {
            [_, _, _, last] => last,
            sections => match sections.iter().find(|section| section.has(|token| *token == Token::Whole)) {
                Some(section) => section,
                None => return text.to_owned(),
            },
        };
        let mut out = String::new();
        for token in &section.tokens {
            match token {
                Token::Whole | Token::General => out.push_str(text),
                Token::Text(literal) => out.push_str(literal),
                _ => {}
            }
        }
        out
    }

    /// The section for a number, and whether its sign is not in it.
    fn choose(&self, value: f64) -> Option<(&Section, bool)> {
        let numeric = &self.0[..self.0.len().min(3)];
        if numeric.iter().any(|section| section.condition.is_some()) {
            // The last one without a condition is for the rest.
            return numeric.iter().find(|section| section.accepts(value)).map(|section| (section, value < 0.0));
        }
        Some(match numeric {
            [_, negative, ..] if value < 0.0 => (negative, false),
            [_, _, zero] if value == 0.0 => (zero, false),
            [first, ..] => (first, value < 0.0),
            [] => return None,
        })
    }

    pub fn number(&self, value: f64, is_1904: bool) -> String {
        let Some((section, is_negative)) = self.choose(value) else { return general(value) };
        if section.has(|token| token.is_date() || token.is_time()) {
            return moment(&section.tokens, value, is_1904).unwrap_or_else(|| general(value));
        }
        let sign = if is_negative { "-" } else { "" };
        let is_fraction = section.has(|token| matches!(token, Token::Digit(_))) && section.has(|token| matches!(token, Token::Text(text) if text == "/"));
        if is_fraction {
            return general(value);
        }
        if section.has(|token| matches!(token, Token::Digit(_))) {
            return format!("{sign}{}", digits(&section.tokens, value.abs()));
        }
        let mut out = String::new();
        for token in &section.tokens {
            match token {
                Token::General | Token::Whole => out.push_str(&general(value.abs())),
                Token::Text(text) => out.push_str(text),
                Token::Percent => out.push('%'),
                Token::Point => out.push('.'),
                Token::Comma => out.push(','),
                _ => {}
            }
        }
        if out.is_empty() { out } else { format!("{sign}{out}") }
    }

    /// For other programs: without rounding, and the dates from the year to the second.
    pub fn plain(&self, value: f64, is_1904: bool) -> String {
        let first = &self.0[0];
        let code = match (first.has(Token::is_date), first.has(Token::is_time)) {
            (false, false) => return shortest(value),
            _ if first.has(|token| matches!(token, Token::Elapsed(..))) => return self.number(value, is_1904),
            (true, false) if value.fract() == 0.0 => "yyyy-mm-dd",
            (true, _) => "yyyy-mm-dd hh:mm:ss",
            (false, true) => "hh:mm:ss",
        };
        moment(&section(code).0.tokens, value, is_1904).unwrap_or_else(|| shortest(value))
    }
}

/// Reads until a ";", and tells where it is.
fn section(code: &str) -> (Section, usize) {
    let mut out = Section::default();
    let mut chars = code.char_indices().peekable();
    let mut end = code.len();
    let literal = |out: &mut Section, text: &str| match out.tokens.last_mut() {
        // The one that divides fractions stays alone.
        Some(Token::Text(known)) if text != "/" && known != "/" => known.push_str(text),
        _ => out.tokens.push(Token::Text(text.to_owned())),
    };
    while let Some((at, c)) = chars.next() {
        let rest = &code[at..];
        let mut skip = |bytes: usize| while chars.next_if(|(next, _)| *next < at + bytes).is_some() {};
        let run = rest.chars().take_while(|next| next.eq_ignore_ascii_case(&c)).count();
        let starts = |text: &str| rest.get(..text.len()).is_some_and(|start| start.eq_ignore_ascii_case(text));
        match c {
            ';' => {
                end = at;
                break;
            }
            '"' => {
                let text = rest[1..].split('"').next().unwrap_or_default();
                literal(&mut out, text);
                skip(text.len() + 2);
            }
            '\\' => {
                if let Some((_, next)) = chars.next() {
                    literal(&mut out, next.encode_utf8(&mut [0; 4]));
                }
            }
            // As wide as another character, or filled with it.
            '_' => {
                if chars.next().is_some() {
                    literal(&mut out, " ");
                }
            }
            '*' => {
                chars.next();
            }
            '[' => {
                let inside = rest[1..].split(']').next().unwrap_or_default();
                skip(inside.len() + 2);
                let lower = inside.to_ascii_lowercase();
                if let Some(currency) = inside.strip_prefix('$') {
                    literal(&mut out, currency.split('-').next().unwrap_or_default());
                } else if let Some(unit @ ('h' | 'm' | 's')) = lower.chars().next()
                    && lower.chars().all(|other| other == unit)
                {
                    out.tokens.push(Token::Elapsed(unit, lower.len()));
                } else if inside.starts_with(['<', '>', '=']) {
                    let number = inside.trim_start_matches(['<', '>', '=']);
                    out.condition = number.trim().parse().ok().map(|limit| (inside[..inside.len() - number.len()].to_owned(), limit));
                }
            }
            '0' | '#' | '?' => out.tokens.push(Token::Digit(c)),
            '.' => {
                let zeros = rest[1..].chars().take_while(|next| *next == '0').count();
                if zeros > 0 && matches!(out.tokens.iter().rfind(|token| !matches!(token, Token::Text(_))), Some(Token::Second(_) | Token::Elapsed('s', _))) {
                    out.tokens.push(Token::Fraction(zeros));
                    skip(zeros + 1);
                } else {
                    out.tokens.push(Token::Point);
                }
            }
            ',' => out.tokens.push(Token::Comma),
            '%' => out.tokens.push(Token::Percent),
            '@' => out.tokens.push(Token::Whole),
            'E' | 'e' if starts("E+") || starts("E-") => {
                out.tokens.push(Token::Exponent(rest.as_bytes()[1] == b'+'));
                skip(2);
            }
            _ if starts("General") => {
                out.tokens.push(Token::General);
                skip(7);
            }
            _ if starts("AM/PM") || starts("A/P") => {
                out.tokens.push(Token::HalfDay);
                skip(if starts("AM/PM") { 5 } else { 3 });
            }
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => {
                out.tokens.push(match c.to_ascii_lowercase() {
                    'y' => Token::Year(run),
                    'm' => Token::Month(run),
                    'd' => Token::Day(run),
                    'h' => Token::Hour(run),
                    _ => Token::Second(run),
                });
                skip(run);
            }
            _ => literal(&mut out, c.encode_utf8(&mut [0; 4])),
        }
    }
    // An "m" is for minutes after the hours or before the seconds.
    for at in 0..out.tokens.len() {
        let Token::Month(run @ 1..=2) = out.tokens[at] else { continue };
        let is_unit = |token: &&Token| token.is_date() || token.is_time();
        let is_after_hours = matches!(out.tokens[..at].iter().rfind(is_unit), Some(Token::Hour(_) | Token::Elapsed('h', _)));
        if is_after_hours || matches!(out.tokens[at + 1..].iter().find(is_unit), Some(Token::Second(_) | Token::Elapsed('s', _))) {
            out.tokens[at] = Token::Minute(run);
        }
    }
    // In a date, the points and the commas are only that.
    if out.tokens.iter().any(|token| token.is_date() || token.is_time()) {
        for token in &mut out.tokens {
            match token {
                Token::Point => *token = Token::Text(".".into()),
                Token::Comma => *token = Token::Text(",".into()),
                _ => {}
            }
        }
    }
    (out, end)
}

/// The digits of a positive number, without zeros at its end, and where its point goes. Excel has 15 digits.
fn significant(value: f64, count: usize) -> (Vec<u8>, i32) {
    let text = format!("{:.*e}", count.clamp(1, 15) - 1, value);
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let mut digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|digit| digit - b'0').collect();
    while digits.last() == Some(&0) {
        digits.pop();
    }
    (digits, exponent.parse::<i32>().unwrap_or(0) + 1)
}

/// Integer part without zeros at its start, and as many decimals as asked for. The halves go up, as in Excel.
fn rounded(value: f64, decimals: usize) -> (String, String) {
    let (mut digits, mut point) = significant(value, 15);
    let kept = point + decimals as i32;
    if kept < 0 {
        digits.clear();
    } else if (kept as usize) < digits.len() {
        let goes_up = digits[kept as usize] >= 5;
        digits.truncate(kept as usize);
        if goes_up {
            let mut at = digits.len();
            loop {
                if at == 0 {
                    digits.insert(0, 1);
                    point += 1;
                    break;
                }
                at -= 1;
                if digits[at] < 9 {
                    digits[at] += 1;
                    break;
                }
                digits[at] = 0;
            }
        }
    }
    let digit = |at: i32| usize::try_from(at).ok().and_then(|at| digits.get(at)).map_or('0', |digit| char::from(b'0' + digit));
    let integer: String = (0..point).map(digit).collect();
    (integer.trim_start_matches('0').to_owned(), (0..decimals as i32).map(|at| digit(point + at)).collect())
}

fn digits(tokens: &[Token], mut value: f64) -> String {
    let is_digit = |token: &Token| matches!(token, Token::Digit(_));
    let exponent = tokens.iter().position(|token| matches!(token, Token::Exponent(_)));
    let mantissa = &tokens[..exponent.unwrap_or(tokens.len())];
    let point = mantissa.iter().position(|token| *token == Token::Point).unwrap_or(mantissa.len());
    let (whole, decimal) = mantissa.split_at(point);
    let places = whole.iter().filter(|token| is_digit(token)).count();
    let decimals = decimal.iter().filter(|token| is_digit(token)).count();
    for _ in tokens.iter().filter(|token| **token == Token::Percent) {
        value *= 100.0;
    }
    // The commas after the last digit divide by a thousand, and those between digits group them.
    let last = mantissa.iter().rposition(is_digit).unwrap_or(0);
    for _ in mantissa[last..].iter().filter(|token| **token == Token::Comma) {
        value /= 1000.0;
    }
    let first = whole.iter().position(is_digit).unwrap_or(whole.len());
    let last = whole.iter().rposition(is_digit).unwrap_or(first);
    let is_grouped = whole.get(first..last).is_some_and(|inside| inside.contains(&Token::Comma));

    let mut power = 0;
    if exponent.is_some() && value > 0.0 {
        let step = places.max(1) as i32;
        let find = |value: f64| (significant(value, 15).1 - 1).div_euclid(step) * step;
        let scale = |power: i32| if power < -300 { value * 1e300 * 10_f64.powi(-power - 300) } else { value / 10_f64.powi(power) };
        power = find(value);
        // Rounding can give one more digit.
        if rounded(scale(power), decimals).0.len() > step as usize {
            power += step;
        }
        value = scale(power);
    }
    let (integer, fraction) = rounded(value, decimals);
    let integer: Vec<char> = integer.chars().collect();
    let mut out = String::new();
    let put = |out: &mut String, digit: char, left: usize| {
        out.push(digit);
        if is_grouped && left > 0 && left.is_multiple_of(3) && digit != ' ' {
            out.push(',');
        }
    };
    let mut left = places;
    for token in whole {
        match token {
            Token::Digit(kind) => {
                // The first one takes all the digits that have no place.
                if left == places && integer.len() > places {
                    for (at, &digit) in integer[..integer.len() - places].iter().enumerate() {
                        put(&mut out, digit, integer.len() - 1 - at);
                    }
                }
                left -= 1;
                match (integer.len().checked_sub(left + 1), kind) {
                    (Some(at), _) => put(&mut out, integer[at], left),
                    (None, '0') => put(&mut out, '0', left),
                    (None, '?') => out.push(' '),
                    _ => {}
                }
            }
            token => plain_token(token, &mut out),
        }
    }
    if places == 0 {
        out.extend(&integer);
    }
    let significant = fraction.trim_end_matches('0').len();
    let mut at = 0;
    for token in decimal {
        match token {
            Token::Point => out.push('.'),
            Token::Digit(kind) => {
                match kind {
                    '0' => out.push_str(&fraction[at..=at]),
                    _ if at < significant => out.push_str(&fraction[at..=at]),
                    '?' => out.push(' '),
                    _ => {}
                }
                at += 1;
            }
            token => plain_token(token, &mut out),
        }
    }
    if let Some(at) = exponent {
        let after = &tokens[at + 1..];
        let has_sign = tokens[at] == Token::Exponent(true);
        out.push('E');
        out.push_str(if power < 0 { "-" } else if has_sign { "+" } else { "" });
        let width = after.iter().filter(|token| is_digit(token)).count();
        out.push_str(&format!("{:0width$}", power.abs()));
        after.iter().for_each(|token| plain_token(token, &mut out));
    }
    out
}

fn plain_token(token: &Token, out: &mut String) {
    match token {
        Token::Text(text) => out.push_str(text),
        Token::Percent => out.push('%'),
        _ => {}
    }
}

/// As Excel does without a format, in a cell with room.
pub fn general(value: f64) -> String {
    let size = value.abs();
    if value == 0.0 {
        return "0".into();
    }
    if (1e-9..1e15).contains(&size) {
        if value.fract() == 0.0 {
            return format!("{value}");
        }
        let (digits, point) = significant(size, 10);
        let decimals = (digits.len() as i32 - point).max(0) as usize;
        return format!("{value:.decimals$}");
    }
    let (digits, point) = significant(size, 6);
    let mantissa: String = digits.iter().map(|digit| char::from(b'0' + digit)).collect();
    let (first, rest) = mantissa.split_at(1.min(mantissa.len()));
    let mark = if rest.is_empty() { "" } else { "." };
    let sign = if value < 0.0 { "-" } else { "" };
    format!("{sign}{first}{mark}{rest}E{}{:02}", if point > 0 { '+' } else { '-' }, (point - 1).abs())
}

/// All that Excel knows of it.
fn shortest(value: f64) -> String {
    format!("{:.14e}", value).parse::<f64>().unwrap_or(value).to_string()
}

/// Year, month and day from a number of days since 1 January 1970.
fn civil(days: i64) -> (i64, usize, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month as usize, of_year - (153 * shifted + 2) / 5 + 1)
}

/// None when Excel has no date for the number.
fn moment(tokens: &[Token], value: f64, is_1904: bool) -> Option<String> {
    let value = if is_1904 { value + 1_462.0 } else { value };
    if !(0.0..MAX_DATE).contains(&value) {
        return None;
    }
    let digits = tokens.iter().map(|token| if let Token::Fraction(count) = token { (*count).min(3) } else { 0 }).max().unwrap_or(0);
    let scale = 10_i64.pow(digits as u32);
    let ticks = (value * DAY * scale as f64).round() as i64;
    let seconds = ticks / scale;
    let (serial, of_day) = (seconds / 86_400, seconds % 86_400);
    // Excel believes that 1900 had a 29 February, its day 60. Its day 0 is "0 January".
    let (year, month, day) = match serial {
        0 => (1900, 1, 0),
        60 => (1900, 2, 29),
        1..60 => civil(serial - 25_568),
        _ => civil(serial - 25_569),
    };
    let weekday = (serial + 5).rem_euclid(7) as usize;
    let has_half = tokens.contains(&Token::HalfDay);
    let hour = of_day / 3600;
    let shown_hour = if has_half { (hour + 11) % 12 + 1 } else { hour };
    let short = |name: &str| name.chars().take(3).collect::<String>();
    let two = |number: i64, run: usize| if run == 1 { number.to_string() } else { format!("{number:02}") };
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Text(text) => out.push_str(text),
            Token::Year(1..=2) => out.push_str(&format!("{:02}", year % 100)),
            Token::Year(_) => out.push_str(&format!("{year:04}")),
            Token::Month(run @ 1..=2) => out.push_str(&two(month as i64, *run)),
            Token::Month(3) => out.push_str(&short(MONTHS[month - 1])),
            Token::Month(5) => out.push_str(&MONTHS[month - 1][..1].to_uppercase()),
            Token::Month(_) => out.push_str(MONTHS[month - 1]),
            Token::Day(run @ 1..=2) => out.push_str(&two(day, *run)),
            Token::Day(3) => out.push_str(&short(DAYS[weekday])),
            Token::Day(_) => out.push_str(DAYS[weekday]),
            Token::Hour(run) => out.push_str(&two(shown_hour, *run)),
            Token::Minute(run) => out.push_str(&two(of_day / 60 % 60, *run)),
            Token::Second(run) => out.push_str(&two(of_day % 60, *run)),
            Token::Fraction(count) => out.push_str(&format!(".{:0width$}", ticks % scale, width = (*count).min(3))),
            Token::HalfDay => out.push_str(if hour < 12 { "a. m." } else { "p. m." }),
            Token::Elapsed(unit, run) => {
                let all = seconds / if *unit == 'h' { 3600 } else if *unit == 'm' { 60 } else { 1 };
                out.push_str(&two(all, *run));
            }
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(code: &str, cases: &[(f64, &str)]) {
        for &(value, expected) in cases {
            assert_eq!(Format::parse(code).number(value, false), expected, "{value} with {code}");
        }
    }

    #[test]
    fn writes_numbers() {
        check("General", &[(0.0, "0"), (1234.5, "1234.5"), (-2.0, "-2"), (0.1 + 0.2, "0.3"), (1.0 / 3.0, "0.3333333333"), (123_456_789_012.0, "123456789012"), (1.5e20, "1.5E+20"), (1e-12, "1E-12")]);
        check("0", &[(0.5, "1"), (2.5, "3"), (-3.2, "-3"), (99.9, "100"), (0.0, "0")]);
        check("0.00", &[(1.005, "1.01"), (2.675, "2.68"), (0.004, "0.00"), (1e9, "1000000000.00"), (-0.5, "-0.50")]);
        check("#,##0.00", &[(1_234_567.891, "1,234,567.89"), (999.0, "999.00"), (1000.0, "1,000.00"), (0.0, "0.00")]);
        check("#,##0", &[(0.0, "0"), (12_345.0, "12,345")]);
        check("#", &[(0.0, ""), (7.0, "7")]);
        check("0.##", &[(1.5, "1.5"), (1.0, "1."), (1.236, "1.24")]);
        check("000-0000", &[(5_551_234.0, "555-1234"), (1234.0, "000-1234")]);
        check("00000", &[(42.0, "00042"), (1_234_567.0, "1234567")]);
        check("#,##0,", &[(1_234_567.0, "1,235")]);
        check("0.0,,\" M\"", &[(1_250_000.0, "1.3 M")]);
    }

    #[test]
    fn writes_percentages_and_powers() {
        check("0%", &[(0.256, "26%"), (1.0, "100%")]);
        check("0.0%", &[(0.0715, "7.2%"), (-0.05, "-5.0%")]);
        check("0.00E+00", &[(12_345.0, "1.23E+04"), (0.00012, "1.20E-04"), (9.999e5, "1.00E+06"), (0.0, "0.00E+00")]);
        check("##0.0E+0", &[(12_345.0, "12.3E+3")]);
        check("# ?/?", &[(0.5, "0.5")]);
    }

    #[test]
    fn chooses_the_section() {
        check("#,##0.00 \"€\";[Red]-#,##0.00 \"€\"", &[(1234.5, "1,234.50 €"), (-1234.5, "-1,234.50 €")]);
        check("[$S/-280A] #,##0.00", &[(12.0, "S/ 12.00"), (-12.0, "-S/ 12.00")]);
        check("0;(0);\"cero\"", &[(5.0, "5"), (-5.0, "(5)"), (0.0, "cero")]);
        check("[<100]\"poco\";[>=1000]\"mucho\";0", &[(5.0, "poco"), (500.0, "500"), (5000.0, "mucho")]);
        check("_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)", &[(1500.0, " 1,500 "), (-1500.0, " (1,500)"), (0.0, " - ")]);
        check(";;;", &[(5.0, ""), (-5.0, "")]);
        check("\"Sí\";;\"No\"", &[(1.0, "Sí"), (0.0, "No")]);
        assert_eq!(Format::parse("0;0;0;\"<\"@\">\"").text("a"), "<a>");
        assert_eq!((Format::parse("@").text("a"), Format::parse("0.00").text("a")), ("a".into(), "a".into()));
    }

    #[test]
    fn writes_dates() {
        check("dd/mm/yyyy", &[(1.0, "01/01/1900"), (59.0, "28/02/1900"), (60.0, "29/02/1900"), (61.0, "01/03/1900"), (45_351.0, "29/02/2024"), (2_958_465.0, "31/12/9999")]);
        check("dddd d \"de\" mmmm", &[(46_384.0, "lunes 28 de diciembre")]);
        check("ddd d-mmm-yy", &[(45_297.0, "sáb 6-ene-24")]);
        check("yyyy-mm-dd hh:mm:ss", &[(45_297.75, "2024-01-06 18:00:00"), (45_297.999_999_9, "2024-01-07 00:00:00")]);
        check("h:mm AM/PM", &[(0.0, "12:00 a. m."), (0.5, "12:00 p. m."), (0.55, "1:12 p. m.")]);
        check("mm:ss.00", &[(0.000_5, "00:43.20")]);
        check("[h]:mm", &[(1.5, "36:00")]);
        check("[mm]:ss", &[(0.1, "144:00")]);
        check("[$-F800]dddd, mmmm dd, yyyy", &[(45_297.0, "sábado, 6 de enero de 2024")]);
        // Excel fills these cells with #.
        check("dd/mm/yyyy", &[(-1.0, "-1"), (3e6, "3000000"), (f64::MAX, "1.79769E+308")]);
        assert_eq!(Format::parse("dd/mm/yyyy").number(0.0, true), "01/01/1904");
        assert_eq!((Format::parse("0 \"días\"").number(2.0, false), Format::parse("[Red]0").number(2.0, false)), ("2 días".into(), "2".into()));
    }

    #[test]
    fn writes_for_other_programs() {
        let plain = |code: &str, value| Format::parse(code).plain(value, false);
        assert_eq!([plain("0%", 0.256), plain("#,##0", 1234.5), plain("General", 0.1 + 0.2)], ["0.256", "1234.5", "0.3"]);
        assert_eq!([plain("d-mmm", 45_297.0), plain("d-mmm", 45_297.5), plain("h:mm", 0.5)], ["2024-01-06", "2024-01-06 12:00:00", "12:00:00"]);
        assert_eq!(plain("[h]:mm", 1.5), "36:00");
    }

    #[test]
    fn no_format_fails() {
        let pieces = ["0", "#", "?", ".", ",", "%", "E+", "E", "@", "\"", "\\", "_", "*", "[", "]", ";", "y", "mm", "mmmmm", "s", ".0", "[h]", "[<", "[$", "/", "ñ", "General", "AM/PM", "😀"];
        let mut seed = 7_u64;
        for _ in 0..30_000 {
            let mut code = String::new();
            for _ in 0..seed % 7 + 1 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                code.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let format = Format::parse(&code);
            for value in [0.0, -1.5, 0.999_999, 45_297.75, 1e300, -1e300, 5e-324] {
                format.number(value, false);
                format.plain(value, true);
            }
            format.text("ñ");
        }
        for id in 0..70 {
            Format::parse(built_in(id)).number(1.5, false);
        }
    }
}
