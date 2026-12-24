//! Writes a PDF from start to end, without keeping it in memory.

use std::fs::File;
use std::io::{self, BufWriter, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;

/// Objects that go together in a compressed stream.
const GROUP: usize = 100;

#[derive(Clone, Copy)]
enum Entry {
    Free,
    At(u64),
    /// Number of the stream that has it, and its position there.
    Inside(u32, u16),
}

pub struct Writer {
    out: BufWriter<File>,
    at: u64,
    /// By object number. The first one is not used.
    entries: Vec<Entry>,
    waiting: Vec<(u32, Vec<u8>)>,
}

impl Writer {
    pub fn new(file: File, version: &str) -> io::Result<Self> {
        let mut writer = Self { out: BufWriter::with_capacity(256 * 1024, file), at: 0, entries: vec![Entry::Free], waiting: Vec::new() };
        // The second line tells other programs that it is not text.
        writer.write(format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").as_bytes())?;
        Ok(writer)
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.at += bytes.len() as u64;
        self.out.write_all(bytes)
    }

    /// Number for an object that is written later.
    pub fn reserve(&mut self) -> u32 {
        self.entries.push(Entry::Free);
        self.entries.len() as u32 - 1
    }

    /// Any object but a stream.
    pub fn object(&mut self, id: u32, body: Vec<u8>) -> io::Result<()> {
        self.waiting.push((id, body));
        if self.waiting.len() == GROUP { self.flush() } else { Ok(()) }
    }

    /// `dict` has the entries of its dictionary but the length.
    pub fn stream(&mut self, id: u32, dict: &[u8], data: &[u8]) -> io::Result<()> {
        self.entries[id as usize] = Entry::At(self.at);
        self.write(format!("{id} 0 obj\n<<").as_bytes())?;
        self.write(dict)?;
        self.write(format!("/Length {}>>\nstream\n", data.len()).as_bytes())?;
        self.write(data)?;
        self.write(b"\nendstream\nendobj\n")
    }

    /// Same, compressing the data.
    pub fn compressed(&mut self, id: u32, dict: &[u8], data: &[u8]) -> io::Result<()> {
        let mut dict = dict.to_vec();
        dict.extend(b"/Filter/FlateDecode");
        self.stream(id, &dict, &deflate(data))
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        let waiting = std::mem::take(&mut self.waiting);
        let id = self.reserve();
        let (mut index, mut bodies) = (String::new(), Vec::new());
        for (position, (object, body)) in waiting.iter().enumerate() {
            index.push_str(&format!("{object} {} ", bodies.len()));
            bodies.extend(body);
            bodies.push(b'\n');
            self.entries[*object as usize] = Entry::Inside(id, position as u16);
        }
        let dict = format!("/Type/ObjStm/N {}/First {}", waiting.len(), index.len());
        self.compressed(id, dict.as_bytes(), &[index.as_bytes(), &bodies].concat())
    }

    /// Writes the index of the objects.
    pub fn finish(mut self, root: u32, info: Option<u32>) -> io::Result<()> {
        self.flush()?;
        let id = self.reserve();
        let start = self.at;
        self.entries[id as usize] = Entry::At(start);
        let mut table = Vec::with_capacity(self.entries.len() * 9);
        for (number, entry) in self.entries.iter().enumerate() {
            let (kind, first, second) = match *entry {
                Entry::Free => (0, 0, if number == 0 { u16::MAX } else { 0 }),
                Entry::At(at) => (1, at, 0),
                Entry::Inside(stream, position) => (2, u64::from(stream), position),
            };
            table.push(kind);
            table.extend(&first.to_be_bytes()[2..]);
            table.extend(second.to_be_bytes());
        }
        let info = info.map(|info| format!("/Info {info} 0 R")).unwrap_or_default();
        // Only has to be different from the one of other files.
        let mark = {
            use std::hash::{BuildHasher, Hasher, RandomState};
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(start);
            format!("{:016x}{:016x}", hasher.finish(), start)
        };
        let dict = format!("/Type/XRef/Size {}/W[1 6 2]/Root {root} 0 R{info}/ID[<{mark}><{mark}>]", self.entries.len());
        self.compressed(id, dict.as_bytes(), &table)?;
        self.write(format!("startxref\n{start}\n%%EOF\n").as_bytes())?;
        self.out.flush()
    }
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(data).expect("memory does not fail");
    encoder.finish().expect("memory does not fail")
}

/// Appends a name such as /Font.
pub fn name(out: &mut Vec<u8>, name: &[u8]) {
    out.push(b'/');
    for &byte in name {
        if byte.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&byte) {
            out.push(byte);
        } else {
            out.extend(format!("#{byte:02X}").as_bytes());
        }
    }
}

pub fn string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'(');
    for &byte in text {
        match byte {
            b'(' | b')' | b'\\' => out.extend([b'\\', byte]),
            b'\r' => out.extend(b"\\r"),
            b'\n' => out.extend(b"\\n"),
            byte => out.push(byte),
        }
    }
    out.push(b')');
}

/// Text for titles and other visible data.
pub fn text(out: &mut Vec<u8>, value: &str) {
    if value.is_ascii() {
        return string(out, value.as_bytes());
    }
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
    string(out, &bytes);
}

/// Never with an exponent, which PDF does not have.
pub fn number(out: &mut Vec<u8>, value: f64) {
    if !value.is_finite() {
        out.push(b'0');
    } else if value.fract() == 0.0 && value.abs() < 1e15 {
        out.extend(format!("{}", value as i64).as_bytes());
    } else {
        out.extend(format!("{value}").as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_values() {
        let mut out = Vec::new();
        name(&mut out, "A b/ñ#".as_bytes());
        string(&mut out, b"a(b)\\\r\n\xff");
        for value in [1.0, -0.5, 0.0000001, 1e20, f64::NAN] {
            out.push(b' ');
            number(&mut out, value);
        }
        text(&mut out, "ñ");
        assert_eq!(out, [&b"/A#20b#2F#C3#B1#23(a\\(b\\)\\\\\\r\\n\xff) 1 -0.5 0.0000001 100000000000000000000 0"[..], b"(\xfe\xff\0\xf1)"].concat());
    }
}
