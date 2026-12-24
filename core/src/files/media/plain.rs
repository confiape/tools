//! MP3 and WAV: files that are only sound, one piece after another.

use std::io::Write;

use super::{Audio, Info, Range, cut};
use crate::error::Result;
use crate::files::{Input, Job, Made, names, unwritable};

pub enum Plain {
    Mp3(Mp3),
    Wav(Wav),
}

pub struct Mp3 {
    data: memmap2::Mmap,
    /// Title, author, cover and the like, which go before the sound.
    tags: usize,
    /// Where each piece starts, and the end of the last one.
    frames: Vec<usize>,
    head: Head,
}

pub struct Wav {
    data: memmap2::Mmap,
    format: std::ops::Range<usize>,
    sound: std::ops::Range<usize>,
    rate: u32,
    channels: u16,
    /// Bytes of one value of every channel, and in one second.
    unit: usize,
    second: usize,
    codec: &'static str,
}

/// First four bytes of a piece of MP3.
#[derive(Clone, Copy)]
struct Head {
    bytes: [u8; 4],
    rate: u32,
    channels: u16,
    size: usize,
    /// How many values of each channel it has.
    samples: u32,
}

impl Head {
    fn read(data: &[u8]) -> Option<Self> {
        let bytes: [u8; 4] = data.get(..4)?.try_into().ok()?;
        let [first, second, third, fourth] = bytes;
        let (version, layer) = (second >> 3 & 3, second >> 1 & 3);
        if first != 0xff || second & 0xe0 != 0xe0 || version == 1 || layer != 1 {
            return None;
        }
        let is_one = version == 3;
        let table: [u32; 14] = if is_one { [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320] } else { [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160] };
        let bits = table.get(usize::from(third >> 4).checked_sub(1)?)? * 1000;
        let rate = [44_100, 48_000, 32_000].get(usize::from(third >> 2 & 3))? / match version {
            3 => 1,
            2 => 2,
            _ => 4,
        };
        let samples = if is_one { 1152 } else { 576 };
        let size = (samples / 8 * bits / rate + u32::from(third >> 1 & 1)) as usize;
        Some(Self { bytes, rate, channels: if fourth >> 6 == 3 { 1 } else { 2 }, size, samples })
    }

    /// Bytes between the header and the content, or what goes in its place.
    fn side(&self) -> usize {
        match (self.samples, self.channels) {
            (1152, 1) => 17,
            (1152, _) => 32,
            (_, 1) => 9,
            _ => 17,
        }
    }

    fn is_like(&self, other: &Self) -> bool {
        self.rate == other.rate && self.samples == other.samples
    }
}

pub fn read(input: &Input) -> Result<Option<Plain>> {
    let data = input.map()?;
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        return Ok(read_wav(data).map(Plain::Wav));
    }
    Ok(read_mp3(data).map(Plain::Mp3))
}

fn read_mp3(data: memmap2::Mmap) -> Option<Mp3> {
    let tags = if data.starts_with(b"ID3") {
        let size = data.get(6..10)?;
        10 + size.iter().fold(0, |sum, &byte| sum << 7 | usize::from(byte & 0x7f)) + if data[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    // Some files have zeros after the tags. Two pieces in a row are hardly a coincidence.
    let start = (tags..data.len().min(tags.checked_add(64 * 1024)?)).find(|&at| {
        let head = data.get(at..).and_then(Head::read);
        head.is_some_and(|head| data.get(at + head.size..).and_then(Head::read).is_some_and(|next| next.is_like(&head)))
    })?;
    let head = Head::read(&data[start..])?;
    let mut frames = vec![start];
    let mut at = start;
    // What follows can be other tags.
    while let Some(next) = data.get(at..).and_then(Head::read).filter(|next| next.is_like(&head) && at + next.size <= data.len()) {
        at += next.size;
        frames.push(at);
    }
    // The first one can be only a table with the length of the rest.
    let first = &data[start..start + head.size];
    let has_table = [4 + head.side(), 36].iter().any(|&at| matches!(first.get(at..at + 4), Some(b"Xing" | b"Info" | b"VBRI")));
    if has_table {
        frames.remove(0);
    }
    (frames.len() > 1).then_some(Mp3 { data, tags: tags.min(start), frames, head })
}

fn read_wav(data: memmap2::Mmap) -> Option<Wav> {
    let mut at: usize = 12;
    let (mut format, mut sound) = (None, None);
    while let Some(head) = data.get(at..at + 8) {
        let size = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(data.len());
        match &head[..4] {
            b"fmt " => format = Some(start..end),
            b"data" => sound = Some(start..end),
            _ => {}
        }
        if format.is_some() && sound.is_some() {
            break;
        }
        at = start.checked_add(size)?.checked_next_multiple_of(2)?;
    }
    let (format, sound) = (format?, sound?);
    let values = data.get(format.clone())?;
    let short = |at: usize| values.get(at..at + 2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
    let long = |at: usize| Some(u32::from(short(at)?) | u32::from(short(at + 2)?) << 16);
    let (kind, channels, rate, second, unit) = (short(0)?, short(2)?, long(4)?, long(8)? as usize, usize::from(short(12)?));
    let codec = match if kind == 0xfffe { short(24)? } else { kind } {
        1 => "PCM",
        3 => "PCM decimal",
        _ => "WAV",
    };
    (rate > 0 && second > 0 && unit > 0 && channels > 0 && sound.len() >= unit).then_some(Wav { format, sound, rate, channels, unit, second, codec, data })
}

impl Plain {
    fn seconds(&self) -> f64 {
        match self {
            Self::Mp3(mp3) => (mp3.frames.len() - 1) as f64 * mp3.frame_seconds(),
            Self::Wav(wav) => wav.sound.len() as f64 / wav.second as f64,
        }
    }

    pub fn info(&self) -> Info {
        let audio = match self {
            Self::Mp3(mp3) => Audio { codec: "MP3".into(), rate: mp3.head.rate, channels: mp3.head.channels },
            Self::Wav(wav) => Audio { codec: wav.codec.into(), rate: wav.rate, channels: wav.channels },
        };
        Info { seconds: Some(self.seconds()), audio: Some(audio), can_cut: true, ..Info::default() }
    }

    pub fn cut(&self, range: &Range, input: &Input, job: &Job) -> Result<Made> {
        cut::check(range, self.seconds())?;
        let extension = if matches!(self, Self::Mp3(_)) { "mp3" } else { "wav" };
        let (mut file, path) = job.create(&names::derived(&input.name, " (recorte)", extension))?;
        let pieces = match self {
            Self::Mp3(mp3) => mp3.part(range),
            Self::Wav(wav) => wav.part(range),
        };
        let total = pieces.iter().map(|piece| piece.len() as u64).sum();
        let mut done = 0;
        for part in pieces.iter().flat_map(|piece| piece.chunks(1024 * 1024)) {
            job.progress(done, total, "")?;
            file.write_all(part).map_err(|error| unwritable(&error))?;
            done += part.len() as u64;
        }
        let before = match self {
            Self::Mp3(mp3) => mp3.data.len(),
            Self::Wav(wav) => wav.data.len(),
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Ok(Made { name, count: 1, before: before as u64, after: total, notes: Vec::new() })
    }
}

impl Mp3 {
    fn frame_seconds(&self) -> f64 {
        f64::from(self.head.samples) / f64::from(self.head.rate)
    }

    /// The tags, a new table with the length, and the pieces.
    fn part(&self, range: &Range) -> Vec<std::borrow::Cow<'_, [u8]>> {
        let count = self.frames.len() - 1;
        let from = ((range.start / self.frame_seconds()) as usize).min(count - 1);
        let to = range.end.map_or(count, |end| ((end / self.frame_seconds()).ceil() as usize).clamp(from + 1, count));
        let sound = &self.data[self.frames[from]..self.frames[to]];
        let mut table = self.head.bytes;
        table[1] |= 1;
        // A size in which it always fits.
        table[2] = table[2] & 0x0c | 0x50;
        let mut table = table.to_vec();
        let size = Head::read(&table).map_or(0, |head| head.size);
        table.resize(4 + self.head.side(), 0);
        // The number of pieces and the number of bytes.
        table.extend(b"Xing\0\0\0\x03");
        table.extend(((to - from) as u32).to_be_bytes());
        table.extend(((size + sound.len()) as u32).to_be_bytes());
        table.resize(size.max(table.len()), 0);
        vec![self.data[..self.tags].into(), table.into(), sound.into()]
    }
}

impl Wav {
    fn part(&self, range: &Range) -> Vec<std::borrow::Cow<'_, [u8]>> {
        let place = |seconds: f64| (((seconds * self.second as f64) as usize) / self.unit * self.unit).min(self.sound.len() / self.unit * self.unit);
        let from = place(range.start);
        let to = range.end.map_or(place(f64::MAX), place).max(from + self.unit).min(self.sound.len());
        let sound = &self.data[self.sound.start + from..self.sound.start + to];
        let format = &self.data[self.format.clone()];
        let padding = sound.len() % 2;
        let mut head = b"RIFF".to_vec();
        head.extend(((4 + 8 + format.len().next_multiple_of(2) + 8 + sound.len() + padding) as u32).to_le_bytes());
        head.extend(b"WAVEfmt ");
        head.extend((format.len() as u32).to_le_bytes());
        head.extend(format);
        head.resize(head.len().next_multiple_of(2), 0);
        head.extend(b"data");
        head.extend((sound.len() as u32).to_le_bytes());
        vec![head.into(), sound.into(), vec![0; padding].into()]
    }
}
