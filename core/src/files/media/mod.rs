//! Video and audio: what a file has, cutting it, its sound apart, and GIF.
//!
//! What only moves the content of a file from one container to another is done
//! here and on any system. The pictures and the sound come from [`decode`],
//! with the decoders of the system.

mod audio;
pub mod cut;
mod decode;
mod gif;
mod matrix;
mod plain;
#[cfg(test)]
mod tests;

use std::io::{BufReader, Read, Seek, SeekFrom};

use serde::{Deserialize, Serialize};
use telluride::container::{self, Codec, Family, MuxError, Track, TrackKind};

use super::{Found, Input, Job};
use crate::error::{Error, Result};

pub use audio::BITRATES;
pub use gif::{MAX_FRAMES, MAX_WIDTH, Options as Gif, estimate, frames};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    /// Tells what a file has.
    Inspect,
    /// The sound as MP3, with these thousands of bits per second.
    Mp3(u32),
    /// The sound as it is, in a file of its own.
    Sound,
    Cut(Range),
    Gif(Gif),
}

impl Task {
    /// Whether it needs what Android only gives to the process of the application.
    pub fn needs_system(&self) -> bool {
        matches!(self, Self::Mp3(_) | Self::Gif(_))
    }
}

/// Part of a file, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Range {
    pub start: f64,
    /// Up to the end of the file without it.
    pub end: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Info {
    pub seconds: Option<f64>,
    pub video: Option<Video>,
    pub audio: Option<Audio>,
    /// Extension of a copy of its sound, when it can be made without encoding it again.
    pub copy: Option<String>,
    pub can_cut: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Video {
    pub codec: String,
    /// As it is seen, after turning it.
    pub width: u32,
    pub height: u32,
    /// Pictures in each second.
    pub rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Audio {
    pub codec: String,
    pub rate: u32,
    pub channels: u16,
}

pub fn run(task: &Task, input: &Input, job: &Job) -> Result<Found> {
    match task {
        Task::Inspect => inspect(input, job).map(Found::Media),
        Task::Mp3(bitrate) => audio::mp3(*bitrate, input, job).map(Found::Made),
        Task::Sound => cut::sound(input, job).map(Found::Made),
        Task::Cut(range) => match plain::read(input)? {
            Some(plain) => plain.cut(range, input, job),
            None => cut::cut(range, input, job),
        }
        .map(Found::Made),
        Task::Gif(options) => gif::make(options, input, job).map(Found::Made),
    }
}

/// File with its tracks and where each piece of them is.
struct Contents {
    family: Family,
    /// The first video and all the sounds.
    tracks: Vec<Track>,
    file: BufReader<std::fs::File>,
}

impl Contents {
    /// None when it is not of a family that can be read here.
    fn read(input: &Input) -> Result<Option<Self>> {
        const MAX_SOUNDS: usize = 16;
        let mut file = BufReader::with_capacity(256 * 1024, input.open()?);
        let mut start = [0; 12];
        let count = file.read(&mut start).map_err(|error| input.unreadable(&error))?;
        if container::sniff(&start[..count]).is_none() {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(0)).map_err(|error| input.unreadable(&error))?;
        let (family, all) = container::demux(&mut file).map_err(|error| explain(&error, input))?;
        let (mut video, mut sounds): (Vec<_>, Vec<_>) = all.into_iter().filter(|track| !track.samples.is_empty() && track.meta.timescale > 0).partition(|track| track.meta.kind == TrackKind::Video);
        video.truncate(1);
        sounds.truncate(MAX_SOUNDS);
        video.append(&mut sounds);
        if video.is_empty() {
            return Err(Error::new(format!("«{}» no tiene video ni sonido, o está incompleto", input.name)));
        }
        Ok(Some(Self { family, tracks: video, file }))
    }
}

/// When a sample is shown, in the ticks of its track.
fn time(track: &Track, at: usize) -> i64 {
    let sample = &track.samples[at];
    sample.dts + i64::from(sample.cto) + track.meta.delay - track.meta.media_time
}

fn seconds(track: &Track, ticks: i64) -> f64 {
    ticks as f64 / f64::from(track.meta.timescale)
}

/// When the content starts and ends, in seconds.
fn limits(tracks: &[Track]) -> (f64, f64) {
    let firsts: Vec<_> = tracks.iter().map(|track| ((0..track.samples.len()).map(|at| time(track, at)).min().unwrap_or(0), track.meta.timescale)).collect();
    let ends = tracks.iter().map(|track| seconds(track, (0..track.samples.len()).map(|at| time(track, at) + i64::from(track.samples[at].dur)).max().unwrap_or(0)));
    (container::origin_seconds(&firsts), ends.fold(0.0, f64::max))
}

fn inspect(input: &Input, job: &Job) -> Result<Info> {
    if let Some(plain) = plain::read(input)? {
        return Ok(plain.info());
    }
    let Some(contents) = Contents::read(input)? else {
        return ask_system(input, job);
    };
    let (start, end) = limits(&contents.tracks);
    let turns = matrix::read(&mut contents.file.into_inner()).map_or(0, |matrix| matrix.quarters());
    let mut info = Info { seconds: (end > start).then_some(end - start), can_cut: true, ..Info::default() };
    for track in &contents.tracks {
        let codec = codec_name(track);
        match track.meta.kind {
            TrackKind::Video => {
                let (width, height) = if turns % 2 == 1 { (track.meta.height, track.meta.width) } else { (track.meta.width, track.meta.height) };
                let own = track.samples.iter().map(|sample| i64::from(sample.dur)).sum();
                let length = seconds(track, own);
                info.video = Some(Video { codec, width, height, rate: (length > 0.0).then_some(track.samples.len() as f64 / length) });
            }
            TrackKind::Audio if info.audio.is_none() => {
                info.copy = cut::sound_extension(contents.family, track).map(str::to_owned);
                info.audio = Some(Audio { codec, rate: track.meta.sample_rate, channels: track.meta.channels });
            }
            TrackKind::Audio => {}
        }
    }
    Ok(info)
}

/// For the formats that only the system knows.
#[cfg(not(target_os = "android"))]
fn ask_system(input: &Input, job: &Job) -> Result<Info> {
    let sound = decode::Sounds::open(input, job).and_then(|mut sounds| Ok((sounds.duration(), sounds.next(job)?)));
    let picture = decode::Pictures::open(input, 0.0, job).and_then(|mut pictures| Ok((pictures.duration(), pictures.next(job)?)));
    if let (Err(error), Err(_)) = (&sound, &picture) {
        return Err(error.clone());
    }
    let (sound, picture) = (sound.unwrap_or_default(), picture.unwrap_or_default());
    Ok(Info {
        seconds: sound.0.into_iter().chain(picture.0).reduce(f64::max),
        video: picture.1.map(|picture| Video { width: picture.width as u32, height: picture.height as u32, ..Video::default() }),
        audio: sound.1.map(|sound| Audio { codec: String::new(), rate: sound.rate, channels: sound.channels }),
        ..Info::default()
    })
}

/// There, this process cannot ask. What is not known is left out, and the task tells the rest.
#[cfg(target_os = "android")]
fn ask_system(input: &Input, _job: &Job) -> Result<Info> {
    let extension = super::names::extension(&input.name);
    let has_video = !["aac", "aif", "aiff", "amr", "flac", "oga", "ogg", "opus", "wma"].contains(&extension.as_str());
    Ok(Info { video: has_video.then(Video::default), audio: Some(Audio::default()), ..Info::default() })
}

fn codec_name(track: &Track) -> String {
    match track.meta.codec {
        Codec::H264 => "H.264",
        Codec::H265 => "HEVC (H.265)",
        Codec::Av1 => "AV1",
        Codec::Vp9 => "VP9",
        Codec::Vp8 => "VP8",
        Codec::Aac => "AAC",
        Codec::Opus => "Opus",
        Codec::Vorbis => "Vorbis",
        Codec::Mp3 => "MP3",
        Codec::Other => {
            let own = track.meta.mp4_entry.as_deref().and_then(|entry| entry.get(4..8)).map(|name| String::from_utf8_lossy(name).trim().to_owned());
            // The way of QuickTime to say it.
            if own.as_deref() == Some("mp4a") {
                return "AAC".into();
            }
            return own.unwrap_or_else(|| track.meta.codec_id.trim_start_matches(['A', 'V', '_']).to_owned());
        }
    }
    .into()
}

fn explain(error: &MuxError, input: &Input) -> Error {
    eprintln!("tools-slint: {}: {error}", input.name);
    match error {
        MuxError::Io(text) if system_error(text).is_some() => Error::new(format!("No se pudo leer o guardar: {}", system_error(text).map(|error| super::disk::explain(&error)).unwrap_or_default())),
        MuxError::Unsupported(_) => Error::new(format!("«{}» tiene un contenido que no se puede copiar sin volver a codificarlo", input.name)),
        _ => Error::new(format!("«{}» está dañado o incompleto", input.name)),
    }
}

/// The error of the system in a text such as "No space left on device (os error 28)".
fn system_error(text: &str) -> Option<std::io::Error> {
    text.rsplit_once("(os error ")?.1.trim_end_matches(')').parse().ok().map(std::io::Error::from_raw_os_error)
}

/// Reads "1:02:03.5", "2:03" or "83,5" as seconds.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    let is_number = |part: &&str, has_point: bool| !part.is_empty() && part.len() <= 9 && part.bytes().all(|byte| byte.is_ascii_digit() || has_point && byte == b'.');
    let last = parts.len() - 1;
    if parts.len() > 3 || !parts.iter().enumerate().all(|(at, part)| is_number(part, at == last)) {
        return None;
    }
    let mut total = 0.0;
    for (at, part) in parts.iter().enumerate() {
        let value: f64 = part.parse().ok()?;
        if at > 0 && value >= 60.0 {
            return None;
        }
        total = total * 60.0 + value;
    }
    Some(total)
}

/// Seconds as "2:03.5" or "1:02:03".
pub fn show_time(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    let (whole, tenth) = (tenths / 10, tenths % 10);
    let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
    let mut out = if hours > 0 { format!("{hours}:{minutes:02}:{rest:02}") } else { format!("{minutes}:{rest:02}") };
    if tenth > 0 {
        out.push_str(&format!(".{tenth}"));
    }
    out
}
