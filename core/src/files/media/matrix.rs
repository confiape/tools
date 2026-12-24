//! How an MP4 says that its video has to be turned, as the ones of phones do.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The nine numbers of the matrix, and the size at which it is shown.
const SIZE: usize = 44;
const MAX_INDEX: u64 = 64 * 1024 * 1024;

pub struct Matrix {
    /// Where it is in the file.
    pub at: u64,
    pub bytes: [u8; SIZE],
}

impl Matrix {
    /// Quarters to the right.
    pub fn quarters(&self) -> u8 {
        let number = |at: usize| i32::from_be_bytes(self.bytes[at * 4..][..4].try_into().expect("four bytes"));
        match (number(0).signum(), number(1).signum(), number(3).signum(), number(4).signum()) {
            (0, 1, -1, 0) => 1,
            (-1, 0, 0, -1) => 2,
            (0, -1, 1, 0) => 3,
            _ => 0,
        }
    }
}

/// Boxes of a part: their type, where their content starts, and the content.
fn boxes(data: &[u8]) -> impl Iterator<Item = (&[u8], usize, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let head = data.get(at..at + 8)?;
        let size = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        let content = data.get(at + 8..at.checked_add(size)?)?;
        let start = at + 8;
        at += size;
        Some((&head[4..8], start, content))
    })
}

/// The one of the first video of an MP4.
pub fn read(file: &mut File) -> Option<Matrix> {
    let end = file.seek(SeekFrom::End(0)).ok()?;
    let (mut at, mut steps) = (0, 0);
    let (start, index) = loop {
        steps += 1;
        if at + 8 > end || steps > 100_000 {
            return None;
        }
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head[..8]).ok()?;
        let (size, header) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => (end - at, 8),
            1 => {
                file.read_exact(&mut head[8..]).ok()?;
                (u64::from_be_bytes(head[8..].try_into().ok()?), 16)
            }
            size => (u64::from(size), 8),
        };
        if size < header {
            return None;
        }
        if &head[4..8] == b"moov" {
            let mut index = Vec::new();
            file.take((size - header).min(MAX_INDEX)).read_to_end(&mut index).ok()?;
            break (at + header, index);
        }
        at = at.checked_add(size)?;
    };
    boxes(&index).filter(|(kind, ..)| *kind == b"trak").find_map(|(_, track_at, track)| {
        let media = boxes(track).find(|(kind, ..)| *kind == b"mdia")?.2;
        let handler = boxes(media).find(|(kind, ..)| *kind == b"hdlr")?.2;
        if handler.get(8..12) != Some(b"vide") {
            return None;
        }
        let (_, header_at, header) = boxes(track).find(|(kind, ..)| *kind == b"tkhd")?;
        let own = if header.first() == Some(&1) { 52 } else { 40 };
        let bytes = header.get(own..own + SIZE)?.try_into().ok()?;
        Some(Matrix { at: start + (track_at + header_at + own) as u64, bytes })
    })
}
