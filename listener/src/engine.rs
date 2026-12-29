//! From the sound to the text in Spanish: Whisper transcribes and Opus-MT translates.

use std::path::Path;
use std::sync::mpsc;

use anyhow::{Result, anyhow};
use ct2rs::tokenizers::sentencepiece::Tokenizer;
use ct2rs::{ComputeType, Config, Device, TranslationOptions, Translator};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

use crate::segment::{self, Job, Queue};
use crate::vulkan::{self, Gpu};
use crate::{Event, Options, audio, emit, leave};

/// Only ends with an error.
pub fn run(options: Options) -> Result<()> {
    let gpu = if options.cpu { None } else { vulkan::dedicated_gpu() };
    let mut whisper = Whisper::new(&options.speech, gpu.as_ref())?;
    let opus = Opus::new(&options.translator)?;
    // Once with silence, so that the first phrase is not slower.
    whisper.transcribe(&[0.0; audio::RATE], false)?;
    // Gives back what only loading needed.
    #[cfg(target_env = "gnu")]
    // SAFETY: it only touches the free memory.
    unsafe {
        libc::malloc_trim(0)
    };

    let (sound, input) = mpsc::channel();
    let queue = Queue::default();
    let voice = options.voice.to_string_lossy().into_owned();
    std::thread::spawn({
        let queue = queue.clone();
        move || {
            if let Err(error) = segment::run(&voice, input, queue) {
                emit(Event::Error(format!("{error:#}")));
                leave(1);
            }
        }
    });
    match &options.file {
        Some(file) => audio::play(file, sound)?,
        None => drop(std::thread::spawn(move || audio::capture(options.device, sound))),
    }
    emit(Event::Ready { gpu: gpu.map(|gpu| gpu.name) });

    loop {
        match queue.next() {
            Job::Final(audio, closed) => {
                let en = whisper.transcribe(&audio, true)?;
                let es = opus.translate(&en, true)?;
                // Also when it is empty: what was shown of it was a noise.
                emit(Event::Final { es, en, delay: closed.elapsed() });
            }
            Job::Partial(audio) => {
                let es = opus.translate(&whisper.transcribe(&audio, false)?, false)?;
                // If the phrase was closed in the meantime, the good version is on its way.
                if !es.is_empty() && !queue.has_finals() {
                    emit(Event::Partial { es });
                }
            }
        }
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8)
}

struct Whisper {
    state: WhisperState,
    on_cpu: bool,
}

impl Whisper {
    fn new(model: &Path, gpu: Option<&Gpu>) -> Result<Self> {
        let mut params = WhisperContextParameters::new();
        params.use_gpu(gpu.is_some()).gpu_device(gpu.map_or(0, |g| g.index)).flash_attn(true);
        let ctx = WhisperContext::new_with_params(model, params)
            .map_err(|e| anyhow!("el modelo de voz no se puede usar: {e}"))?;
        let state = ctx.create_state().map_err(|e| anyhow!("el modelo de voz no se puede usar: {e}"))?;
        Ok(Self { state, on_cpu: gpu.is_none() })
    }

    fn transcribe(&mut self, audio: &[f32], careful: bool) -> Result<String> {
        let mut params = FullParams::new(if careful {
            SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 }
        } else {
            SamplingStrategy::Greedy { best_of: 1 }
        });
        params.set_language(Some("en"));
        params.set_no_context(true);
        params.set_no_timestamps(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_n_threads(threads() as i32);

        // Whisper does not take less than a second.
        let mut padded = audio.to_vec();
        padded.resize(audio.len().max(audio::RATE * 11 / 10), 0.0);
        if self.on_cpu && !careful {
            // Whisper always looks at 30 s (1500 steps), which in the processor is nearly all the time. With only
            // the real length it makes more mistakes, so it is just for the text that will change.
            let steps = padded.len() * 50 / audio::RATE + 128;
            params.set_audio_ctx(steps.next_multiple_of(64).min(1500) as i32);
        }
        self.state.full(params, &padded).map_err(|e| anyhow!("no se pudo transcribir: {e}"))?;

        let mut text = String::new();
        for segment in self.state.as_iter() {
            if segment.no_speech_probability() < 0.6 {
                text += &segment.to_str_lossy().map_err(|e| anyhow!("no se pudo transcribir: {e}"))?;
            }
        }
        // Leaves out "[Music]", "(applause)" and the like.
        let text = text.trim();
        let noise =
            (text.starts_with('[') && text.ends_with(']')) || (text.starts_with('(') && text.ends_with(')'));
        Ok(if noise { String::new() } else { text.to_string() })
    }
}

/// The settings of the model already add the end of the phrase, so the one of the library is taken out.
struct Tokens(Tokenizer);

impl ct2rs::Tokenizer for Tokens {
    fn encode(&self, input: &str) -> Result<Vec<String>> {
        let mut tokens = self.0.encode(input)?;
        tokens.pop_if(|t| t == "</s>");
        Ok(tokens)
    }

    fn decode(&self, tokens: Vec<String>) -> Result<String> {
        self.0.decode(tokens)
    }
}

struct Opus(Translator<Tokens>);

impl Opus {
    fn new(dir: &Path) -> Result<Self> {
        let config = Config {
            device: Device::CPU,
            compute_type: ComputeType::INT8,
            num_threads_per_replica: threads().min(2),
            ..Default::default()
        };
        Ok(Self(Translator::with_tokenizer(dir, Tokens(Tokenizer::new(dir)?), &config)?))
    }

    fn translate(&self, text: &str, careful: bool) -> Result<String> {
        let sentences = sentences(text);
        if sentences.is_empty() {
            return Ok(String::new());
        }
        let options = TranslationOptions::<String, String> {
            beam_size: if careful { 4 } else { 1 },
            repetition_penalty: 1.1,
            max_decoding_length: 200,
            ..Default::default()
        };
        let out = self.0.translate_batch(&sentences, &options, None)?;
        Ok(out.iter().map(|(t, _)| t.trim()).collect::<Vec<_>>().join(" "))
    }
}

/// The model learned with one sentence at a time.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices(char::is_whitespace) {
        if text[start..i].ends_with(['.', '!', '?']) {
            out.push(text[start..i].trim());
            start = i;
        }
    }
    out.push(text[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::sentences;

    #[test]
    fn splits_sentences() {
        assert_eq!(sentences("Hi there. It's 3.5 m! Ok?  Yes"), ["Hi there.", "It's 3.5 m!", "Ok?", "Yes"]);
        assert!(sentences("  ").is_empty());
    }
}
