//! The side that waits. It only listens while its task lives, and only until
//! someone brings the right code.

use std::fs::File;
use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{Context, SHA256};

use super::channel::{self, Channel, Kind, PairError, STALL};
use super::{CANCELLED, DECISION, Failure, MAX_OFFER, MAX_TEXT, Offer, PORT, Progress, Reason, discover};
use crate::env::{Env, SavedFile};
use crate::files::disk;
use crate::media::{WorkDir, clean_stale};
use crate::net::address::{self, Interface};
use crate::net::{Handle, Task};

/// Wrong codes until it stops, and a new code is needed.
pub const ATTEMPTS: u32 = 3;
/// What is left free in the disk.
const MARGIN: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Phase {
    #[default]
    Starting,
    Waiting {
        code: String,
        addresses: Vec<Interface>,
        port: u16,
        wrong: u32,
        /// Whether other devices can find this one by themselves.
        is_announced: bool,
    },
    Offered(Offer),
    Receiving(Progress),
    Done,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub phase: Phase,
    /// What the user says to an offer.
    pub decision: Option<bool>,
    pub from: String,
    /// Those that are complete, even if the rest failed.
    pub files: Vec<SavedFile>,
    pub text: Option<String>,
}

pub struct Options {
    /// Name to show to the others.
    pub name: String,
    /// 0 is any.
    pub port: u16,
    pub announce: bool,
}

pub fn start(env: &Arc<dyn Env>, options: Options) -> Task<State> {
    let env = env.clone();
    Task::start("receive", State::default(), move |handle| {
        let result = run(&*env, &options, handle);
        let files = handle.update(|state| state.files.clone());
        if result.is_ok() && !files.is_empty() {
            env.finished("Archivos recibidos", &files);
        }
        handle.update(|state| state.phase = result.map_or_else(Phase::Failed, |()| Phase::Done));
    })
}

fn listen(port: u16) -> std::io::Result<TcpListener> {
    let on = |port| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port));
    let listener = on(port).or_else(|_| on(0))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn run(env: &dyn Env, options: &Options, handle: &Handle<State>) -> Result<(), String> {
    let (mut channel, awake) = wait_for_sender(env, options, handle)?;
    let result = converse(env, &mut channel, handle);
    let result = match result {
        Ok(()) => {
            channel.close(None);
            Ok(())
        }
        Err(failure) => Err(failure.end(channel)),
    };
    drop(awake);
    result
}

/// Keeps the application working in the background while it exists.
pub(super) struct Awake<'a>(&'a dyn Env);

impl<'a> Awake<'a> {
    pub fn new(env: &'a dyn Env) -> Self {
        env.set_transferring(true);
        Self(env)
    }
}

impl Drop for Awake<'_> {
    fn drop(&mut self) {
        self.0.set_transferring(false);
    }
}

/// Listens until someone has the code. From then on, nobody else can come in.
fn wait_for_sender<'a>(env: &'a dyn Env, options: &Options, handle: &Handle<State>) -> Result<(Channel, Awake<'a>), String> {
    let stop = handle.stop();
    let awake = Awake::new(env);
    let code = channel::new_code().map_err(|error| error.to_string())?;
    let listener = listen(options.port).map_err(|error| format!("No se puede recibir: {}", address::explain(&error)))?;
    let port = listener.local_addr().map_err(|error| address::explain(&error))?.port();
    let addresses = || -> Vec<Interface> { address::interfaces().unwrap_or_default().into_iter().filter(|interface| interface.ip.is_ipv4() && address::is_local(interface.ip)).collect() };
    let mut known = addresses();
    let announced = if options.announce { discover::Announced::new(env, &options.name, &known, port) } else { None };
    let mut wrong = 0;
    let show = |addresses: &[Interface], wrong| {
        let phase = Phase::Waiting { code: code.clone(), addresses: addresses.to_vec(), port, wrong, is_announced: announced.is_some() };
        handle.update(|state| state.phase = phase);
    };
    show(&known, wrong);
    let mut looked = Instant::now();
    while stop.sleep(Duration::from_millis(100)) {
        // The Wi-Fi may come later, or change.
        if looked.elapsed() > Duration::from_secs(3) {
            looked = Instant::now();
            let now = addresses();
            if now != known {
                known = now;
                show(&known, wrong);
            }
        }
        let (socket, from) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(error) if matches!(error.kind(), ErrorKind::PermissionDenied | ErrorKind::InvalidInput) => return Err(address::explain(&error)),
            Err(_) => continue,
        };
        if !address::is_local(from.ip()) {
            continue;
        }
        match Channel::receive(socket, &code, stop) {
            Ok(channel) => return Ok((channel, awake)),
            Err(PairError::WrongCode) => {
                wrong += 1;
                if wrong >= ATTEMPTS {
                    return Err(format!("Se dejó de recibir: escribieron {ATTEMPTS} veces un código que no es. Vuelve a empezar para tener otro"));
                }
                show(&known, wrong);
            }
            // Someone else, or a connection that was cut. It says nothing of the code.
            Err(PairError::Io(..)) => {}
        }
    }
    Err(CANCELLED.into())
}

fn converse(env: &dyn Env, channel: &mut Channel, handle: &Handle<State>) -> Result<(), Failure> {
    channel.set_limit(MAX_OFFER);
    let offer = match channel.hear(STALL)? {
        (Kind::Offer, content) => Offer::read(&content),
        (Kind::Abort, content) => return Err(Failure::Theirs(Reason::read(&content))),
        _ => None,
    };
    channel.set_limit(channel::CHUNK);
    let offer = offer.ok_or_else(|| Failure::Ours(Reason::Broken, "El otro dispositivo tiene otra versión de Tools. Actualiza los dos".into()))?;
    // A text is only shown. Before the question, so that the other one does not wait for nothing.
    if offer.text.is_none() && !env.can_save() {
        let text = format!("«{}» quería enviarte archivos, y para guardarlos hace falta Android 10 o posterior. Aquí solo se pueden recibir textos", offer.from);
        return Err(Failure::Ours(Reason::CannotSave, text));
    }
    handle.update(|state| {
        state.from = offer.from.clone();
        state.phase = Phase::Offered(offer.clone());
    });
    wait_for_decision(channel, handle)?;

    let mut progress = Progress { files: offer.files.len(), total: offer.is_exact().then(|| offer.total()), ..Progress::default() };
    let show = |progress: &Progress| handle.update(|state| state.phase = Phase::Receiving(progress.clone()));
    show(&progress);
    if let Some(size) = offer.text {
        channel.say(Kind::Accept, &[])?;
        let mut text = Vec::new();
        receive_one(channel, handle, Some(size), &mut |bytes| {
            if text.len() + bytes.len() > MAX_TEXT {
                return Err(broken());
            }
            text.extend_from_slice(bytes);
            Ok(())
        })?;
        let text = String::from_utf8_lossy(&text).into_owned();
        handle.update(|state| state.text = Some(text));
        return Ok(channel.say(Kind::Saved, &[])?);
    }

    let cannot = || Failure::Ours(Reason::CannotSave, "No se pudo guardar el archivo en Descargas".into());
    let root = env.cache_folder().ok_or_else(cannot)?.join("received");
    clean_stale(&root);
    let work = WorkDir::new(&root).map_err(|error| save_failure(&error))?;
    let folder = env.download_folder();
    check_space(&offer, work.path(), folder.as_deref())?;
    channel.say(Kind::Accept, &[])?;
    for (at, item) in offer.files.iter().enumerate() {
        progress.file = at + 1;
        progress.name.clone_from(&item.name);
        show(&progress);
        let path = work.path().join("file");
        let mut file = File::create(&path).map_err(|error| save_failure(&error))?;
        let mut checked = 0;
        let before = progress.done;
        receive_one(channel, handle, item.size, &mut |bytes| {
            // When the size was not known, or something else fills the disk.
            checked += bytes.len() as u64;
            if checked >= 16 * 1024 * 1024 {
                checked = 0;
                if disk::free_space(work.path()).is_some_and(|free| free < MARGIN) {
                    return Err(no_space());
                }
            }
            file.write_all(bytes).map_err(|error| save_failure(&error))?;
            progress.done += bytes.len() as u64;
            show(&progress);
            Ok(())
        })?;
        debug_assert!(item.size.is_none_or(|size| progress.done - before == size));
        file.flush().map_err(|error| save_failure(&error))?;
        drop(file);
        let saved = env.save_download(&path, &item.name, None).map_err(|error| {
            if error.code == crate::media::ErrorCode::DiskFull { no_space() } else { cannot() }
        })?;
        let _ = std::fs::remove_file(&path);
        handle.update(|state| state.files.push(saved));
        channel.say(Kind::Saved, &[])?;
    }
    Ok(())
}

fn broken() -> Failure {
    Failure::Ours(Reason::Broken, "Lo que llegó no es lo que el otro dispositivo anunció".into())
}

fn no_space() -> Failure {
    Failure::Ours(Reason::NoSpace, "No queda espacio suficiente en este dispositivo".into())
}

fn save_failure(error: &std::io::Error) -> Failure {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => no_space(),
        _ => Failure::Ours(Reason::CannotSave, format!("No se pudo guardar el archivo: {error}")),
    }
}

fn wait_for_decision(channel: &mut Channel, handle: &Handle<State>) -> Result<(), Failure> {
    let end = Instant::now() + DECISION;
    while handle.stop().sleep(Duration::from_millis(100)) {
        match handle.update(|state| state.decision) {
            Some(true) => return Ok(()),
            Some(false) => return Err(Failure::Ours(Reason::Rejected, "No se aceptó".into())),
            None if Instant::now() > end => return Err(Failure::Ours(Reason::Rejected, "Nadie respondió a tiempo".into())),
            None => {}
        }
        match channel.peek()? {
            Some((Kind::Abort, content)) => return Err(Failure::Theirs(Reason::read(&content))),
            Some(_) => return Err(broken()),
            None => {}
        }
    }
    Err(Failure::cancelled())
}

/// The file is first in the cache and then in Downloads. Where they are in different
/// places, as on Android, the largest one is twice for a moment.
fn check_space(offer: &Offer, work: &Path, target: Option<&Path>) -> Result<(), Failure> {
    let largest = offer.files.iter().filter_map(|item| item.size).max().unwrap_or_default();
    let fits = |free: Option<u64>, needed: u64| free.is_none_or(|free| free >= needed.saturating_add(MARGIN));
    let total = offer.total();
    let good = match target {
        // None is where the system decides, always in this same storage.
        None => fits(disk::free_space(work), total + largest),
        Some(target) => fits(disk::free_space(work), largest) && fits(disk::free_space(target), total),
    };
    if good { Ok(()) } else { Err(no_space()) }
}

/// Everything until its end, which must be what was announced and what was sent.
fn receive_one(channel: &mut Channel, handle: &Handle<State>, size: Option<u64>, write: &mut dyn FnMut(&[u8]) -> Result<(), Failure>) -> Result<(), Failure> {
    let mut hash = Context::new(&SHA256);
    let mut received = 0;
    loop {
        if handle.stop().is_set() {
            return Err(Failure::cancelled());
        }
        match channel.hear(STALL)? {
            (Kind::Data, content) => {
                received += content.len() as u64;
                if content.is_empty() || size.is_some_and(|size| received > size) {
                    return Err(broken());
                }
                hash.update(&content);
                write(&content)?;
            }
            (Kind::End, theirs) => {
                let is_same = size.is_none_or(|size| received == size) && hash.finish().as_ref() == theirs;
                return if is_same { Ok(()) } else { Err(broken()) };
            }
            (Kind::Abort, content) => return Err(Failure::Theirs(Reason::read(&content))),
            _ => return Err(broken()),
        }
    }
}

/// "192.168.1.7", or with the port when it is not the usual one.
pub fn describe(ip: IpAddr, port: u16) -> String {
    if port == PORT { ip.to_string() } else { SocketAddr::new(ip, port).to_string() }
}
