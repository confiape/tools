use std::fmt;

/// Error whose message is written for the user (in Spanish).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    /// What went wrong, without the position.
    pub reason: String,
    /// Byte offset in the user's text.
    pub offset: Option<usize>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        Self { reason: message.clone(), message, offset: None }
    }

    /// Error at a position of the user's text, such as a syntax error.
    pub fn at(reason: impl Into<String>, source: &str, offset: usize) -> Self {
        let reason = reason.into();
        let (line, column) = line_column(source, offset);
        Self { message: format!("Línea {line}, columna {column}: {reason}"), reason, offset: Some(offset) }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Line and column, from 1, counting characters. Understands every line ending.
pub fn line_column(source: &str, offset: usize) -> (usize, usize) {
    let mut end = offset.min(source.len());
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    let before = &source[..end];
    let bytes = before.as_bytes();
    let mut line = 1;
    let mut start = 0;
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' || (byte == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
            line += 1;
            start = i + 1;
        }
    }
    (line, before[start..].chars().count() + 1)
}

/// Same as [`line_column`], for many positions of one text.
pub struct Lines {
    starts: Vec<usize>,
}

impl Lines {
    pub fn new(source: &str) -> Self {
        let bytes = source.as_bytes();
        let ends = |&i: &usize| bytes[i] == b'\n' || (bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n'));
        Self { starts: std::iter::once(0).chain((0..bytes.len()).filter(ends).map(|i| i + 1)).collect() }
    }

    pub fn position(&self, source: &str, offset: usize) -> (usize, usize) {
        let mut end = offset.min(source.len());
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        let line = self.starts.partition_point(|&start| start <= end);
        (line, source[self.starts[line - 1]..end].chars().count() + 1)
    }
}
