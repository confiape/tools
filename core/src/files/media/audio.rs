//! The sound of any file as MP3.

use std::f32::consts::PI;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use rusty_mp3::{Error as Mp3Error, Mp3Encoder, Mp3EncoderConfig};

use super::decode::{Sound, Sounds};
use crate::error::{Error, Result};
use crate::files::{Input, Job, Made, names, unwritable};

/// Thousands of bits per second.
pub const BITRATES: [u32; 5] = [96, 128, 192, 256, 320];

pub fn mp3(bitrate: u32, input: &Input, job: &Job) -> Result<Made> {
    let before = input.open()?.metadata().map_or(0, |info| info.len());
    let mut sounds = Sounds::open(input, job)?;
    let total = sounds.duration().map_or(0, |seconds| (seconds * 1000.0) as u64);
    let mut encoder = Mp3Encoder::new(Mp3EncoderConfig { bitrate_kbps: bitrate, vbr_quality: None });
    let mut resampler: Option<Resampler> = None;
    let (file, path) = job.create(&names::derived(&input.name, "", "mp3"))?;
    let mut file = BufWriter::new(file);
    // The rate and the channels of an MP3 are the ones of its first sound.
    let mut kind = None;
    let mut seconds = 0.0;
    let fail = |error: Mp3Error| {
        eprintln!("tools-slint: mp3: {error}");
        Error::new(format!("El sonido de «{}» no se pudo convertir", input.name))
    };
    while let Some(sound) = sounds.next(job)? {
        if sound.samples.is_empty() {
            continue;
        }
        if !(1_000..=768_000).contains(&sound.rate) || !(1..=64).contains(&sound.channels) {
            return Err(Error::new(format!("El sonido de «{}» tiene un formato que no se admite", input.name)));
        }
        seconds += sound.samples.len() as f64 / f64::from(sound.rate) / f64::from(sound.channels);
        let sound = sound.stereo();
        let (rate, channels) = *kind.get_or_insert((output_rate(sound.rate), sound.channels));
        let sound = with_channels(sound, channels);
        let samples = if sound.rate == rate {
            sound.samples
        } else {
            if resampler.as_ref().is_none_or(|own| own.from != sound.rate) {
                resampler = Some(Resampler::new(sound.rate, rate, channels.into()));
            }
            resampler.as_mut().expect("just made").push(&sound.samples)
        };
        encoder.push_pcm_f32(&samples, channels, rate).map_err(fail)?;
        while let Ok(packet) = encoder.next_packet() {
            file.write_all(&packet).map_err(|error| unwritable(&error))?;
        }
        job.progress((seconds * 1000.0) as u64, total, "")?;
    }
    if kind.is_none() {
        return Err(Error::new(format!("«{}» no tiene sonido", input.name)));
    }
    encoder.finish();
    while let Ok(packet) = encoder.next_packet() {
        file.write_all(&packet).map_err(|error| unwritable(&error))?;
    }
    // The first piece says how long the sound is, which is only known now.
    if let Some(tag) = encoder.lame_tag_frame() {
        file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(tag)).map_err(|error| unwritable(&error))?;
    }
    file.flush().map_err(|error| unwritable(&error))?;
    let after = std::fs::metadata(&path).map_or(0, |info| info.len());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Made { name, count: 1, before, after, notes: Vec::new() })
}

/// The rates that an MP3 can have: the closest one that loses nothing, if there is.
fn output_rate(rate: u32) -> u32 {
    [8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000].into_iter().find(|&known| known >= rate).unwrap_or(48_000)
}

/// Some files change in the middle.
fn with_channels(sound: Sound, channels: u16) -> Sound {
    let samples = match (sound.channels, channels) {
        (1, 2) => sound.samples.iter().flat_map(|&value| [value; 2]).collect(),
        (2, 1) => sound.samples.as_chunks().0.iter().map(|[left, right]| (left + right) / 2.0).collect(),
        _ => return sound,
    };
    Sound { channels, samples, ..sound }
}

/// Changes the rate of a sound, with a filter that removes what does not fit in the new one.
struct Resampler {
    from: u32,
    channels: usize,
    /// How much the source moves for each value of the result.
    step: f64,
    /// Values at each side of a place, and the filter in steps of a part of a value.
    reach: usize,
    filter: Vec<f32>,
    /// Values that are still needed, and the next place in them.
    kept: Vec<f32>,
    place: f64,
}

const PARTS: usize = 256;

impl Resampler {
    fn new(from: u32, to: u32, channels: usize) -> Self {
        let ratio = (to as f32 / from as f32).min(1.0);
        let reach = (16.0 / ratio).ceil() as usize;
        let filter = (0..=(reach + 1) * PARTS)
            .map(|at| {
                let distance = at as f32 / PARTS as f32;
                let window = if distance < reach as f32 { (0.5 + 0.5 * (PI * distance / reach as f32).cos()).powi(2) } else { 0.0 };
                let angle = PI * distance * ratio * 0.95;
                window * ratio * 0.95 * if angle == 0.0 { 1.0 } else { angle.sin() / angle }
            })
            .collect();
        // It starts with silence, so that the first values have something before.
        Self { from, channels, step: f64::from(from) / f64::from(to), reach, filter, kept: vec![0.0; reach * channels], place: reach as f64 }
    }

    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.kept.extend_from_slice(samples);
        let count = self.kept.len() / self.channels;
        let mut out = Vec::with_capacity((samples.len() as f64 / self.step) as usize + 2 * self.channels);
        while self.place as usize + self.reach < count {
            let whole = self.place as usize;
            let rest = (self.place - whole as f64) as f32;
            let first = whole + 1 - self.reach;
            for channel in 0..self.channels {
                let sum: f32 = (first..=whole + self.reach)
                    .map(|at| {
                        let distance = (at as f32 - whole as f32 - rest).abs() * PARTS as f32;
                        let part = distance as usize;
                        let weight = self.filter[part] + (self.filter[part + 1] - self.filter[part]) * (distance - part as f32);
                        weight * self.kept[at * self.channels + channel]
                    })
                    .sum();
                out.push(sum);
            }
            self.place += self.step;
        }
        let gone = (self.place as usize).saturating_sub(self.reach).min(count);
        self.kept.drain(..gone * self.channels);
        self.place -= gone as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hertz: f32) -> Vec<f32> {
        (0..rate).map(|at| (2.0 * PI * hertz * at as f32 / rate as f32).sin() * 0.5).collect()
    }

    fn loudness(samples: &[f32]) -> f32 {
        (samples.iter().map(|value| value * value).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn changes_the_rate_and_keeps_the_sound() {
        for (from, to) in [(96_000, 48_000), (88_200, 48_000), (37_800, 44_100), (6_000, 8_000)] {
            let mut resampler = Resampler::new(from, to, 1);
            // In uneven pieces, as the decoders give them.
            let out: Vec<f32> = tone(from, 1000.0).chunks(777).flat_map(|piece| resampler.push(piece)).collect();
            assert!(out.len().abs_diff(to as usize) < 40, "{from}: {}", out.len());
            let middle = &out[1000..out.len() - 1000];
            assert!((loudness(middle) - 0.3535).abs() < 0.01, "{from}: {}", loudness(middle));
            let crossings = middle.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
            assert!(crossings.abs_diff(middle.len() * 1000 / to as usize) <= 1, "{from}: {crossings}");
        }
        // What does not fit in the new rate must go, and not come back as another tone.
        let high = Resampler::new(96_000, 48_000, 1).push(&tone(96_000, 30_000.0));
        assert!(loudness(&high[1000..40_000]) < 0.005, "{}", loudness(&high[1000..40_000]));
    }

    #[test]
    fn keeps_each_channel() {
        let pairs: Vec<f32> = tone(96_000, 500.0).iter().flat_map(|&value| [value, -0.25]).collect();
        let out = Resampler::new(96_000, 48_000, 2).push(&pairs);
        assert!(out[1000..2000].chunks(2).all(|pair| (pair[1] + 0.25).abs() < 0.01));
    }
}
