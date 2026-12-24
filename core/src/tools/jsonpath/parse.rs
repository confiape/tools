use crate::{Error, Result};

#[derive(Debug)]
pub struct Query {
    /// Starts at "@" instead of "$".
    pub relative: bool,
    pub segments: Vec<Segment>,
}

#[derive(Debug)]
pub struct Segment {
    pub descendant: bool,
    pub selectors: Vec<Selector>,
}

#[derive(Debug)]
pub enum Selector {
    Name(String),
    Wildcard,
    Index(i64),
    Slice(Option<i64>, Option<i64>, i64),
    Filter(Logical),
}

#[derive(Debug)]
pub enum Logical {
    Or(Vec<Logical>),
    And(Vec<Logical>),
    Not(Box<Logical>),
    Compare(Comparable, Comparison, Comparable),
    Exists(Query),
    Call(Call),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    Different,
    LessOrEqual,
    GreaterOrEqual,
    Less,
    Greater,
}

#[derive(Debug)]
pub enum Comparable {
    Text(String),
    Number(f64),
    Bool(bool),
    Null,
    Query(Query),
    Call(Call),
}

#[derive(Debug)]
pub enum Call {
    Length(Box<Comparable>),
    Count(Query),
    Value(Query),
    /// The whole text has to match, or only a part of it.
    Match(Box<Comparable>, Box<Comparable>, bool),
}

impl Query {
    /// Gives one value at most.
    fn is_singular(&self) -> bool {
        self.segments.iter().all(|segment| !segment.descendant && matches!(segment.selectors[..], [Selector::Name(_) | Selector::Index(_)]))
    }
}

const INCOMPLETE: &str = "la consulta está incompleta";
const TYPES: &str = "esa función o comparación no admite este tipo de resultado; suele hacer falta una ruta a un solo valor";
const INDEX: &str = "índice no válido";
const MAX_DEPTH: usize = 100;

pub fn parse(source: &str) -> Result<Query> {
    let mut parser = Parser { source, pos: 0, depth: 0 };
    if !source.starts_with('$') {
        return Err(Error::at("la consulta debe empezar por «$»", source, 0));
    }
    let query = parser.query()?;
    if parser.pos < source.len() {
        return parser.fail("sobra texto al final de la consulta", parser.pos);
    }
    Ok(query)
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    depth: usize,
}

/// Operand of a comparison, before knowing whether it is compared.
enum Operand {
    Value(Comparable),
    /// `match` and `search` give true or false, not a value.
    Test(Call),
}

impl<'a> Parser<'a> {
    fn fail<T>(&self, reason: &str, at: usize) -> Result<T> {
        Err(Error::at(reason, self.source, at))
    }

    fn expected<T>(&self, what: &str) -> Result<T> {
        if self.pos >= self.source.len() {
            return self.fail(INCOMPLETE, self.pos);
        }
        self.fail(&format!("sintaxis no válida: se esperaba {what}"), self.pos)
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.pos += text.len();
        }
        found
    }

    fn skip_blanks(&mut self) {
        let rest = self.rest();
        self.pos += rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
    }

    /// Reads from "$" or "@", which must be there.
    fn query(&mut self) -> Result<Query> {
        let relative = self.peek() == Some('@');
        self.pos += 1;
        let mut segments = Vec::new();
        loop {
            let start = self.pos;
            self.skip_blanks();
            let descendant = self.eat("..");
            let selectors = if self.peek() == Some('[') {
                self.bracketed()?
            } else if descendant || self.eat(".") {
                self.shorthand()?
            } else {
                self.pos = start;
                return Ok(Query { relative, segments });
            };
            segments.push(Segment { descendant, selectors });
        }
    }

    fn shorthand(&mut self) -> Result<Vec<Selector>> {
        if self.eat("*") {
            return Ok(vec![Selector::Wildcard]);
        }
        let is_first = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
        let rest = self.rest();
        if !rest.starts_with(is_first) {
            return self.expected("un nombre, «*» o «[»");
        }
        let name = &rest[..rest.find(|c: char| !is_first(c) && !c.is_ascii_digit()).unwrap_or(rest.len())];
        self.pos += name.len();
        Ok(vec![Selector::Name(name.into())])
    }

    fn bracketed(&mut self) -> Result<Vec<Selector>> {
        self.pos += 1;
        let mut selectors = Vec::new();
        loop {
            self.skip_blanks();
            selectors.push(self.selector()?);
            self.skip_blanks();
            if self.eat("]") {
                return Ok(selectors);
            }
            if !self.eat(",") {
                return self.expected("«,» o «]»");
            }
        }
    }

    fn selector(&mut self) -> Result<Selector> {
        match self.peek() {
            Some('*') => {
                self.pos += 1;
                Ok(Selector::Wildcard)
            }
            Some('?') => {
                self.pos += 1;
                self.skip_blanks();
                Ok(Selector::Filter(self.logical()?))
            }
            Some('\'' | '"') => Ok(Selector::Name(self.string()?)),
            Some(':' | '-' | '0'..='9') => {
                let start = self.index()?;
                self.skip_blanks();
                if !self.eat(":") {
                    return Ok(Selector::Index(start.unwrap_or_default()));
                }
                self.skip_blanks();
                let end = self.index()?;
                self.skip_blanks();
                let mut step = None;
                if self.eat(":") {
                    self.skip_blanks();
                    step = self.index()?;
                }
                Ok(Selector::Slice(start, end, step.unwrap_or(1)))
            }
            _ => self.expected("un nombre entre comillas, un índice, «*» o «?»"),
        }
    }

    fn index(&mut self) -> Result<Option<i64>> {
        let start = self.pos;
        let is_negative = self.eat("-");
        let digits = self.digits();
        if digits.is_empty() && !is_negative {
            return Ok(None);
        }
        let value = digits.parse::<i64>().ok().filter(|&value| value < 1 << 53);
        match value {
            Some(0) if is_negative || digits.len() > 1 => self.fail(INDEX, start),
            Some(value) if value == 0 || !digits.starts_with('0') => Ok(Some(if is_negative { -value } else { value })),
            _ => self.fail(INDEX, start),
        }
    }

    fn digits(&mut self) -> &'a str {
        let rest = self.rest();
        let digits = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
        self.pos += digits.len();
        digits
    }

    fn string(&mut self) -> Result<String> {
        let quote = self.peek().unwrap_or('"');
        self.pos += 1;
        let mut out = String::new();
        loop {
            let start = self.pos;
            let Some(c) = self.peek() else { return self.fail(INCOMPLETE, start) };
            self.pos += c.len_utf8();
            match c {
                _ if c == quote => return Ok(out),
                '\0'..='\x1f' => return self.fail("sintaxis no válida: carácter de control dentro del texto", start),
                '\\' => {
                    let Some(escape) = self.peek() else { return self.fail(INCOMPLETE, self.pos) };
                    self.pos += escape.len_utf8();
                    out.push(match escape {
                        'b' => '\x08',
                        'f' => '\x0c',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        '/' | '\\' => escape,
                        _ if escape == quote => escape,
                        'u' => match self.unicode() {
                            Some(c) => c,
                            None => return self.fail("sintaxis no válida: escape Unicode incorrecto", start),
                        },
                        _ => return self.fail("sintaxis no válida: secuencia de escape desconocida", start),
                    });
                }
                _ => out.push(c),
            }
        }
    }

    fn unicode(&mut self) -> Option<char> {
        let mut unit = || {
            let digits = self.rest().get(..4).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))?;
            self.pos += 4;
            u16::from_str_radix(digits, 16).ok()
        };
        let first = unit()?;
        let mut units = vec![first];
        if (0xd800..0xdc00).contains(&first) {
            if !self.eat("\\u") {
                return None;
            }
            let digits = self.rest().get(..4).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))?;
            self.pos += 4;
            units.push(u16::from_str_radix(digits, 16).ok()?);
        }
        char::decode_utf16(units).next()?.ok()
    }

    // Conditions.

    fn logical(&mut self) -> Result<Logical> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.fail("la consulta tiene demasiados niveles", self.pos);
        }
        let result = self.chain("||", |parser| parser.chain("&&", Self::basic, Logical::And), Logical::Or);
        self.depth -= 1;
        result
    }

    fn chain(&mut self, operator: &str, mut item: impl FnMut(&mut Self) -> Result<Logical>, join: fn(Vec<Logical>) -> Logical) -> Result<Logical> {
        let first = item(self)?;
        let mut items = vec![first];
        loop {
            let start = self.pos;
            self.skip_blanks();
            if !self.eat(operator) {
                self.pos = start;
                break;
            }
            self.skip_blanks();
            items.push(item(self)?);
        }
        Ok(if items.len() == 1 { items.remove(0) } else { join(items) })
    }

    fn basic(&mut self) -> Result<Logical> {
        let start = self.pos;
        if self.eat("!") {
            self.skip_blanks();
            let inner = self.basic()?;
            if matches!(inner, Logical::Compare(..) | Logical::Not(_)) {
                return self.fail("sintaxis no válida: para negar una comparación, ponla entre paréntesis", start);
            }
            return Ok(Logical::Not(Box::new(inner)));
        }
        if self.eat("(") {
            self.skip_blanks();
            let inner = self.logical()?;
            self.skip_blanks();
            if !self.eat(")") {
                return self.expected("«)»");
            }
            // As a group, it can be negated whatever it is.
            return Ok(Logical::And(vec![inner]));
        }
        let left = self.operand()?;
        let end = self.pos;
        self.skip_blanks();
        let operator = [
            ("==", Comparison::Equal),
            ("!=", Comparison::Different),
            ("<=", Comparison::LessOrEqual),
            (">=", Comparison::GreaterOrEqual),
            ("<", Comparison::Less),
            (">", Comparison::Greater),
        ];
        let Some((_, operator)) = operator.into_iter().find(|(text, _)| self.eat(text)) else {
            if self.peek() == Some('=') {
                return self.fail("para comparar se usa «==»", self.pos);
            }
            self.pos = end;
            return match left {
                Operand::Test(call) => Ok(Logical::Call(call)),
                Operand::Value(Comparable::Query(query)) => Ok(Logical::Exists(query)),
                Operand::Value(Comparable::Call(_)) => self.fail(TYPES, start),
                Operand::Value(_) => {
                    self.skip_blanks();
                    self.expected("una comparación")
                }
            };
        };
        let left = self.comparable(left, start)?;
        self.skip_blanks();
        let start = self.pos;
        let right = self.operand()?;
        Ok(Logical::Compare(left, operator, self.comparable(right, start)?))
    }

    /// Checks that an operand gives one value.
    fn comparable(&self, operand: Operand, start: usize) -> Result<Comparable> {
        match operand {
            Operand::Value(Comparable::Query(query)) if !query.is_singular() => self.fail(TYPES, start),
            Operand::Value(value) => Ok(value),
            Operand::Test(_) => self.fail(TYPES, start),
        }
    }

    fn operand(&mut self) -> Result<Operand> {
        let start = self.pos;
        let value = match self.peek() {
            Some('$' | '@') => Comparable::Query(self.query()?),
            Some('\'' | '"') => Comparable::Text(self.string()?),
            Some('-' | '0'..='9') => Comparable::Number(self.number()?),
            Some(c) if c.is_ascii_lowercase() => {
                let rest = self.rest();
                let word = &rest[..rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(rest.len())];
                self.pos += word.len();
                match word {
                    _ if self.eat("(") => return self.call(word, start),
                    "true" => Comparable::Bool(true),
                    "false" => Comparable::Bool(false),
                    "null" => Comparable::Null,
                    _ => {
                        self.pos = start;
                        return self.expected("«@», «$», un valor o una función");
                    }
                }
            }
            _ => return self.expected("«@», «$», un valor o una función"),
        };
        Ok(Operand::Value(value))
    }

    fn number(&mut self) -> Result<f64> {
        let start = self.pos;
        self.eat("-");
        let whole = self.digits();
        let mut valid = !whole.is_empty() && (whole == "0" || !whole.starts_with('0'));
        if self.eat(".") {
            valid &= !self.digits().is_empty();
        }
        if self.eat("e") || self.eat("E") {
            let _ = self.eat("+") || self.eat("-");
            valid &= !self.digits().is_empty();
        }
        match self.source[start..self.pos].parse() {
            Ok(value) if valid => Ok(value),
            _ => self.fail("sintaxis no válida: el número está mal escrito", start),
        }
    }

    fn call(&mut self, name: &str, start: usize) -> Result<Operand> {
        if !matches!(name, "length" | "count" | "value" | "match" | "search") {
            return self.fail(&format!("función desconocida '{name}'"), start);
        }
        let mut arguments = Vec::new();
        self.skip_blanks();
        while !self.eat(")") {
            if !arguments.is_empty() && !self.eat(",") {
                return self.expected("«,» o «)»");
            }
            self.skip_blanks();
            let at = self.pos;
            arguments.push((self.operand()?, at));
            self.skip_blanks();
        }
        let wanted = if matches!(name, "match" | "search") { 2 } else { 1 };
        if arguments.len() != wanted {
            let plural = if wanted == 1 { "un argumento" } else { "dos argumentos" };
            return self.fail(&format!("{name}() necesita {plural}"), start);
        }
        let mut arguments = arguments.into_iter();
        let mut next = || arguments.next().expect("counted above");
        if matches!(name, "count" | "value") {
            let (Operand::Value(Comparable::Query(query)), _) = next() else { return self.fail(TYPES, start) };
            let call = if name == "count" { Call::Count(query) } else { Call::Value(query) };
            return Ok(Operand::Value(Comparable::Call(call)));
        }
        let mut value = || {
            let (operand, at) = next();
            self.comparable(operand, at).map(Box::new)
        };
        if name == "length" {
            return Ok(Operand::Value(Comparable::Call(Call::Length(value()?))));
        }
        Ok(Operand::Test(Call::Match(value()?, value()?, name == "match")))
    }
}
