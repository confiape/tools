//! Encrypted connection between two devices that only share a short code.
//!
//! It is the construction with which Android pairs for wireless debugging:
//! TLS 1.3 with a key made for this connection, and then SPAKE2 inside, whose
//! password is the code together with a value that only the two ends of this TLS
//! connection know. Someone in the middle has two connections with different
//! values, so the passwords differ even if the code is right. SPAKE2 gives no
//! way to try codes apart: each connection is one guess.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::{hmac, rand, signature::Ed25519KeyPair};
use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature_with_raw_key};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::AlwaysResolvesServerRawPublicKeys;
use rustls::sign::CertifiedKey;
use rustls::version::TLS13;
use rustls::{ClientConfig, ClientConnection, Connection, DigitallySignedStruct, ServerConfig, ServerConnection, SignatureScheme, Stream};
use spake2::{Ed25519Group, Identity, Password, Spake2};

use super::super::{Stop, dns::is_wait};

/// Also the version: both sides must have the same.
const PROTOCOL: &[u8] = b"tools-slint-send/1";
const BINDING: &[u8] = b"EXPORTER-tools-slint-send-1";
/// To connect and pair, however slowly the other one goes.
pub const PAIRING: Duration = Duration::from_secs(12);
/// Without a single byte in this time, the other device is gone.
pub const STALL: Duration = Duration::from_secs(30);
/// How often a wait looks at whether it has been stopped.
const TICK: Duration = Duration::from_millis(200);
/// Data in each message.
pub const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Pake = 1,
    Confirm = 2,
    Offer = 3,
    Accept = 4,
    Data = 5,
    /// With the SHA-256 of the file.
    End = 6,
    Saved = 7,
    /// With the reason, which is the last thing that is said.
    Abort = 8,
}

impl Kind {
    fn from(byte: u8) -> Option<Self> {
        [Self::Pake, Self::Confirm, Self::Offer, Self::Accept, Self::Data, Self::End, Self::Saved, Self::Abort].into_iter().find(|kind| *kind as u8 == byte)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PairError {
    WrongCode,
    Io(ErrorKind, String),
}

impl From<io::Error> for PairError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind(), error.to_string())
    }
}

pub struct Channel {
    tls: Connection,
    socket: TcpStream,
    /// What came and is not yet a whole message.
    inbox: Vec<u8>,
    /// Longest message that is admitted. It is little until the other one is known.
    limit: usize,
    stop: Stop,
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, error.to_string())
}

/// Accepts any key, since the code is what tells who the other one is. It does
/// check that the other one has that key.
#[derive(Debug)]
struct AnyKey(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AnyKey {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only TLS 1.3".into()))
    }

    fn verify_tls13_signature(&self, message: &[u8], key: &CertificateDer, signature: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature_with_raw_key(message, &SubjectPublicKeyInfoDer::from(key.as_ref()), signature, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

fn server_config() -> Result<ServerConfig, io::Error> {
    let provider = provider();
    let key = Ed25519KeyPair::generate_pkcs8(&rand::SystemRandom::new()).map_err(other)?;
    let key = provider.key_provider.load_private_key(PrivatePkcs8KeyDer::from(key.as_ref().to_vec()).into()).map_err(other)?;
    let public = key.public_key().ok_or_else(|| other("no public key"))?;
    let key = CertifiedKey::new(vec![CertificateDer::from(public.as_ref().to_vec())], key);
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .map_err(other)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(key))));
    config.alpn_protocols = vec![PROTOCOL.to_vec()];
    config.send_tls13_tickets = 0;
    Ok(config)
}

fn client_config() -> Result<ClientConfig, io::Error> {
    let provider = provider();
    let verifier = AnyKey(provider.signature_verification_algorithms);
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .map_err(other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    config.alpn_protocols = vec![PROTOCOL.to_vec()];
    config.resumption = Resumption::disabled();
    config.enable_sni = false;
    Ok(config)
}

/// Six digits, all equally likely.
pub fn new_code() -> io::Result<String> {
    loop {
        let mut bytes = [0; 4];
        rand::fill(&mut bytes).map_err(other)?;
        let number = u32::from_be_bytes(bytes);
        // The last numbers would make some codes a little more likely.
        if number < u32::MAX - u32::MAX % 1_000_000 {
            return Ok(format!("{:06}", number % 1_000_000));
        }
    }
}

macro_rules! stream {
    ($self:ident, $stream:ident => $action:expr) => {
        match &mut $self.tls {
            Connection::Client(tls) => {
                let mut $stream = Stream::new(tls, &mut $self.socket);
                $action
            }
            Connection::Server(tls) => {
                let mut $stream = Stream::new(tls, &mut $self.socket);
                $action
            }
        }
    };
}

impl Channel {
    /// The device that shows the code.
    pub fn receive(socket: TcpStream, code: &str, stop: &Stop) -> Result<Self, PairError> {
        let tls = ServerConnection::new(Arc::new(server_config()?)).map_err(other)?;
        Self::pair(Connection::Server(tls), socket, code, stop, false)
    }

    /// The device where the code is typed.
    pub fn send(socket: TcpStream, code: &str, stop: &Stop) -> Result<Self, PairError> {
        // Nothing checks this name, and it is not sent.
        let name = ServerName::try_from("receiver.invalid").map_err(other)?;
        let tls = ClientConnection::new(Arc::new(client_config()?), name).map_err(other)?;
        Self::pair(Connection::Client(tls), socket, code, stop, true)
    }

    fn pair(tls: Connection, socket: TcpStream, code: &str, stop: &Stop, is_sender: bool) -> Result<Self, PairError> {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(TICK))?;
        socket.set_write_timeout(Some(TICK))?;
        socket.set_nodelay(true)?;
        let mut channel = Self { tls, socket, inbox: Vec::new(), limit: 64, stop: stop.clone() };
        let end = Instant::now() + PAIRING;
        while channel.tls.is_handshaking() {
            match channel.tls.complete_io(&mut channel.socket) {
                Ok(_) => {}
                Err(error) if is_wait(&error) => channel.check(end)?,
                Err(error) => return Err(error.into()),
            }
        }
        if channel.tls.alpn_protocol() != Some(PROTOCOL) {
            return Err(other("another version").into());
        }
        let binding = channel.tls.export_keying_material([0; 32], BINDING, None).map_err(other)?;
        let password = Password::new([code.as_bytes(), &binding].concat());
        let (sender, receiver) = (Identity::new(b"tools-slint sender"), Identity::new(b"tools-slint receiver"));
        let (state, message) = if is_sender { Spake2::<Ed25519Group>::start_a(&password, &sender, &receiver) } else { Spake2::<Ed25519Group>::start_b(&password, &sender, &receiver) };
        channel.say(Kind::Pake, &message)?;
        let theirs = channel.expect(Kind::Pake, end)?;
        let key = state.finish(&theirs).map_err(|error| other(format!("{error:?}")))?;
        let key = hmac::Key::new(hmac::HMAC_SHA256, &key);
        // The sender proves first that it knows the code. The other one, which is
        // open to anyone, gives nothing to who does not.
        if is_sender {
            channel.say(Kind::Confirm, hmac::sign(&key, b"sender").as_ref())?;
            match channel.expect(Kind::Confirm, end) {
                Ok(tag) => hmac::verify(&key, b"receiver", &tag).map_err(|_| PairError::WrongCode)?,
                // It hangs up when the code is wrong.
                Err(error) if matches!(error.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted) => return Err(PairError::WrongCode),
                Err(error) => return Err(error.into()),
            }
        } else {
            let tag = channel.expect(Kind::Confirm, end)?;
            hmac::verify(&key, b"sender", &tag).map_err(|_| PairError::WrongCode)?;
            channel.say(Kind::Confirm, hmac::sign(&key, b"receiver").as_ref())?;
        }
        channel.limit = CHUNK;
        Ok(channel)
    }

    /// Longest message that is admitted from now on.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    fn check(&self, end: Instant) -> io::Result<()> {
        if self.stop.is_set() {
            Err(io::Error::new(ErrorKind::Interrupted, "stopped"))
        } else if Instant::now() > end {
            Err(ErrorKind::TimedOut.into())
        } else {
            Ok(())
        }
    }

    /// Sends a message. Being stopped does not cut it in half, unless the
    /// other one takes nothing.
    pub fn say(&mut self, kind: Kind, content: &[u8]) -> io::Result<()> {
        let mut message = Vec::with_capacity(content.len() + 5);
        message.push(kind as u8);
        message.extend_from_slice(&(content.len() as u32).to_be_bytes());
        message.extend_from_slice(content);
        let mut rest = &message[..];
        let mut last = Instant::now();
        loop {
            let result = if rest.is_empty() { stream!(self, stream => stream.flush()).map(|()| None) } else { stream!(self, stream => stream.write(rest)).map(Some) };
            match result {
                Ok(None) => return Ok(()),
                Ok(Some(0)) => {}
                Ok(Some(count)) => {
                    rest = &rest[count..];
                    last = Instant::now();
                }
                Err(error) if is_wait(&error) => {
                    let patience = if self.stop.is_set() { Duration::from_secs(1) } else { STALL };
                    if last.elapsed() > patience {
                        return Err(ErrorKind::TimedOut.into());
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn read_message(&mut self) -> io::Result<Option<(Kind, Vec<u8>)>> {
        let Some(header) = self.inbox.first_chunk::<5>() else { return Ok(None) };
        let kind = Kind::from(header[0]).ok_or_else(|| other("unknown message"))?;
        let size = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if size > self.limit {
            return Err(other("message too long"));
        }
        if self.inbox.len() < 5 + size {
            return Ok(None);
        }
        let content = self.inbox[5..5 + size].to_vec();
        self.inbox.drain(..5 + size);
        Ok(Some((kind, content)))
    }

    fn fill(&mut self) -> io::Result<()> {
        let mut buffer = [0; 16 * 1024];
        match stream!(self, stream => stream.read(&mut buffer))? {
            0 => Err(ErrorKind::UnexpectedEof.into()),
            count => {
                self.inbox.extend_from_slice(&buffer[..count]);
                Ok(())
            }
        }
    }

    /// The next message. It fails when nothing comes in `patience`.
    pub fn hear(&mut self, patience: Duration) -> io::Result<(Kind, Vec<u8>)> {
        let mut end = Instant::now() + patience;
        loop {
            if let Some(message) = self.read_message()? {
                return Ok(message);
            }
            match self.fill() {
                Ok(()) => end = Instant::now() + patience,
                Err(error) if is_wait(&error) => {}
                Err(error) => return Err(error),
            }
            self.check(end)?;
        }
    }

    /// While pairing, the time does not grow with each byte.
    fn expect(&mut self, kind: Kind, end: Instant) -> io::Result<Vec<u8>> {
        loop {
            if let Some((found, content)) = self.read_message()? {
                return if found == kind { Ok(content) } else { Err(other("unexpected message")) };
            }
            match self.fill() {
                Err(error) if !is_wait(&error) => return Err(error),
                _ => self.check(end)?,
            }
        }
    }

    /// A message that has already come, without waiting.
    pub fn peek(&mut self) -> io::Result<Option<(Kind, Vec<u8>)>> {
        self.socket.set_nonblocking(true)?;
        let result = self.fill();
        self.socket.set_nonblocking(false)?;
        // What came before the end still counts.
        let message = self.read_message()?;
        match result {
            Err(error) if message.is_none() && !is_wait(&error) => Err(error),
            _ => Ok(message),
        }
    }

    /// Says goodbye and waits for the other one to hang up. If this one closed at
    /// once, what the other is still sending could make the system drop the last message.
    pub fn close(mut self, last: Option<(Kind, u8)>) {
        // It is said even when the user has stopped it.
        self.stop = Stop::default();
        if let Some((kind, reason)) = last
            && self.say_shortly(kind, reason).is_err()
        {
            return;
        }
        self.tls.send_close_notify();
        let _ = self.tls.complete_io(&mut self.socket);
        let _ = self.socket.shutdown(Shutdown::Write);
        let end = Instant::now() + Duration::from_secs(2);
        let mut buffer = [0; 16 * 1024];
        while Instant::now() < end {
            match self.socket.read(&mut buffer) {
                Ok(0) => break,
                Err(error) if !is_wait(&error) => break,
                _ => {}
            }
        }
    }

    fn say_shortly(&mut self, kind: Kind, reason: u8) -> io::Result<()> {
        let stopped = Stop::default();
        stopped.set();
        self.stop = stopped;
        self.say(kind, &[reason])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    pub fn sockets() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (client, listener.accept().unwrap().0)
    }

    fn pair(sender: &str, receiver: &str) -> (Result<Channel, PairError>, Result<Channel, PairError>) {
        let (client, server) = sockets();
        let receiver = receiver.to_owned();
        let other = thread::spawn(move || Channel::receive(server, &receiver, &Stop::default()));
        let sender = Channel::send(client, sender, &Stop::default());
        (sender, other.join().unwrap())
    }

    #[test]
    fn the_same_code_opens_a_channel() {
        let (sender, receiver) = pair("012345", "012345");
        let (mut sender, mut receiver) = (sender.unwrap(), receiver.unwrap());
        sender.say(Kind::Data, &[7; CHUNK]).unwrap();
        assert_eq!(receiver.hear(STALL).unwrap(), (Kind::Data, vec![7; CHUNK]));
        assert_eq!(receiver.peek().unwrap(), None);
        receiver.say(Kind::Accept, &[]).unwrap();
        assert_eq!(sender.hear(STALL).unwrap(), (Kind::Accept, vec![]));
        // More than what was agreed.
        sender.say(Kind::Data, &[7; CHUNK + 1]).unwrap();
        assert_eq!(receiver.hear(STALL).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn another_code_does_not() {
        for (sender, receiver) in [("012345", "012346"), ("", "012345")] {
            let (sender, receiver) = pair(sender, receiver);
            assert!(matches!(sender, Err(PairError::WrongCode)) && matches!(receiver, Err(PairError::WrongCode)));
        }
    }

    /// Someone in the middle who opens a connection with each one, and passes
    /// the messages of SPAKE2 from one to the other, gets nothing even though
    /// both have the right code.
    #[test]
    fn nobody_can_be_in_the_middle() {
        let raw = |tls: Connection, socket: TcpStream| Channel { tls, socket, inbox: Vec::new(), limit: 64, stop: Stop::default() };
        let (client, to_client) = sockets();
        let (to_server, server) = sockets();
        for socket in [&to_client, &to_server] {
            socket.set_read_timeout(Some(TICK)).unwrap();
        }
        let sender = thread::spawn(move || Channel::send(client, "123456", &Stop::default()));
        let receiver = thread::spawn(move || Channel::receive(server, "123456", &Stop::default()));
        let mut left = raw(Connection::Server(ServerConnection::new(Arc::new(server_config().unwrap())).unwrap()), to_client);
        let name = ServerName::try_from("receiver.invalid").unwrap();
        let mut right = raw(Connection::Client(ClientConnection::new(Arc::new(client_config().unwrap()), name).unwrap()), to_server);
        let (from_sender, from_receiver) = (left.hear(STALL).unwrap(), right.hear(STALL).unwrap());
        left.say(from_receiver.0, &from_receiver.1).unwrap();
        right.say(from_sender.0, &from_sender.1).unwrap();
        let confirm = left.hear(STALL).unwrap();
        right.say(confirm.0, &confirm.1).unwrap();
        assert!(right.hear(STALL).is_err());
        drop((left, right));
        assert!(matches!(sender.join().unwrap(), Err(PairError::WrongCode)) && matches!(receiver.join().unwrap(), Err(PairError::WrongCode)));
    }

    #[test]
    fn noise_is_not_a_channel() {
        for noise in [&b"GET / HTTP/1.1\r\n\r\n"[..], &[0x16, 3, 1, 0xff, 0xff, 1, 2, 3], &[0; 2000], b""] {
            let (mut client, server) = sockets();
            client.write_all(noise).unwrap();
            client.shutdown(Shutdown::Write).unwrap();
            assert!(matches!(Channel::receive(server, "123456", &Stop::default()), Err(PairError::Io(..))));
        }
    }

    /// Whoever sends the messages of the protocol without knowing the code.
    #[test]
    fn a_bad_message_is_not_a_channel() {
        for message in [vec![0x41; 33], vec![0x41], vec![0x42; 33], vec![0; 33], [&[0x41][..], &[0; 32]].concat(), vec![1; 65]] {
            let (client, server) = sockets();
            client.set_read_timeout(Some(TICK)).unwrap();
            let receiver = thread::spawn(move || Channel::receive(server, "123456", &Stop::default()));
            let name = ServerName::try_from("receiver.invalid").unwrap();
            let tls = Connection::Client(ClientConnection::new(Arc::new(client_config().unwrap()), name).unwrap());
            let mut channel = Channel { tls, socket: client, inbox: Vec::new(), limit: 64, stop: Stop::default() };
            channel.say(Kind::Pake, &message).unwrap();
            let _ = channel.say(Kind::Confirm, &[0; 32]);
            assert!(receiver.join().unwrap().is_err(), "{message:?}");
        }
    }

    #[test]
    fn waiting_can_be_stopped() {
        let (_client, server) = sockets();
        let stop = Stop::default();
        let other = stop.clone();
        let start = Instant::now();
        let receiver = thread::spawn(move || Channel::receive(server, "123456", &other));
        thread::sleep(Duration::from_millis(100));
        stop.set();
        assert!(receiver.join().unwrap().is_err() && start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn codes_are_six_digits() {
        let codes: std::collections::HashSet<String> = (0..200).map(|_| new_code().unwrap()).collect();
        assert!(codes.len() > 190 && codes.iter().all(|code| code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())));
    }
}
