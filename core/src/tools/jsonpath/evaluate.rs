use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use regex::Regex;

use super::Match;
use super::parse::{Call, Comparable, Comparison, Logical, Query, Segment, Selector};
use crate::json::{self, Node, Scalar};

/// Place of a node: the place of its parent and the step to it.
#[derive(Clone)]
enum Place<'a> {
    Root,
    Key(Rc<Place<'a>>, &'a str),
    Index(Rc<Place<'a>>, usize),
}

type Found<'a> = (&'a Node, Rc<Place<'a>>);

pub fn run<'a>(root: &'a Node, query: &Query) -> Vec<Match<'a>> {
    let evaluator = Evaluator { root, expressions: RefCell::default() };
    evaluator.query(query, root).into_iter().map(|(value, place)| Match { path: normalized(&place), value }).collect()
}

fn normalized(place: &Place) -> String {
    match place {
        Place::Root => "$".into(),
        Place::Index(parent, index) => format!("{}[{index}]", normalized(parent)),
        Place::Key(parent, key) => {
            let mut out = normalized(parent) + "['";
            for c in key.chars() {
                match c {
                    '\'' => out.push_str("\\'"),
                    '\\' => out.push_str("\\\\"),
                    '\x08' => out.push_str("\\b"),
                    '\x0c' => out.push_str("\\f"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\0'..='\x1f' => out.push_str(&format!("\\u{:04x}", c as u32)),
                    _ => out.push(c),
                }
            }
            out + "']"
        }
    }
}

/// Value in a comparison.
enum Value<'a> {
    Nothing,
    Null,
    Bool(bool),
    Number(f64),
    Text(Cow<'a, str>),
    Node(&'a Node),
}

struct Evaluator<'a> {
    root: &'a Node,
    /// Compiled expressions. `None` for those that are not valid.
    expressions: RefCell<HashMap<(String, bool), Option<Regex>>>,
}

impl<'a> Evaluator<'a> {
    fn query(&self, query: &Query, current: &'a Node) -> Vec<Found<'a>> {
        let start = if query.relative { current } else { self.root };
        let mut nodes = vec![(start, Rc::new(Place::Root))];
        for segment in &query.segments {
            nodes = self.segment(segment, nodes);
        }
        nodes
    }

    fn segment(&self, segment: &Segment, nodes: Vec<Found<'a>>) -> Vec<Found<'a>> {
        let mut out = Vec::new();
        for (node, place) in nodes {
            if segment.descendant {
                self.descend(segment, node, &place, &mut out);
            } else {
                self.select(&segment.selectors, node, &place, &mut out);
            }
        }
        out
    }

    fn descend(&self, segment: &Segment, node: &'a Node, place: &Rc<Place<'a>>, out: &mut Vec<Found<'a>>) {
        self.select(&segment.selectors, node, place, out);
        for (child, place) in children(node, place) {
            self.descend(segment, child, &place, out);
        }
    }

    fn select(&self, selectors: &[Selector], node: &'a Node, place: &Rc<Place<'a>>, out: &mut Vec<Found<'a>>) {
        for selector in selectors {
            match (selector, node) {
                (Selector::Wildcard, _) => out.extend(children(node, place)),
                (Selector::Filter(condition), _) => out.extend(children(node, place).into_iter().filter(|(child, _)| self.holds(condition, child))),
                (Selector::Name(name), Node::Object(entries)) => {
                    if let Some(entry) = entries.iter().find(|entry| entry.key == *name) {
                        out.push((&entry.value, Rc::new(Place::Key(place.clone(), &entry.key))));
                    }
                }
                (Selector::Index(index), Node::Array(items)) => {
                    let at = if *index < 0 { index + items.len() as i64 } else { *index };
                    if let Some((at, item)) = usize::try_from(at).ok().and_then(|at| Some((at, items.get(at)?))) {
                        out.push((item, Rc::new(Place::Index(place.clone(), at))));
                    }
                }
                (Selector::Slice(start, end, step), Node::Array(items)) => {
                    out.extend(slice(items.len(), *start, *end, *step).into_iter().map(|at| (&items[at], Rc::new(Place::Index(place.clone(), at)))));
                }
                _ => {}
            }
        }
    }

    fn holds(&self, condition: &Logical, current: &'a Node) -> bool {
        match condition {
            Logical::Or(items) => items.iter().any(|item| self.holds(item, current)),
            Logical::And(items) => items.iter().all(|item| self.holds(item, current)),
            Logical::Not(inner) => !self.holds(inner, current),
            Logical::Exists(query) => !self.query(query, current).is_empty(),
            Logical::Compare(left, comparison, right) => compare(&self.value(left, current), *comparison, &self.value(right, current)),
            Logical::Call(call) => matches!(self.call(call, current), Value::Bool(true)),
        }
    }

    fn value(&self, value: &Comparable, current: &'a Node) -> Value<'a> {
        match value {
            Comparable::Text(text) => Value::Text(text.clone().into()),
            Comparable::Number(number) => Value::Number(*number),
            Comparable::Bool(value) => Value::Bool(*value),
            Comparable::Null => Value::Null,
            Comparable::Query(query) => only(&self.query(query, current)),
            Comparable::Call(call) => self.call(call, current),
        }
    }

    fn call(&self, call: &Call, current: &'a Node) -> Value<'a> {
        match call {
            Call::Count(query) => Value::Number(self.query(query, current).len() as f64),
            Call::Value(query) => only(&self.query(query, current)),
            Call::Length(value) => match self.value(value, current) {
                Value::Text(text) => Value::Number(text.chars().count() as f64),
                Value::Node(Node::Array(items)) => Value::Number(items.len() as f64),
                Value::Node(Node::Object(entries)) => Value::Number(entries.len() as f64),
                _ => Value::Nothing,
            },
            Call::Match(text, pattern, whole) => match (self.value(text, current), self.value(pattern, current)) {
                (Value::Text(text), Value::Text(pattern)) => {
                    let mut expressions = self.expressions.borrow_mut();
                    let expression = expressions.entry((pattern.into_owned(), *whole)).or_insert_with_key(|(pattern, whole)| compile(pattern, *whole));
                    Value::Bool(expression.as_ref().is_some_and(|expression| expression.is_match(&text)))
                }
                _ => Value::Bool(false),
            },
        }
    }
}

fn children<'a>(node: &'a Node, place: &Rc<Place<'a>>) -> Vec<Found<'a>> {
    match node {
        Node::Literal(_) => Vec::new(),
        Node::Array(items) => items.iter().enumerate().map(|(at, item)| (item, Rc::new(Place::Index(place.clone(), at)))).collect(),
        Node::Object(entries) => entries.iter().map(|entry| (&entry.value, Rc::new(Place::Key(place.clone(), &entry.key)))).collect(),
    }
}

fn slice(length: usize, start: Option<i64>, end: Option<i64>, step: i64) -> Vec<usize> {
    let length = length as i64;
    let absolute = |at: i64| if at < 0 { length + at } else { at };
    let mut out = Vec::new();
    if step > 0 {
        let end = end.map_or(length, absolute).clamp(0, length);
        let mut at = start.map_or(0, absolute).clamp(0, length);
        while at < end {
            out.push(at as usize);
            at += step;
        }
    } else if step < 0 {
        let end = end.map_or(-1, absolute).clamp(-1, length - 1);
        let mut at = start.map_or(length - 1, absolute).clamp(-1, length - 1);
        while at > end {
            out.push(at as usize);
            at += step;
        }
    }
    out
}

fn only<'a>(nodes: &[Found<'a>]) -> Value<'a> {
    let [(node, _)] = nodes else { return Value::Nothing };
    match node {
        Node::Literal(raw) => match json::scalar(raw) {
            Scalar::Null => Value::Null,
            Scalar::Bool(value) => Value::Bool(value),
            Scalar::Number(raw) => Value::Number(raw.parse().unwrap_or(f64::NAN)),
            Scalar::String(text) => Value::Text(text.into()),
        },
        _ => Value::Node(node),
    }
}

fn compare(left: &Value, comparison: Comparison, right: &Value) -> bool {
    let equal = || match (left, right) {
        (Value::Nothing, Value::Nothing) | (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => a == b,
        (Value::Text(a), Value::Text(b)) => a == b,
        (Value::Node(a), Value::Node(b)) => same(a, b),
        _ => false,
    };
    let less = |left: &Value, right: &Value| match (left, right) {
        (Value::Number(a), Value::Number(b)) => a < b,
        (Value::Text(a), Value::Text(b)) => a < b,
        _ => false,
    };
    match comparison {
        Comparison::Equal => equal(),
        Comparison::Different => !equal(),
        Comparison::Less => less(left, right),
        Comparison::Greater => less(right, left),
        Comparison::LessOrEqual => less(left, right) || equal(),
        Comparison::GreaterOrEqual => less(right, left) || equal(),
    }
}

/// Same value, whatever way numbers and strings are written.
fn same(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Array(a), Node::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Node::Object(a), Node::Object(b)) => {
            a.len() == b.len() && a.iter().all(|entry| b.iter().any(|other| other.key == entry.key && same(&entry.value, &other.value)))
        }
        (Node::Literal(a), Node::Literal(b)) => match (json::scalar(a), json::scalar(b)) {
            (Scalar::Number(a), Scalar::Number(b)) => a.parse::<f64>().ok() == b.parse::<f64>().ok(),
            (a, b) => a == b,
        },
        _ => false,
    }
}

/// Expression of RFC 9485, where "." does not match line breaks.
fn compile(pattern: &str, whole: bool) -> Option<Regex> {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut in_class = false;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '[' => in_class = true,
            ']' => in_class = false,
            '.' if !in_class => {
                out.push_str("[^\\n\\r]");
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    Regex::new(&if whole { format!("^(?:{out})$") } else { out }).ok()
}
