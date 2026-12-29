//! Corta el audio en frases con el detector de voz Silero que trae whisper.cpp.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use whisper_rs::{WhisperVadContext, WhisperVadContextParams};

use crate::audio::RATE;

const FRAME: usize = 512; // 32 ms, el paso de Silero
const BLOCK: usize = 4; // pasos que se analizan juntos
const CONTEXT: usize = 32; // pasos anteriores que se le dan como contexto

const fn frames(ms: usize) -> usize {
    ms * RATE / 1000 / FRAME
}

const PAUSE: usize = frames(900); // silencio que cierra una frase
const LONG: usize = frames(7_000); // a partir de aquí basta una pausa corta
const SHORT_PAUSE: usize = frames(350);
const MAX: usize = frames(14_000); // corte obligado
const MIN_VOICE: usize = frames(250); // menos voz que esto es ruido
const PARTIAL: usize = frames(1_000); // cada cuánto se refresca la frase en curso
const BEFORE: usize = frames(320); // audio previo, para no perder la primera sílaba

#[derive(Default)]
pub struct Work {
    pub finals: VecDeque<(Vec<f32>, Instant)>,
    pub partial: Option<Vec<f32>>,
}

/// Lo que falta por transcribir. Solo se guarda el último texto provisional.
#[derive(Clone, Default)]
pub struct Queue(Arc<(Mutex<Work>, Condvar)>);

pub enum Job {
    Final(Vec<f32>, Instant),
    Partial(Vec<f32>),
}

impl Queue {
    fn update(&self, f: impl FnOnce(&mut Work)) {
        f(&mut self.0.0.lock().unwrap());
        self.0.1.notify_one();
    }

    pub fn next(&self) -> Job {
        let mut work = self.0.0.lock().unwrap();
        loop {
            if let Some((audio, closed)) = work.finals.pop_front() {
                return Job::Final(audio, closed);
            }
            if let Some(audio) = work.partial.take() {
                return Job::Partial(audio);
            }
            work = self.0.1.wait(work).unwrap();
        }
    }

    pub fn has_finals(&self) -> bool {
        !self.0.0.lock().unwrap().finals.is_empty()
    }
}

struct Vad {
    ctx: WhisperVadContext,
    history: Vec<f32>,
}

impl Vad {
    fn new(model: &str) -> Result<Self> {
        let mut params = WhisperVadContextParams::new();
        params.set_n_threads(1);
        params.set_use_gpu(false);
        let ctx = WhisperVadContext::new(model, params).map_err(|e| anyhow!("detector de voz: {e}"))?;
        Ok(Self { ctx, history: vec![0.0; CONTEXT * FRAME] })
    }

    /// Probabilidad de voz de cada paso del bloque.
    fn probabilities(&mut self, block: &[f32]) -> [f32; BLOCK] {
        self.history.drain(..block.len());
        self.history.extend_from_slice(block);
        let mut out = [0.0; BLOCK];
        // En silencio no hace falta gastar procesador.
        let quiet = block.iter().all(|s| s.abs() < 0.001);
        if !quiet && self.ctx.detect_speech(&self.history).is_ok() {
            let probs = self.ctx.probabilities();
            out.copy_from_slice(&probs[probs.len() - BLOCK..]);
        }
        out
    }
}

#[derive(Default)]
struct Phrase {
    audio: Vec<f32>,
    probs: Vec<f32>,
    silence: usize,
    voice: usize,
    since_partial: usize,
}

pub struct Segmenter {
    queue: Queue,
    before: VecDeque<[f32; FRAME]>,
    phrase: Option<Phrase>,
}

impl Segmenter {
    fn step(&mut self, frame: &[f32; FRAME], prob: f32) {
        let Some(p) = &mut self.phrase else {
            if self.before.len() == BEFORE {
                self.before.pop_front();
            }
            self.before.push_back(*frame);
            if prob > 0.5 {
                let audio: Vec<f32> = self.before.drain(..).flatten().collect();
                let probs = vec![prob; audio.len() / FRAME];
                self.phrase = Some(Phrase { audio, probs, voice: 1, ..Default::default() });
            }
            return;
        };

        p.audio.extend_from_slice(frame);
        p.probs.push(prob);
        p.since_partial += 1;
        if prob > 0.35 {
            p.silence = 0;
            p.voice += 1;
        } else {
            p.silence += 1;
        }

        let len = p.probs.len();
        if p.silence >= PAUSE || (len >= LONG && p.silence >= SHORT_PAUSE) {
            self.close();
        } else if len >= MAX {
            // Sin pausas: corta por el punto más débil de los últimos 3 segundos.
            let from = len - frames(3_000);
            let cut = (from..len).min_by(|a, b| p.probs[*a].total_cmp(&p.probs[*b])).unwrap_or(from);
            let audio = p.audio.split_off(cut * FRAME);
            let probs = p.probs.split_off(cut);
            let voice = probs.len();
            self.close();
            self.phrase = Some(Phrase { audio, probs, voice, ..Default::default() });
        } else if p.since_partial >= PARTIAL && p.voice >= MIN_VOICE {
            p.since_partial = 0;
            let audio = p.audio.clone();
            self.queue.update(|w| w.partial = Some(audio));
        }
    }

    fn close(&mut self) {
        let Some(p) = self.phrase.take() else { return };
        self.queue.update(|w| {
            w.partial = None;
            if p.voice >= MIN_VOICE {
                w.finals.push_back((p.audio, Instant::now()));
            }
        });
    }
}

pub fn run(vad_model: &str, input: Receiver<Vec<f32>>, queue: Queue) -> Result<()> {
    let mut vad = Vad::new(vad_model)?;
    let mut seg = Segmenter { queue, before: VecDeque::new(), phrase: None };
    let mut pending: Vec<f32> = Vec::new();
    loop {
        match input.recv_timeout(Duration::from_millis(400)) {
            Ok(samples) => pending.extend(samples),
            // La salida se suspendió: cuenta como silencio, para cerrar la frase abierta.
            Err(RecvTimeoutError::Timeout) if seg.phrase.is_some() => {
                pending.resize(pending.len() + RATE * 4 / 10, 0.0);
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        while pending.len() >= BLOCK * FRAME {
            let block: Vec<f32> = pending.drain(..BLOCK * FRAME).collect();
            let probs = vad.probabilities(&block);
            for (frame, prob) in block.as_chunks::<FRAME>().0.iter().zip(probs) {
                seg.step(frame, prob);
            }
        }
    }
}
