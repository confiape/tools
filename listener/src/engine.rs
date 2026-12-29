//! Del audio al texto en español: Whisper transcribe y Opus-MT traduce.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use ct2rs::tokenizers::sentencepiece::Tokenizer;
use ct2rs::{ComputeType, Config, Device, TranslationOptions, Translator};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

use crate::segment::{self, Job, Queue};
use crate::vulkan::{self, Gpu};
use crate::{Options, audio, models};

pub enum Event {
    Status(String),
    /// De 0 a 1; `None` al terminar.
    Progress(Option<f32>),
    Partial {
        es: String,
    },
    Final {
        es: String,
        en: String,
        delay: Duration,
    },
}

pub fn run(options: Options, emit: impl Fn(Event) + Clone + Send + 'static) {
    if let Err(e) = try_run(options, emit.clone()) {
        emit(Event::Progress(None));
        emit(Event::Status(format!("Error: {e:#}")));
    }
}

fn try_run(options: Options, emit: impl Fn(Event) + Clone + Send + 'static) -> Result<()> {
    emit(Event::Status("Preparando…".into()));
    let gpu = if options.cpu { None } else { vulkan::dedicated_gpu() };
    let speech =
        if gpu.is_some() && !options.light { &models::WHISPER_LARGE } else { &models::WHISPER_SMALL };

    let dir = models::dir()?;
    let mut needed = vec![speech, &models::VAD];
    needed.extend(&models::OPUS);
    let mut last = 0;
    models::ensure(&dir, &needed, |done, total| {
        // Un aviso por MB, para no saturar la ventana.
        if done >> 20 != last {
            last = done >> 20;
            emit(Event::Status(format!("Descargando modelos: {last} de {} MB (solo esta vez)", total >> 20)));
            emit(Event::Progress(Some(done as f32 / total as f32)));
        }
    })?;
    emit(Event::Progress(None));
    emit(Event::Status("Cargando modelos…".into()));

    let mut whisper = Whisper::new(&dir.join(speech.file), gpu.as_ref())?;
    let opus = Opus::new(&dir.join("opus-en-es"))?;
    // Una pasada en vacío, para que la primera frase no tarde.
    whisper.transcribe(&[0.0; audio::RATE], false)?;

    // Devuelve al sistema lo que solo hizo falta para cargar.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0)
    };

    let (tx, rx) = mpsc::channel();
    let queue = Queue::default();
    let vad = dir.join(models::VAD.file);
    std::thread::spawn({
        let (queue, emit) = (queue.clone(), emit.clone());
        move || {
            if let Err(e) = segment::run(&vad.to_string_lossy(), rx, queue) {
                emit(Event::Status(format!("Error: {e:#}")));
            }
        }
    });
    std::thread::spawn({
        let emit = emit.clone();
        move || audio::capture(options.device, tx, |e| emit(Event::Status(e)))
    });
    let place = gpu.map_or("procesador".into(), |g| g.name);
    emit(Event::Status(format!("Escuchando · {place}")));

    loop {
        match queue.next() {
            Job::Final(audio, closed) => {
                let en = whisper.transcribe(&audio, true)?;
                let es = opus.translate(&en, true)?;
                emit(Event::Final { es, en, delay: closed.elapsed() });
            }
            Job::Partial(audio) => {
                let es = opus.translate(&whisper.transcribe(&audio, false)?, false)?;
                // Si la frase ya se cerró, la versión buena viene de camino.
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
            .map_err(|e| anyhow!("no se pudo cargar el modelo de voz: {e}"))?;
        let state = ctx.create_state().map_err(|e| anyhow!("modelo de voz: {e}"))?;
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

        // Whisper no acepta menos de un segundo.
        let mut padded = audio.to_vec();
        padded.resize(audio.len().max(audio::RATE * 11 / 10), 0.0);
        if self.on_cpu && !careful {
            // Whisper analiza siempre 30 s (1500 pasos), que en el procesador es casi todo el tiempo.
            // Limitarlo al largo real pierde precisión, así que solo se hace con el texto provisional.
            let steps = padded.len() * 50 / audio::RATE + 128;
            params.set_audio_ctx(steps.next_multiple_of(64).min(1500) as i32);
        }
        self.state.full(params, &padded).map_err(|e| anyhow!("al transcribir: {e}"))?;

        let mut text = String::new();
        for segment in self.state.as_iter() {
            if segment.no_speech_probability() < 0.6 {
                text += &segment.to_str_lossy().map_err(|e| anyhow!("al transcribir: {e}"))?;
            }
        }
        // Descarta "[Music]", "(applause)" y parecidos.
        let text = text.trim();
        let noise =
            (text.starts_with('[') && text.ends_with(']')) || (text.starts_with('(') && text.ends_with(')'));
        Ok(if noise { String::new() } else { text.to_string() })
    }
}

/// La configuración del modelo ya añade el fin de frase; el de la librería sobraría.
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

/// Parte por frases: el modelo está entrenado con frases sueltas.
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
