//! Copies part of a video or audio file, or only its sound, without encoding
//! it again. A video can only start at a key picture, one that does not need the
//! ones before it.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};

use telluride::container::mkv_write::MkvWriter;
use telluride::container::mp4_write::{Mp4Writer, SampleMeta};
use telluride::container::{Codec, Family, MAX_SAMPLE_SIZE, MuxError, MuxResult, Track, TrackKind, rescale};

use super::{Contents, Range, explain, limits, matrix, seconds, show_time, time};
use crate::error::{Error, Result};
use crate::files::{Input, Job, Made, names, unwritable};

/// Samples of a track that go to the result.
struct Part {
    track: Track,
    /// Ticks that the times move back.
    moved: i64,
}

pub fn check(range: &Range, length: f64) -> Result<()> {
    if range.start >= length {
        return Err(Error::new(format!("El inicio está después del final del archivo, que dura {}", show_time(length))));
    }
    if range.end.is_some_and(|end| end <= range.start) {
        return Err(Error::new("El final tiene que estar después del inicio"));
    }
    Ok(())
}

pub fn cut(range: &Range, input: &Input, job: &Job) -> Result<Made> {
    let Some(contents) = Contents::read(input)? else {
        return Err(Error::new(format!("«{}» no se puede recortar sin volver a codificarlo. Se admiten MP4, MOV, M4A, WebM, MKV, MP3 y WAV; de otro audio puedes sacar antes un MP3 con «Extraer audio».", input.name)));
    };
    let Contents { family, tracks, file } = contents;
    let (origin, last) = limits(&tracks);
    check(range, last - origin)?;
    let mut start = range.start + origin;
    let mut end = range.end.map_or(f64::MAX, |end| end + origin);
    let mut notes = Vec::new();
    let mut parts = Vec::new();
    for track in tracks {
        let part = match track.meta.kind {
            TrackKind::Video => {
                let (part, from, to) = video_part(track, start, end, family);
                if start - from > 0.05 {
                    notes.push(format!("Empieza en {}, que es el fotograma clave anterior a {}", show_time(from - origin), show_time(start - origin)));
                }
                // The sound goes with the pictures.
                start = from;
                if range.end.is_some() {
                    end = to;
                }
                part
            }
            TrackKind::Audio => sound_part(track, start, end, family),
        };
        if !part.track.samples.is_empty() {
            parts.push(part);
        }
    }
    let extension = names::extension(&input.name);
    let has_video = parts.iter().any(|part| part.track.meta.kind == TrackKind::Video);
    let extension = match family {
        Family::Mp4 if ["mp4", "m4a", "m4v", "mov", "m4b"].contains(&extension.as_str()) => extension,
        Family::Mp4 => if has_video { "mp4" } else { "m4a" }.into(),
        Family::Matroska if is_webm(&parts) => "webm".into(),
        Family::Matroska => if has_video { "mkv" } else { "mka" }.into(),
    };
    let name = names::derived(&input.name, " (recorte)", &extension);
    write(&name, parts, family, file.into_inner(), input, job, notes)
}

/// The sound of a file as it is.
pub fn sound(input: &Input, job: &Job) -> Result<Made> {
    let uncopied = || Error::new(format!("El sonido de «{}» no se puede copiar a otro archivo tal como está. Elige MP3.", input.name));
    let Some(Contents { family, tracks, file }) = Contents::read(input)? else {
        return Err(uncopied());
    };
    let origin = limits(&tracks).0;
    let track = tracks.into_iter().find(|track| track.meta.kind == TrackKind::Audio).ok_or_else(|| Error::new(format!("«{}» no tiene sonido", input.name)))?;
    let extension = sound_extension(family, &track).ok_or_else(uncopied)?;
    // Its times have no order of their own in Matroska, so any container works.
    let family = if extension == "m4a" { Family::Mp4 } else { family };
    let part = sound_part(track, origin, f64::MAX, family);
    let name = names::derived(&input.name, "", extension);
    write(&name, vec![part], family, file.into_inner(), input, job, Vec::new())
}

/// Extension of a file with only the sound of this one.
pub fn sound_extension(family: Family, track: &Track) -> Option<&'static str> {
    Some(match (family, track.meta.codec) {
        (_, Codec::Aac) => "m4a",
        (Family::Mp4, _) => {
            // What cameras and QuickTime put without compressing is not for an M4A.
            let kind = track.meta.mp4_entry.as_deref()?.get(4..8)?;
            [b"mp4a", b"alac", b"ac-3", b"ec-3", b"Opus", b"fLaC", b".mp3"].iter().any(|known| *known == kind).then_some("m4a")?
        }
        (Family::Matroska, Codec::Opus | Codec::Vorbis) => "webm",
        (Family::Matroska, _) => "mka",
    })
}

fn is_webm(parts: &[Part]) -> bool {
    parts.iter().all(|part| matches!(part.track.meta.codec, Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis))
}

/// Part of a video from the key picture before `start`, and when it really starts and ends.
fn video_part(mut track: Track, start: f64, end: f64, family: Family) -> (Part, f64, f64) {
    let when = |at: usize| seconds(&track, time(&track, at));
    let count = track.samples.len();
    let keys = (0..count).filter(|&at| track.samples[at].sync);
    // A little margin, for a time that was written with fewer decimals.
    let key = keys.clone().rfind(|&at| when(at) <= start + 0.001).or(keys.clone().next()).unwrap_or(0);
    let from = time(&track, key);
    let mut last = (key..count).rev().find(|&at| when(at) < end).unwrap_or(key);
    // The pictures that go between the ones that are already in.
    let mut latest = (key..=last).map(|at| time(&track, at)).max().unwrap_or(from);
    while last + 1 < count && time(&track, last + 1) < latest {
        last += 1;
    }
    latest = latest.max(time(&track, last));
    let to = seconds(&track, latest + i64::from(track.samples[last].dur));
    // The ones that are shown before the key picture need others that are not here.
    let kept: Vec<_> = (key..=last).filter(|&at| time(&track, at) >= from).map(|at| track.samples[at]).collect();
    let from_seconds = seconds(&track, from);
    track.samples = kept;
    if family == Family::Mp4 {
        fill_gaps(&mut track);
    }
    let moved = from - track.meta.delay + track.meta.media_time;
    (Part { track, moved }, from_seconds, to)
}

fn sound_part(mut track: Track, start: f64, end: f64, family: Family) -> Part {
    let first = (start * f64::from(track.meta.timescale)).round() as i64;
    let inside = |at: &usize| time(&track, *at) + i64::from(track.samples[*at].dur) > first && seconds(&track, time(&track, *at)) < end;
    let mut range = (0..track.samples.len()).filter(inside);
    let from = range.next();
    let to = range.next_back().or(from);
    let samples = match (from, to) {
        // An MP4 can say that the first pieces are only there to decode the next ones.
        (Some(from), Some(to)) => track.samples[if family == Family::Mp4 { from.saturating_sub(1) } else { from }..=to].to_vec(),
        _ => Vec::new(),
    };
    track.samples = samples;
    fill_gaps(&mut track);
    let moved = first - track.meta.delay + track.meta.media_time;
    Part { track, moved }
}

/// An MP4 only keeps how long each piece lasts, so the ones that were left out go to the one before.
fn fill_gaps(track: &mut Track) {
    for at in 1..track.samples.len() {
        let gap = track.samples[at].dts - track.samples[at - 1].dts;
        if gap > 0 {
            track.samples[at - 1].dur = gap.try_into().unwrap_or(u32::MAX);
        }
    }
}

enum Writer {
    Mp4(Mp4Writer<BufWriter<File>>),
    Matroska(MkvWriter<BufWriter<File>>),
}

fn write(name: &str, mut parts: Vec<Part>, family: Family, mut source: File, input: &Input, job: &Job, notes: Vec<String>) -> Result<Made> {
    let fail = |error: MuxError| explain(&error, input);
    if parts.is_empty() {
        return Err(Error::new(format!("«{}» no tiene nada en esa parte", input.name)));
    }
    for part in &mut parts {
        // The writer works out from these what is shown first.
        part.track.meta.delay = -part.moved;
        part.track.meta.media_time = 0;
    }
    let (file, path) = job.create(name)?;
    let out = BufWriter::with_capacity(1024 * 1024, file);
    let mut writer = match family {
        Family::Mp4 => {
            let mut writer = Mp4Writer::new(out).map_err(fail)?;
            for part in &parts {
                writer.add_track(part.track.meta.clone()).map_err(fail)?;
            }
            Writer::Mp4(writer)
        }
        Family::Matroska => {
            let metas: Vec<_> = parts.iter().map(|part| part.track.meta.clone()).collect();
            Writer::Matroska(MkvWriter::new(out, is_webm(&parts), &metas).map_err(fail)?)
        }
    };
    let total: u64 = parts.iter().flat_map(|part| &part.track.samples).map(|sample| u64::from(sample.size)).sum();
    let mut done = 0;
    let mut buffer = Vec::new();
    // Where each track goes, and the latest time of what it has given.
    let mut places = vec![(0_usize, f64::MIN); parts.len()];
    let mut position = None;
    loop {
        let next = |at: usize| {
            let (part, (place, latest)) = (&parts[at], places[at]);
            let sample = part.track.samples.get(place)?;
            Some(seconds(&part.track, sample.dts - part.moved).max(latest))
        };
        let Some((at, moment)) = (0..parts.len()).filter_map(|at| Some((at, next(at)?))).min_by(|a, b| a.1.total_cmp(&b.1)) else { break };
        let part = &parts[at];
        let sample = part.track.samples[places[at].0];
        places[at] = (places[at].0 + 1, moment);
        job.progress(done, total, "")?;
        read(&mut source, &mut position, sample.offset, sample.size, &mut buffer).map_err(fail)?;
        done += u64::from(sample.size);
        match &mut writer {
            Writer::Mp4(writer) => writer.write_sample(at, SampleMeta { dts: sample.dts, cto: sample.cto, dur: sample.dur, sync: sample.sync }, &buffer),
            Writer::Matroska(writer) => {
                let scale = part.track.meta.timescale;
                let time = rescale(sample.dts + i64::from(sample.cto) - part.moved, scale, 1000);
                let length = rescale(i64::from(sample.dur), scale, 1000).max(0) as u64;
                // The piece of sound in which the part starts.
                writer.write_block(at, time.max(0), length, sample.sync, &buffer)
            }
        }
        .map_err(fail)?;
    }
    let mut out = match writer {
        Writer::Mp4(writer) => writer.finish().map_err(fail)?,
        Writer::Matroska(writer) => writer.finish().map_err(fail)?,
    };
    out.flush().map_err(|error| unwritable(&error))?;
    drop(out);
    if family == Family::Mp4
        && let Some(own) = matrix::read(&mut source)
    {
        turn(&path, &own).map_err(|error| unwritable(&error))?;
    }
    let after = std::fs::metadata(&path).map_or(0, |info| info.len());
    let before = source.metadata().map_or(0, |info| info.len());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Made { name, count: 1, before, after, notes })
}

/// Gives the video of the result the turn of the original.
fn turn(path: &std::path::Path, own: &matrix::Matrix) -> std::io::Result<()> {
    let mut file = File::options().read(true).write(true).open(path)?;
    if let Some(new) = matrix::read(&mut file) {
        file.seek(SeekFrom::Start(new.at))?;
        file.write_all(&own.bytes)?;
    }
    Ok(())
}

fn read(source: &mut File, position: &mut Option<u64>, offset: u64, size: u32, buffer: &mut Vec<u8>) -> MuxResult<()> {
    if size > MAX_SAMPLE_SIZE {
        return Err(MuxError::Malformed("sample too large".into()));
    }
    if *position != Some(offset) {
        source.seek(SeekFrom::Start(offset))?;
    }
    buffer.resize(size as usize, 0);
    source.read_exact(buffer)?;
    *position = Some(offset + u64::from(size));
    Ok(())
}
