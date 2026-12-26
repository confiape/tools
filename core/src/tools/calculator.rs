use num_bigint::{BigInt, BigUint, Sign};

use crate::ui::{Item, Kind, Ui};
use crate::{Error, js};

/// Longest calculation, in bytes.
const MAX_LENGTH: usize = 1000;
/// Parentheses and roots inside of others.
const MAX_DEPTH: usize = 100;
/// Biggest size of a result, about 1200 digits.
const MAX_BITS: u64 = 4000;
/// Size of what cannot be exact, about 51 digits.
const PRECISION: i64 = 170;
/// Two rounded numbers that only differ in their last bits are the same one.
const SAME_BITS: i64 = 140;
/// Digits shown when there are more.
const SHOWN_DIGITS: i64 = 15;
/// Longest exact result with decimals.
const MAX_DECIMALS: usize = 30;

/// Why there is no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Right until now, but something is missing at the end.
    Unfinished(&'static str),
    Wrong(Error),
}

/// Why an operation has no result, before knowing its position.
type Failure = &'static str;

const DIVISION_BY_ZERO: Failure = "No se puede dividir entre cero";
const NEGATIVE_ROOT: Failure = "Un número negativo no tiene raíz par";
const TOO_PRECISE: Failure = "El exponente tiene demasiados decimales";
const TOO_BIG: Failure = "El resultado es demasiado grande";
const TOO_SMALL: Failure = "El resultado es demasiado pequeño";

fn too_far(magnitude: f64) -> Failure {
    if magnitude > 0.0 { TOO_BIG } else { TOO_SMALL }
}

fn one() -> BigUint {
    BigUint::from(1u32)
}

fn common_divisor(a: &BigUint, b: &BigUint) -> BigUint {
    let (mut a, mut b) = (a.clone(), b.clone());
    while b != BigUint::ZERO {
        (a, b) = (b.clone(), a % b);
    }
    a
}

fn log2(value: &BigUint) -> f64 {
    let extra = value.bits().saturating_sub(64);
    u64::try_from(value >> extra).map_or(0.0, |top| (top as f64).log2()) + extra as f64
}

/// Fraction, so that decimals and divisions are exact. Roots are rounded.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Value {
    numerator: BigInt,
    denominator: BigUint,
    is_exact: bool,
}

impl Value {
    fn new(numerator: BigInt, denominator: BigUint, is_exact: bool) -> Result<Self, Failure> {
        if numerator.sign() == Sign::NoSign {
            return Ok(Self { numerator, denominator: one(), is_exact });
        }
        let magnitude = numerator.bits() as i64 - denominator.bits() as i64;
        if magnitude.unsigned_abs() > MAX_BITS {
            return Err(too_far(magnitude as f64));
        }
        if is_exact {
            let divisor = common_divisor(numerator.magnitude(), &denominator);
            let (numerator, denominator) = (numerator / BigInt::from(divisor.clone()), denominator / divisor);
            if numerator.bits().max(denominator.bits()) <= MAX_BITS {
                return Ok(Self { numerator, denominator, is_exact });
            }
            return Ok(Self::rounded(&numerator, &denominator, magnitude));
        }
        Ok(Self::rounded(&numerator, &denominator, magnitude))
    }

    fn rounded(numerator: &BigInt, denominator: &BigUint, magnitude: i64) -> Self {
        let shift = PRECISION - magnitude;
        let (up, down) = (shift.max(0) as u64, (-shift).max(0) as u64);
        let digits = ((numerator.magnitude() << up) / (denominator << down)) << down;
        Self { numerator: BigInt::from_biguint(numerator.sign(), digits), denominator: one() << up, is_exact: false }
    }

    fn is_zero(&self) -> bool {
        self.numerator.sign() == Sign::NoSign
    }

    fn is_negative(&self) -> bool {
        self.numerator.sign() == Sign::Minus
    }

    fn magnitude(&self) -> i64 {
        self.numerator.bits() as i64 - self.denominator.bits() as i64
    }

    fn negated(self) -> Self {
        Self { numerator: -self.numerator, ..self }
    }

    fn plus(&self, other: &Self) -> Result<Self, Failure> {
        let (left, right) = (&self.numerator * BigInt::from(other.denominator.clone()), &other.numerator * BigInt::from(self.denominator.clone()));
        let sum = Self::new(left + right, &self.denominator * &other.denominator, self.is_exact && other.is_exact)?;
        // What remains of √2 − √2 by two ways is only their rounding.
        if !sum.is_exact && !self.is_zero() && !other.is_zero() && sum.magnitude() < self.magnitude().max(other.magnitude()) - SAME_BITS {
            return Self::new(BigInt::ZERO, one(), false);
        }
        Ok(sum)
    }

    fn times(&self, other: &Self) -> Result<Self, Failure> {
        Self::new(&self.numerator * &other.numerator, &self.denominator * &other.denominator, self.is_exact && other.is_exact)
    }

    fn inverse(&self) -> Result<Self, Failure> {
        if self.is_zero() {
            return Err(DIVISION_BY_ZERO);
        }
        let numerator = BigInt::from_biguint(self.numerator.sign(), self.denominator.clone());
        Ok(Self { numerator, denominator: self.numerator.magnitude().clone(), is_exact: self.is_exact })
    }

    fn percent(&self) -> Result<Self, Failure> {
        Self::new(self.numerator.clone(), &self.denominator * 100u32, self.is_exact)
    }

    /// `degree` is small: the rest of the exponents take several roots.
    fn root(&self, degree: u32) -> Result<Self, Failure> {
        if self.is_zero() {
            return Ok(self.clone());
        }
        if self.is_negative() && degree.is_multiple_of(2) {
            return Err(NEGATIVE_ROOT);
        }
        let (sign, numerator) = (self.numerator.sign(), self.numerator.magnitude());
        let (top, bottom) = (numerator.nth_root(degree), self.denominator.nth_root(degree));
        if top.pow(degree) == *numerator && bottom.pow(degree) == self.denominator {
            return Self::new(BigInt::from_biguint(sign, top), bottom, self.is_exact);
        }
        let shift = (PRECISION - self.magnitude() / i64::from(degree)).max(0) as u64;
        let digits = ((numerator << (shift * u64::from(degree))) / &self.denominator).nth_root(degree);
        Self::new(BigInt::from_biguint(sign, digits), one() << shift, false)
    }

    fn power(&self, exponent: &Self) -> Result<Self, Failure> {
        let mut left = u64::try_from(&exponent.denominator).map_err(|_| TOO_PRECISE)?;
        let mut base = self.clone();
        if self.is_zero() && exponent.is_negative() {
            return Err(DIVISION_BY_ZERO);
        }
        for degree in 2..100 {
            while left.is_multiple_of(u64::from(degree)) {
                base = base.root(degree)?;
                left /= u64::from(degree);
            }
        }
        if left > 1 {
            return Err(TOO_PRECISE);
        }
        let power = base.whole_power(exponent.numerator.magnitude())?;
        let power = if exponent.is_negative() { power.inverse()? } else { power };
        Ok(Self { is_exact: power.is_exact && exponent.is_exact, ..power })
    }

    fn whole_power(&self, exponent: &BigUint) -> Result<Self, Failure> {
        let is_one = *self.numerator.magnitude() == self.denominator;
        if self.is_zero() || is_one || *exponent == BigUint::ZERO {
            let is_odd = exponent.bit(0);
            let value = if *exponent == BigUint::ZERO || (is_one && !(self.is_negative() && is_odd)) { 1 } else if is_one { -1 } else { 0 };
            return Self::new(value.into(), one(), self.is_exact);
        }
        // Before calculating it, because it may not fit in the memory.
        let logarithm = log2(self.numerator.magnitude()) - log2(&self.denominator);
        let Ok(times) = u64::try_from(exponent) else { return Err(too_far(logarithm)) };
        let magnitude = logarithm * times as f64;
        if magnitude.abs() > MAX_BITS as f64 {
            return Err(too_far(magnitude));
        }
        let size = self.numerator.bits().max(self.denominator.bits());
        if self.is_exact && size.saturating_mul(times) <= MAX_BITS {
            return Self::new(self.numerator.pow(times as u32), self.denominator.pow(times as u32), true);
        }
        let mut out = self.clone();
        for bit in (0..times.ilog2()).rev() {
            out = out.times(&out)?;
            if times >> bit & 1 == 1 {
                out = out.times(self)?;
            }
        }
        Ok(out)
    }

    /// The text, and whether it is rounded.
    fn format(&self, point: char) -> (String, bool) {
        if self.is_zero() {
            return ("0".into(), !self.is_exact);
        }
        let sign = if self.is_negative() { "-" } else { "" };
        let numerator = self.numerator.magnitude();
        if let Some(decimals) = self.is_exact.then(|| decimals(&self.denominator)).flatten() {
            let digits = numerator * BigUint::from(10u32).pow(decimals as u32) / &self.denominator;
            return (format!("{sign}{}", place_point(&digits.to_string(), decimals, point)), false);
        }
        // Position of the first digit. The logarithm may miss it by one.
        let mut first = ((log2(numerator) - log2(&self.denominator)) * std::f64::consts::LOG10_2).floor() as i64;
        let ten = |exponent: i64| BigUint::from(10u32).pow(exponent.max(0) as u32);
        let digits = loop {
            let scale = SHOWN_DIGITS - 1 - first;
            let divisor = &self.denominator * ten(-scale);
            let digits = ((numerator * ten(scale) * 2u32 + &divisor) / (divisor * 2u32)).to_string();
            match digits.len() as i64 - SHOWN_DIGITS {
                0 => break digits,
                extra => first += extra.signum(),
            }
        };
        let digits = digits.trim_end_matches('0');
        let text = if (-9..21).contains(&first) {
            if first < 0 {
                place_point(digits, (digits.len() as i64 - 1 - first) as usize, point)
            } else {
                let whole = first as usize + 1;
                place_point(&format!("{digits:0<whole$}"), digits.len().saturating_sub(whole), point)
            }
        } else {
            // It can be pasted as another calculation.
            format!("{}×10^{first}", place_point(digits, digits.len() - 1, point))
        };
        (format!("{sign}{text}"), true)
    }
}

/// How many decimals a fraction has, if they end soon.
fn decimals(denominator: &BigUint) -> Option<usize> {
    let mut rest = denominator.clone();
    let mut count = [0, 0];
    for (at, factor) in [2u32, 5].into_iter().enumerate() {
        while &rest % factor == BigUint::ZERO {
            rest /= factor;
            count[at] += 1;
            if count[at] > MAX_DECIMALS {
                return None;
            }
        }
    }
    (rest == one()).then_some(count[0].max(count[1]))
}

fn place_point(digits: &str, decimals: usize, point: char) -> String {
    if decimals == 0 {
        return digits.into();
    }
    let digits = format!("{digits:0>width$}", width = decimals + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    format!("{whole}{point}{fraction}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    pub is_rounded: bool,
    /// Number such as "1.234", which could be meant as thousands.
    pub doubtful: Option<String>,
}

struct Parser<'a> {
    source: &'a str,
    at: usize,
    depth: usize,
    /// The last decimal separator, which the result also has.
    point: Option<char>,
    doubtful: Option<String>,
}

type Parsed<T> = Result<T, Stop>;

const NUMBER_MISSING: &str = "Falta un número al final";

impl<'a> Parser<'a> {
    fn wrong<T>(&self, reason: impl AsRef<str>, at: usize) -> Parsed<T> {
        let position = self.source[..at].chars().count() + 1;
        let reason = reason.as_ref();
        Err(Stop::Wrong(Error { message: format!("{reason} (posición {position})"), reason: reason.into(), offset: Some(at) }))
    }

    fn check<T>(&self, result: Result<T, Failure>, at: usize) -> Parsed<T> {
        result.or_else(|failure| self.wrong(failure, at))
    }

    /// The next character that is not a space.
    fn peek(&mut self) -> Option<char> {
        let rest = &self.source[self.at..];
        self.at += rest.len() - rest.trim_start_matches(js::is_space).len();
        self.source[self.at..].chars().next()
    }

    /// Advances if the next one is one of these.
    fn take(&mut self, wanted: &[char]) -> Option<usize> {
        let at = self.peek().filter(|c| wanted.contains(c)).map(|c| (self.at, c.len_utf8()));
        at.map(|(at, length)| {
            self.at += length;
            at
        })
    }

    fn all(&mut self) -> Parsed<Value> {
        let value = self.sum()?;
        // Many people end with it.
        self.take(&['=']);
        match self.peek() {
            None => Ok(value),
            Some(')') => self.wrong("Este paréntesis no se abre antes", self.at),
            Some(c) if c.is_ascii_digit() || "(√.,".contains(c) || self.word().is_some() => self.wrong("Falta un operador, como + o ×", self.at),
            Some(c) => self.wrong(format!("No se entiende «{c}»"), self.at),
        }
    }

    fn sum(&mut self) -> Parsed<Value> {
        let (mut total, _) = self.product()?;
        loop {
            let (at, is_minus) = if let Some(at) = self.take(&['+']) {
                (at, false)
            } else if let Some(at) = self.take(&['-', '−', '–']) {
                (at, true)
            } else {
                return Ok(total);
            };
            let (mut value, is_percent) = self.product()?;
            if is_percent {
                // As in other calculators, 200 + 10 % is 220.
                value = self.check(value.times(&total), at)?;
            }
            total = self.check(total.plus(&if is_minus { value.negated() } else { value }), at)?;
        }
    }

    /// Also tells whether it is only a percentage.
    fn product(&mut self) -> Parsed<(Value, bool)> {
        let (mut total, mut is_percent) = self.signed()?;
        loop {
            if let Some(at) = self.take(&['*', '×', '·', '∙', '⋅', 'x', 'X']) {
                let (value, _) = self.signed()?;
                total = self.check(total.times(&value), at)?;
            } else if let Some(at) = self.take(&['/', '÷', '∕']) {
                let (value, _) = self.signed()?;
                total = self.check(value.inverse().and_then(|value| total.times(&value)), at)?;
            } else {
                return Ok((total, is_percent));
            }
            is_percent = false;
        }
    }

    fn signed(&mut self) -> Parsed<(Value, bool)> {
        let mut is_negative = false;
        loop {
            if self.take(&['-', '−', '–']).is_some() {
                is_negative = !is_negative;
            } else if self.take(&['+']).is_none() {
                break;
            }
        }
        let (value, is_percent) = self.power()?;
        Ok((if is_negative { value.negated() } else { value }, is_percent))
    }

    fn power(&mut self) -> Parsed<(Value, bool)> {
        let (base, is_percent) = self.percent()?;
        let Some(at) = self.take(&['^']) else { return Ok((base, is_percent)) };
        // From the right: 2^3^2 is 2^9.
        let (exponent, _) = self.nested(at, Self::signed)?;
        Ok((self.check(base.power(&exponent), at)?, false))
    }

    fn percent(&mut self) -> Parsed<(Value, bool)> {
        let mut value = self.single()?;
        let mut is_percent = false;
        while let Some(at) = self.take(&['%']) {
            value = self.check(value.percent(), at)?;
            is_percent = true;
        }
        Ok((value, is_percent))
    }

    fn nested<T>(&mut self, at: usize, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        if self.depth == MAX_DEPTH {
            return self.wrong("Hay demasiadas operaciones dentro de otras", at);
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    /// Name at the current position.
    fn word(&self) -> Option<&'a str> {
        let rest = &self.source[self.at..];
        let word = &rest[..rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len())];
        (!word.is_empty()).then_some(word)
    }

    fn single(&mut self) -> Parsed<Value> {
        let Some(next) = self.peek() else { return Err(Stop::Unfinished(NUMBER_MISSING)) };
        let at = self.at;
        if next.is_ascii_digit() || next == '.' || next == ',' {
            return self.number();
        }
        if self.take(&['(']).is_some() {
            let value = self.nested(at, Self::sum)?;
            // The ones missing at the end are understood.
            if self.take(&[')']).is_none() && !matches!(self.peek(), None | Some('=')) {
                return self.all_after_open();
            }
            return Ok(value);
        }
        if self.take(&['√']).is_some() {
            let value = self.nested(at, Self::single)?;
            return self.check(value.root(2), at);
        }
        if let Some(word) = self.word() {
            let name = word.to_lowercase();
            if ["raiz", "raíz", "sqrt"].contains(&name.as_str()) {
                self.at += word.len();
                return match self.peek() {
                    None => Err(Stop::Unfinished("Falta el número de la raíz")),
                    Some('(') => {
                        let value = self.nested(at, Self::single)?;
                        self.check(value.root(2), at)
                    }
                    Some(_) => self.wrong("El número de la raíz va entre paréntesis", self.at),
                };
            }
            if self.at + word.len() == self.source.len() && ["raiz", "raíz", "sqrt"].iter().any(|known| known.starts_with(&name)) {
                return Err(Stop::Unfinished("Para una raíz, escribe raiz(9)"));
            }
            return self.wrong(format!("No se entiende «{word}»"), at);
        }
        match next {
            '*' | '×' | '·' | '∙' | '⋅' | '/' | '÷' | '∕' | '^' | '%' | ')' | '=' => self.wrong(format!("Falta un número antes de «{next}»"), at),
            _ => self.wrong(format!("No se entiende «{next}»"), at),
        }
    }

    /// Something that does not follow a value, inside of a parenthesis.
    fn all_after_open(&mut self) -> Parsed<Value> {
        match self.peek() {
            Some(c) if c.is_ascii_digit() || "(√.,".contains(c) || self.word().is_some() => self.wrong("Falta un operador, como + o ×", self.at),
            other => self.wrong(format!("No se entiende «{}»", other.unwrap_or_default()), self.at),
        }
    }

    /// Alone, a point or a comma is the decimal one. Several equal, or before a different one, separate thousands.
    fn number(&mut self) -> Parsed<Value> {
        let start = self.at;
        let rest = &self.source[start..];
        let text = &rest[..rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(rest.len())];
        self.at += text.len();
        let is_last = self.at == self.source.len();
        if !text.bytes().any(|b| b.is_ascii_digit()) {
            return if is_last && text.len() == 1 { Err(Stop::Unfinished(NUMBER_MISSING)) } else { self.wrong(format!("Falta un número en «{text}»"), start) };
        }
        let last = text.rfind(['.', ',']);
        let symbol = last.map(|at| if text.as_bytes()[at] == b',' { ',' } else { '.' });
        let other = if symbol == Some(',') { '.' } else { ',' };
        let count = symbol.map_or(0, |symbol| text.matches(symbol).count());
        let (whole, fraction, thousands) = match last {
            Some(at) if count == 1 => (&text[..at], &text[at + 1..], other),
            _ => (text, "", symbol.unwrap_or(other)),
        };
        let groups: Vec<&str> = whole.split(thousands).collect();
        let is_grouped = groups.len() == 1 || ((1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|group| group.len() == 3));
        if !is_grouped || !groups.iter().all(|group| group.bytes().all(|b| b.is_ascii_digit())) {
            let is_growing = is_last && count > 1 && groups[..groups.len() - 1].iter().skip(1).all(|group| group.len() == 3) && groups[groups.len() - 1].len() < 3;
            if is_growing && (1..=3).contains(&groups[0].len()) {
                return Err(Stop::Unfinished("Faltan cifras después del separador de miles"));
            }
            return self.wrong(format!("«{text}» no es un número: revisa los puntos y las comas"), start);
        }
        match symbol {
            Some(symbol) if count == 1 => self.point = Some(symbol),
            Some(_) => self.point = self.point.or(Some(other)),
            None => {}
        }
        if count == 1 && groups.len() == 1 && fraction.len() == 3 && (1..=3).contains(&whole.len()) && !whole.starts_with('0') {
            self.doubtful = Some(text.into());
        }
        let digits = groups.concat() + fraction;
        let value = BigInt::parse_bytes(digits.as_bytes(), 10).unwrap_or_default();
        self.check(Value::new(value, BigUint::from(10u32).pow(fraction.len() as u32), true), start)
    }
}

pub fn calculate(source: &str) -> Result<Answer, Stop> {
    if js::is_blank(source) {
        return Err(Stop::Unfinished("Escribe una cuenta"));
    }
    if source.len() > MAX_LENGTH {
        return Err(Stop::Wrong(Error::new(format!("La cuenta es demasiado larga: caben {MAX_LENGTH} caracteres"))));
    }
    let mut parser = Parser { source, at: 0, depth: 0, point: None, doubtful: None };
    let value = parser.all()?;
    let (text, is_rounded) = value.format(parser.point.unwrap_or('.'));
    Ok(Answer { text, is_rounded, doubtful: parser.doubtful })
}

pub fn show(ui: &mut Ui) {
    let answer = calculate(&ui.text("source"));
    ui.query("source", "Cuenta").placeholder("(12.5 + 3) × 2^8").invalid(matches!(answer, Err(Stop::Wrong(_))));
    ui.output("Resultado", answer.as_ref().map(|answer| answer.text.as_str()).unwrap_or_default()).lines(2);
    let mut note = |id: &str, text: &str, is_missing: bool| {
        ui.add(Item { kind: Kind::Note, id: id.into(), text: text.into(), invalid: is_missing, ..Item::default() });
    };
    match &answer {
        Ok(answer) => {
            if let Some(number) = &answer.doubtful {
                note("decimal", &format!("«{number}» se lee con decimales. Si son miles, escríbelo sin separador."), false);
            }
            if answer.is_rounded {
                note("rounded", "El resultado está redondeado.", false);
            }
        }
        Err(Stop::Unfinished(reason)) => note("missing", &format!("{reason}."), true),
        Err(Stop::Wrong(error)) => {
            ui.error(error, "source");
        }
    }
    ui.heading("Qué se puede escribir");
    ui.bullets(&[
        "+ − × ÷ o + - * /, y paréntesis: (2 + 3) * 4",
        "Potencias y raíces: 2^10, √16 o raiz(16)",
        "Porcentajes: 200 + 18% suma el 18 % de 200, y 200 * 18% lo calcula",
        "Decimales con punto o con coma: 1.5 o 1,5. En 1.234,5 y 1,234.5, el primero separa los miles",
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;
    use std::time::{Duration, Instant};

    fn result(source: &str) -> String {
        calculate(source).unwrap_or_else(|error| panic!("{source}: {error:?}")).text
    }

    fn error(source: &str) -> String {
        match calculate(source) {
            Err(Stop::Wrong(error)) => error.message,
            other => panic!("{source}: {other:?}"),
        }
    }

    #[test]
    fn follows_the_usual_order() {
        for (source, expected) in [
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("10-4-3", "3"),
            ("100/10/5", "2"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("(-2)^2", "4"),
            ("2^-2", "0.25"),
            ("2*-3", "-6"),
            ("--5", "5"),
            ("+5 - -5", "10"),
            ("(12.5 + 3) × 2^8", "3968"),
            ("6 ÷ 4 − 1", "0.5"),
            ("3 x 4 · 2", "24"),
            ("2+2=", "4"),
            ("(2+3", "5"),
            ("((2+3)*2", "10"),
            ("\u{a0}7 \n", "7"),
        ] {
            assert_eq!(result(source), expected, "{source}");
        }
    }

    #[test]
    fn decimals_are_exact() {
        for (source, expected) in [
            ("0,1 + 0,2", "0,3"),
            ("0.1 + 0.2", "0.3"),
            ("1.1*1.1", "1.21"),
            ("0.1+0.2-0.3", "0"),
            ("1/3*3", "1"),
            ("1/8", "0.125"),
            ("-1/8", "-0.125"),
            ("10^-12", "0.000000000001"),
            ("99999999999999999999+1", "100000000000000000000"),
        ] {
            let answer = calculate(source).unwrap();
            assert_eq!((&*answer.text, answer.is_rounded), (expected, false), "{source}");
        }
        assert_eq!(result("2^200"), BigUint::from(2u32).pow(200).to_string());
    }

    #[test]
    fn rounds_what_has_no_end() {
        // Calculated with another program.
        for (source, expected) in [
            ("1/3", "0.333333333333333"),
            ("2/3", "0.666666666666667"),
            ("20000/3", "6666.66666666667"),
            ("1/3000", "0.000333333333333333"),
            ("10^20/3", "33333333333333300000"),
            ("10^30/3", "3.33333333333333×10^29"),
            ("1/3^40", "8.22526333996996×10^-20"),
            ("1/3^20", "2.86797199079244×10^-10"),
            ("-2/3", "-0.666666666666667"),
            ("√2", "1.4142135623731"),
            ("2^0,5", "1,4142135623731"),
            ("1.05^0.25", "1.01227223442904"),
            ("1.0041666^360", "4.46763753433569"),
            ("2^-0.3", "0.812252396356236"),
            ("√(10^-30)*√3", "1.73205080756888×10^-15"),
            ("9.9999999999999999*√1.0000000000000000001", "10"),
        ] {
            let answer = calculate(source).unwrap();
            assert_eq!((&*answer.text, answer.is_rounded), (expected, true), "{source}");
        }
        // The result is another calculation with the same result.
        assert_eq!(result(&result("10^30/3")), "333333333333333000000000000000");
    }

    /// Next to a power of ten, where the logarithm can miss by one.
    #[test]
    fn finds_the_first_digit_of_any_size() {
        for exponent in (-1200..=1200).step_by(7).filter(|exponent| !(-10..=21).contains(exponent)) {
            let power = Value::new(10.into(), one(), true).unwrap().whole_power(&BigUint::from(i32::unsigned_abs(exponent))).unwrap();
            let power = if exponent < 0 { power.inverse().unwrap() } else { power };
            let part = |numerator: i64| Value { is_exact: false, ..power.times(&Value::new(numerator.into(), BigUint::from(1_000_000u32), true).unwrap()).unwrap() }.format('.').0;
            assert_eq!([part(1_000_000), part(1_000_001), part(999_999)], [format!("1×10^{exponent}"), format!("1.000001×10^{exponent}"), format!("9.99999×10^{}", exponent - 1)]);
        }
    }

    #[test]
    fn roots() {
        for (source, expected) in [("√16", "4"), ("raiz(2,25)", "1,5"), ("Raíz(16) + 1", "5"), ("sqrt(1/4)", "0.5"), ("√(9+16)", "5"), ("2*√9", "6"), ("√√16", "2"), ("√16^2", "16"), ("8^(1/3)", "2"), ("(-8)^(1/3)", "-2"), ("4^1.5", "8"), ("√0", "0")] {
            let answer = calculate(source).unwrap();
            assert_eq!((&*answer.text, answer.is_rounded), (expected, false), "{source}");
        }
        for (source, expected) in [("√2^2", "2"), ("√2*√2-2", "0"), ("√8-2*√2", "0"), ("√2*√3-√6", "0")] {
            assert_eq!(result(source), expected, "{source}");
        }
        assert!(error("√(0-4)").contains("raíz par"));
        assert!(error("1/(√2*√2-2)").contains("entre cero"));
        assert!(error("2^√2").contains("demasiados decimales"));
    }

    #[test]
    fn percentages_are_of_what_they_change() {
        for (source, expected) in [("200+10%", "220"), ("200 - 10 %", "180"), ("200*10%", "20"), ("50%", "0.5"), ("100+5%+5%", "110.25"), ("200+10%*2", "200.2"), ("200+(10%)", "200.1"), ("20/50%", "40"), ("100 + -5%", "95")] {
            assert_eq!(result(source), expected, "{source}");
        }
    }

    #[test]
    fn reads_points_and_commas() {
        for (source, expected) in [
            ("1.5+0", "1.5"),
            ("1,5+0", "1,5"),
            ("1.234", "1.234"),
            ("1,234", "1,234"),
            ("1.234,5", "1234,5"),
            ("1,234.5", "1234.5"),
            ("1.234.567", "1234567"),
            ("1,234,567.25", "1234567.25"),
            ("1.234.567/2", "617283,5"),
            (".5+,5", "1"),
            ("5.", "5"),
        ] {
            assert_eq!(result(source), expected, "{source}");
        }
        let doubtful = |source| calculate(source).unwrap().doubtful;
        assert_eq!(doubtful("2*1.234").as_deref(), Some("1.234"));
        for source in ["1.234,5", "0.125", "1.2345", "1234.567", "1.234.567"] {
            assert_eq!(doubtful(source), None, "{source}");
        }
        for source in ["1.23.456", "1,23,4 ", "1.234,5.6", "1234.567.890", "1..2", "12.34,5"] {
            assert!(error(source).contains("revisa los puntos"), "{source}");
        }
    }

    #[test]
    fn what_is_being_written_is_not_an_error() {
        // Each step until the end.
        for source in ["(12.5 + 3) × 2^-8", "1.234.567,5 * √(16)", "raíz(9) + 10%", "-.5/3"] {
            for (at, _) in source.char_indices() {
                let answer = calculate(&source[..at]);
                assert!(!matches!(answer, Err(Stop::Wrong(_))), "{:?}: {answer:?}", &source[..at]);
            }
        }
    }

    #[test]
    fn tells_what_is_wrong_and_where() {
        for (source, message) in [
            ("5/0", "No se puede dividir entre cero (posición 2)"),
            ("0^-1", "No se puede dividir entre cero (posición 2)"),
            ("2 3", "Falta un operador, como + o × (posición 3)"),
            ("2(3)", "Falta un operador, como + o × (posición 2)"),
            ("(2 3)", "Falta un operador, como + o × (posición 4)"),
            ("2+*3", "Falta un número antes de «*» (posición 3)"),
            ("()", "Falta un número antes de «)» (posición 2)"),
            ("2)", "Este paréntesis no se abre antes (posición 2)"),
            ("ñ+hola", "No se entiende «ñ» (posición 1)"),
            ("2+hola", "No se entiende «hola» (posición 3)"),
            ("2 & 3", "No se entiende «&» (posición 3)"),
            ("(2 & 3)", "No se entiende «&» (posición 4)"),
            ("raiz 9", "El número de la raíz va entre paréntesis (posición 6)"),
        ] {
            assert_eq!(error(source), message, "{source}");
        }
    }

    #[test]
    fn a_huge_calculation_ends_at_once() {
        let start = Instant::now();
        for source in ["9^9^9", "9^9^9^9", "2^5000", "10^1000*10^1000", "(1/3)^9999999", "-9^99999999999999999999999", "1.5^(10^30)"] {
            assert!(error(source).contains("demasiado"), "{source}");
        }
        assert_eq!([result("1^(10^30)"), result("(-1)^(10^30+1)"), result("0^(10^30)")], ["1", "-1", "0"]);
        assert!(error(&"(".repeat(500)).contains("dentro de otras"));
        assert!(error(&"2^".repeat(400)).contains("dentro de otras"));
        assert!(error(&"1+".repeat(600)).contains("larga"));
        // The worst ones that fit.
        let _ = calculate(&(1..180).map(|n| format!("1/{}", n * 7 + 1)).collect::<Vec<_>>().join("+"));
        let _ = calculate(&vec!["√2"; 200].join("*"));
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    }

    #[test]
    fn shows_the_result_while_it_is_written() {
        let mut tool = Driver::new(show);
        assert_eq!(tool.output("Resultado"), "");
        assert_eq!(tool.type_in("source", "0,1+0,2").output("Resultado"), "0,3");
        tool.type_in("source", "0,1+");
        assert_eq!((tool.output("Resultado"), tool.error()), ("", None));
        assert_eq!(&*tool.view.find("missing").unwrap().text, "Falta un número al final.");
        tool.type_in("source", "1/0");
        assert_eq!(tool.error(), Some("No se puede dividir entre cero (posición 2)"));
        assert!(tool.view.find("source").unwrap().invalid);
        tool.type_in("source", "1.234/3");
        assert!(tool.view.find("decimal").is_some() && tool.view.find("rounded").is_some());
    }
}
