//! The side that sends.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use aws_lc_rs::digest::{Context, SHA256};

use super::channel::{CHUNK, Channel, Kind, PairError, STALL};
use super::receive::Awake;
use super::{CANCELLED, DECISION, Failure, Item, MAX_FILES, MAX_TEXT, Offer, PORT, Progress, Reason, lost};
use crate::env::Env;
use crate::error::{Error, Result as TextResult};
use crate::files::work::{Origin, Source};
use crate::net::address;
use crate::net::{Handle, Task};

const CONNECT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Phase {
    #[default]
    Connecting,
    /// The other user has to accept.
    Waiting,
    Sending(Progress),
    Done,
    Failed(String),
}

pub enum Content {
    Files(Vec<Source>),
    Text(String),
}

pub struct Request {
    /// Name of this device.
    pub name: String,
    pub host: String,
    pub port: u16,
    pub code: String,
    pub content: Content,
}

impl Request {
    /// `target` is an address as the other device shows it, and `code` may have spaces.
    pub fn new(name: String, target: &str, code: &str, content: Content) -> TextResult<Self> {
        let (host, port) = address::split_port(target)?;
        let code: String = code.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(Error::new("El código son los 6 números que muestra el otro dispositivo"));
        }
        match &content {
            Content::Files(files) if files.is_empty() => return Err(Error::new("Elige al menos un archivo")),
            Content::Files(files) if files.len() > MAX_FILES => return Err(Error::new(format!("Son demasiados archivos: como mucho {MAX_FILES} cada vez"))),
            Content::Text(text) if text.is_empty() => return Err(Error::new("Escribe un texto")),
            Content::Text(text) if text.len() > MAX_TEXT => return Err(Error::new("El texto es demasiado largo: como mucho 1 MB. Envíalo como archivo")),
            _ => {}
        }
        Ok(Self { name, host, port: port.unwrap_or(PORT), code, content })
    }
}

pub fn start(env: &Arc<dyn Env>, request: Request) -> Task<Phase> {
    let env = env.clone();
    Task::start("send", Phase::default(), move |handle| {
        let awake = Awake::new(&*env);
        let result = run(&*env, &request, handle);
        drop(awake);
        handle.update(|phase| *phase = result.map_or_else(Phase::Failed, |()| Phase::Done));
    })
}

fn connect(request: &Request, handle: &Handle<Phase>) -> Result<TcpStream, String> {
    let addresses = address::resolve(&request.host, request.port, handle.stop()).map_err(|error| error.message)?;
    // The files never go out to the internet.
    let local: Vec<_> = addresses.into_iter().filter(|address| address::is_local(address.ip())).collect();
    let mut last = format!("«{}» no está en la red local", request.host);
    for address in local {
        // It cannot be interrupted, so it is tried for a short time.
        let mut waited = Duration::ZERO;
        while waited < CONNECT {
            if handle.stop().is_set() {
                return Err(CANCELLED.into());
            }
            let time = Duration::from_secs(2);
            match TcpStream::connect_timeout(&address, time) {
                Ok(socket) => return Ok(socket),
                Err(error) if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                    waited += time;
                    last = format!("{} no responde. Revisa que los dos dispositivos estén en la misma red Wi-Fi y que el firewall permita Tools", address.ip());
                }
                Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                    last = format!("{} no está esperando archivos. Abre esta herramienta allí y pulsa «Recibir»", address.ip());
                    break;
                }
                Err(error) => {
                    last = address::explain(&error);
                    break;
                }
            }
        }
    }
    Err(last)
}

fn run(env: &dyn Env, request: &Request, handle: &Handle<Phase>) -> Result<(), String> {
    let socket = connect(request, handle)?;
    let mut channel = Channel::send(socket, &request.code, handle.stop()).map_err(|error| match error {
        PairError::WrongCode => "El código no es el que muestra el otro dispositivo".to_owned(),
        PairError::Io(ErrorKind::Interrupted, _) => CANCELLED.into(),
        PairError::Io(ErrorKind::InvalidData, _) => "Ese equipo no usa la misma versión de Tools".into(),
        PairError::Io(kind, _) => lost(&kind.into()),
    })?;
    match converse(env, &mut channel, request, handle) {
        Ok(()) => {
            channel.close(None);
            Ok(())
        }
        Err(failure) => Err(failure.end(channel)),
    }
}

fn unreadable(name: &str) -> Failure {
    Failure::Ours(Reason::Unreadable, format!("No se pudo leer «{name}», o cambió mientras se enviaba"))
}

/// Opens it only if it is a file: others could never end.
fn open(env: &dyn Env, source: &Source) -> std::io::Result<File> {
    match &source.place {
        Origin::Uri(uri) => env.open_uri(uri),
        Origin::Path(path) if std::fs::metadata(path)?.is_file() => File::open(path),
        Origin::Path(_) => Err(ErrorKind::InvalidInput.into()),
    }
}

fn converse(env: &dyn Env, channel: &mut Channel, request: &Request, handle: &Handle<Phase>) -> Result<(), Failure> {
    let mut offer = Offer { from: super::device_name(&request.name), ..Offer::default() };
    match &request.content {
        Content::Text(text) => offer.text = Some(text.len() as u64),
        Content::Files(files) => {
            for source in files {
                // Its size may have changed since it was chosen, and this also tells if it is still there.
                let file = open(env, source).map_err(|_| unreadable(&source.name))?;
                let size = file.metadata().ok().filter(std::fs::Metadata::is_file).map(|info| info.len());
                offer.files.push(Item { name: source.name.clone(), size: size.or(source.size) });
            }
        }
    }
    let json = serde_json::to_vec(&offer).map_err(std::io::Error::other)?;
    channel.say(Kind::Offer, &json)?;
    handle.update(|phase| *phase = Phase::Waiting);
    match channel.hear(DECISION + Duration::from_secs(10))? {
        (Kind::Accept, _) => {}
        (Kind::Abort, content) => return Err(Failure::Theirs(Reason::read(&content))),
        _ => return Err(std::io::Error::from(ErrorKind::InvalidData).into()),
    }

    let mut progress = Progress { files: offer.files.len(), total: offer.is_exact().then(|| offer.total()), ..Progress::default() };
    match &request.content {
        Content::Text(text) => send_one(channel, handle, &mut text.as_bytes(), Some(text.len() as u64), "el texto", &mut progress),
        Content::Files(files) => {
            for (at, (source, item)) in files.iter().zip(&offer.files).enumerate() {
                progress.file = at + 1;
                progress.name.clone_from(&item.name);
                let mut file = open(env, source).map_err(|_| unreadable(&source.name))?;
                send_one(channel, handle, &mut file, item.size, &source.name, &mut progress)?;
            }
            Ok(())
        }
    }
}

fn send_one(channel: &mut Channel, handle: &Handle<Phase>, content: &mut dyn Read, size: Option<u64>, name: &str, progress: &mut Progress) -> Result<(), Failure> {
    let mut hash = Context::new(&SHA256);
    let mut buffer = vec![0; CHUNK];
    let mut sent = 0;
    loop {
        if handle.stop().is_set() {
            return Err(Failure::cancelled());
        }
        handle.update(|phase| *phase = Phase::Sending(progress.clone()));
        let count = match content.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(unreadable(name)),
        };
        sent += count as u64;
        if size.is_some_and(|size| sent > size) {
            return Err(unreadable(name));
        }
        hash.update(&buffer[..count]);
        if let Err(error) = channel.say(Kind::Data, &buffer[..count]) {
            // It may have said why before hanging up.
            return Err(match channel.peek() {
                Ok(Some((Kind::Abort, content))) => Failure::Theirs(Reason::read(&content)),
                _ => error.into(),
            });
        }
        match channel.peek()? {
            Some((Kind::Abort, content)) => return Err(Failure::Theirs(Reason::read(&content))),
            Some(_) => return Err(std::io::Error::from(ErrorKind::InvalidData).into()),
            None => {}
        }
        progress.done += count as u64;
    }
    if size.is_some_and(|size| sent != size) {
        return Err(unreadable(name));
    }
    channel.say(Kind::End, hash.finish().as_ref())?;
    // Moving a large file to its folder can take long.
    match channel.hear(STALL * 10)? {
        (Kind::Saved, _) => Ok(()),
        (Kind::Abort, content) => Err(Failure::Theirs(Reason::read(&content))),
        _ => Err(std::io::Error::from(ErrorKind::InvalidData).into()),
    }
}
