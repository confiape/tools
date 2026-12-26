//! Whole transfers over loopback, also with a side that does not follow the rules.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{SHA256, digest};

use super::channel::{CHUNK, STALL};
use super::*;
use crate::env::{Env, SavedFile};
use crate::files::work::Source;
use crate::media::{MediaError, save_into};
use crate::net::{Stop, Task};
use crate::ui::{Picked, PickedSource};
use receive::{Options, Phase as In, State};
use transmit::{Content, Phase as Out, Request};

/// Folder of a test, which plays the platform.
struct Place {
    root: PathBuf,
    awake: AtomicI32,
    can_save: bool,
}

impl Env for Place {
    fn setting(&self, _: &str) -> Option<String> {
        None
    }

    fn set_setting(&self, _: &str, _: &str) {}

    fn cache_folder(&self) -> Option<PathBuf> {
        Some(self.root.join("cache"))
    }

    fn can_save(&self) -> bool {
        self.can_save
    }

    fn save_download(&self, file: &Path, name: &str, _: Option<&str>) -> Result<SavedFile, MediaError> {
        let path = save_into(&self.root.join("Descargas"), file, name).map_err(|error| MediaError::from_io(&error))?;
        Ok(SavedFile { name: path.file_name().unwrap().to_string_lossy().into(), path: Some(path), uri: None })
    }

    fn set_transferring(&self, active: bool) {
        self.awake.fetch_add(if active { 1 } else { -1 }, Ordering::SeqCst);
    }
}

struct Bench {
    place: Arc<Place>,
    receiver: Task<State>,
    code: String,
    port: u16,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.receiver.stop();
        wait("the receiver ends", || self.receiver.is_done());
        assert_eq!(self.place.awake.load(Ordering::SeqCst), 0);
        // Nothing half done stays anywhere.
        assert_eq!(names(&self.place.root.join("cache/received")), [""; 0]);
        let _ = std::fs::remove_dir_all(&self.place.root);
    }
}

fn wait(what: &str, ready: impl Fn() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).map(|entries| entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()).unwrap_or_default();
    names.sort();
    names
}

impl Bench {
    fn new(name: &str) -> Self {
        Self::with(name, true)
    }

    fn with(name: &str, can_save: bool) -> Self {
        let root = std::env::temp_dir().join(format!("tools-core-send-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let place = Arc::new(Place { root, awake: AtomicI32::new(0), can_save });
        let env: Arc<dyn Env> = place.clone();
        let receiver = receive::start(&env, Options { name: "Receptor".into(), port: 0, announce: false });
        wait("it listens", || receiver.look(|state| matches!(state.phase, In::Waiting { .. })));
        let In::Waiting { code, port, .. } = receiver.look(|state| state.phase.clone()) else { unreachable!() };
        Self { place, receiver, code, port }
    }

    fn env(&self) -> Arc<dyn Env> {
        self.place.clone()
    }

    fn source(&self, name: &str, content: &[u8]) -> Source {
        let folder = self.place.root.join("origen");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        std::fs::write(&path, content).unwrap();
        Source::new(&Picked { name: name.into(), mime: String::new(), source: PickedSource::Path(path) }).unwrap()
    }

    fn send_to(&self, port: u16, code: &str, content: Content) -> Task<Out> {
        transmit::start(&self.env(), Request::new("Emisor".into(), &format!("127.0.0.1:{port}"), code, content).unwrap())
    }

    fn send(&self, content: Content) -> Task<Out> {
        self.send_to(self.port, &self.code, content)
    }

    fn offer(&self) -> Offer {
        wait("the offer comes", || self.receiver.look(|state| matches!(state.phase, In::Offered(_))));
        let In::Offered(offer) = self.receiver.look(|state| state.phase.clone()) else { unreachable!() };
        offer
    }

    fn decide(&self, accept: bool) {
        self.receiver.look(|state| state.decision = Some(accept));
    }

    fn end(&self) -> State {
        wait("the receiver ends", || self.receiver.is_done());
        self.receiver.look(|state| state.clone())
    }

    fn saved(&self) -> Vec<String> {
        names(&self.place.root.join("Descargas"))
    }

    /// A sender made by hand, already paired.
    fn channel(&self) -> Channel {
        let socket = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        Channel::send(socket, &self.code, &Stop::default()).unwrap_or_else(|error| panic!("{error:?}"))
    }

    fn offer_by_hand(&self, files: &[(&str, Option<u64>)]) -> Channel {
        let mut channel = self.channel();
        let files = files.iter().map(|(name, size)| Item { name: (*name).into(), size: *size }).collect();
        channel.say(Kind::Offer, &serde_json::to_vec(&Offer { from: "Malo".into(), files, text: None }).unwrap()).unwrap();
        self.offer();
        self.decide(true);
        channel
    }
}

fn end(sender: &Task<Out>) -> Out {
    wait("the sender ends", || sender.is_done());
    sender.look(|phase| phase.clone())
}

fn failed(text: &str) -> Out {
    Out::Failed(text.into())
}

#[test]
fn sends_several_files() {
    let bench = Bench::new("several");
    let large: Vec<u8> = (0..3_000_000u32).map(|at| (at * 7 % 251) as u8).collect();
    std::fs::create_dir_all(bench.place.root.join("Descargas")).unwrap();
    std::fs::write(bench.place.root.join("Descargas/a.txt"), "mío").unwrap();
    let files = vec![bench.source("a.txt", b"hola"), bench.source("vac\u{ed}o.bin", b""), bench.source("grande.bin", &large)];
    let sender = bench.send(Content::Files(files));
    let offer = bench.offer();
    assert_eq!((&*offer.from, offer.files.len(), offer.total(), offer.is_exact()), ("Emisor", 3, 3_000_004, true));
    assert_eq!(sender.look(|phase| phase.clone()), Out::Waiting);
    assert!(bench.saved() == ["a.txt"], "nothing is written before accepting");
    // Nobody else can come in.
    assert!(TcpStream::connect(("127.0.0.1", bench.port)).is_err());
    bench.decide(true);
    assert_eq!(end(&sender), Out::Done);
    let state = bench.end();
    assert_eq!(state.phase, In::Done);
    assert_eq!(state.files.iter().map(|file| &*file.name).collect::<Vec<_>>(), ["a (1).txt", "vacío.bin", "grande.bin"]);
    let folder = bench.place.root.join("Descargas");
    assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), "mío".as_bytes());
    assert_eq!(std::fs::read(folder.join("a (1).txt")).unwrap(), b"hola");
    assert_eq!(std::fs::read(folder.join("vacío.bin")).unwrap(), b"");
    assert!(std::fs::read(folder.join("grande.bin")).unwrap() == large);
}

#[test]
fn sends_a_text() {
    let bench = Bench::new("text");
    let text = "ñandú\n".repeat(20_000);
    let sender = bench.send(Content::Text(text.clone()));
    assert_eq!(bench.offer().text, Some(text.len() as u64));
    bench.decide(true);
    assert_eq!(end(&sender), Out::Done);
    assert_eq!(bench.end().text, Some(text));
}

#[test]
fn takes_only_texts_where_nothing_can_be_saved() {
    let bench = Bench::with("no-files", false);
    let sender = bench.send(Content::Files(vec![bench.source("a.txt", b"hola")]));
    // Nobody is asked.
    assert_eq!(end(&sender), failed("El otro dispositivo no pudo guardar el archivo"));
    assert!(matches!(bench.end().phase, In::Failed(text) if text.contains("«Emisor»") && text.contains("Android 10")));
    assert!(bench.saved().is_empty());

    let bench = Bench::with("only-text", false);
    let sender = bench.send(Content::Text("hola".into()));
    bench.offer();
    bench.decide(true);
    assert_eq!(end(&sender), Out::Done);
    assert_eq!(bench.end().text.as_deref(), Some("hola"));
}

#[test]
fn stops_after_a_few_wrong_codes() {
    let bench = Bench::new("codes");
    let wrong = if bench.code == "000000" { "000001" } else { "000000" };
    for attempt in 1..=receive::ATTEMPTS {
        let sender = bench.send_to(bench.port, wrong, Content::Text("x".into()));
        assert_eq!(end(&sender), failed("El código no es el que muestra el otro dispositivo"));
        if attempt < receive::ATTEMPTS {
            wait("it is counted", || bench.receiver.look(|state| matches!(state.phase, In::Waiting { wrong, .. } if wrong == attempt)));
        }
    }
    assert!(matches!(bench.end().phase, In::Failed(text) if text.contains("3 veces")));
    let late = bench.send(Content::Text("x".into()));
    assert!(matches!(end(&late), Out::Failed(text) if text.contains("no está esperando")));
}

#[test]
fn noise_does_not_use_up_the_attempts() {
    let bench = Bench::new("noise");
    for _ in 0..5 {
        let mut socket = TcpStream::connect(("127.0.0.1", bench.port)).unwrap();
        socket.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let _ = socket.shutdown(Shutdown::Write);
        let _ = socket.read_to_end(&mut Vec::new());
    }
    let sender = bench.send(Content::Text("x".into()));
    bench.offer();
    bench.decide(true);
    assert_eq!(end(&sender), Out::Done);
}

#[test]
fn the_receiver_can_say_no() {
    let bench = Bench::new("no");
    let sender = bench.send(Content::Files(vec![bench.source("a", b"x")]));
    bench.offer();
    bench.decide(false);
    assert_eq!(end(&sender), failed("El otro dispositivo no lo aceptó"));
    assert_eq!((bench.end().phase, bench.saved().len()), (In::Failed("No se aceptó".into()), 0));
}

#[test]
fn both_can_cancel_half_way() {
    for by_sender in [true, false] {
        let bench = Bench::new(if by_sender { "cancel-sender" } else { "cancel-receiver" });
        let files = vec![bench.source("uno", b"1"), bench.source("dos", &vec![1; 400_000_000])];
        let sender = bench.send(Content::Files(files));
        bench.offer();
        bench.decide(true);
        wait("it is half way", || bench.receiver.look(|state| matches!(&state.phase, In::Receiving(progress) if progress.done > 5_000_000)));
        if by_sender { sender.stop() } else { bench.receiver.stop() }
        let (out, state) = (end(&sender), bench.end());
        let theirs = "El otro dispositivo lo canceló";
        let expected = if by_sender { (CANCELLED, theirs) } else { (theirs, CANCELLED) };
        assert_eq!((out, state.phase), (failed(expected.0), In::Failed(expected.1.into())));
        // The one that was complete stays.
        assert_eq!((bench.saved(), state.files.len()), (vec!["uno".to_owned()], 1));
    }
}

#[test]
fn cancelling_while_waiting_tells_the_other() {
    let bench = Bench::new("cancel-waiting");
    let sender = bench.send(Content::Text("x".into()));
    bench.offer();
    sender.stop();
    assert_eq!(end(&sender), failed(CANCELLED));
    assert_eq!(bench.end().phase, In::Failed("El otro dispositivo lo canceló".into()));
}

/// Passes what comes from one side to the other, with `change` in the middle.
/// It hangs up when that says so.
fn relay(target: u16, change: impl Fn(&mut [u8], usize) -> bool + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut near, _) = listener.accept().unwrap();
        let mut far = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], target))).unwrap();
        let (mut back_from, mut back_to) = (far.try_clone().unwrap(), near.try_clone().unwrap());
        thread::spawn(move || std::io::copy(&mut back_from, &mut back_to));
        let mut buffer = [0; 16 * 1024];
        let mut total = 0;
        while let Ok(count @ 1..) = near.read(&mut buffer) {
            total += count;
            if !change(&mut buffer[..count], total) || far.write_all(&buffer[..count]).is_err() {
                break;
            }
        }
        let _ = (near.shutdown(Shutdown::Both), far.shutdown(Shutdown::Both));
    });
    port
}

#[test]
fn a_cut_leaves_nothing_half_done() {
    let bench = Bench::new("cut");
    let port = relay(bench.port, |_, total| total < 3_000_000);
    let sender = bench.send_to(port, &bench.code, Content::Files(vec![bench.source("a", &vec![1; 20_000_000])]));
    bench.offer();
    bench.decide(true);
    assert_eq!(end(&sender), failed("Se perdió la conexión con el otro dispositivo"));
    assert_eq!(bench.end().phase, In::Failed("Se perdió la conexión con el otro dispositivo".into()));
    assert_eq!(bench.saved(), [""; 0]);
}

#[test]
fn an_altered_byte_ends_it() {
    let bench = Bench::new("altered");
    let port = relay(bench.port, |bytes, total| {
        if total > 3_000_000 {
            bytes[bytes.len() / 2] ^= 1;
        }
        true
    });
    let sender = bench.send_to(port, &bench.code, Content::Files(vec![bench.source("a", &vec![1; 20_000_000])]));
    bench.offer();
    bench.decide(true);
    assert!(matches!(end(&sender), Out::Failed(_)));
    assert!(matches!(bench.end().phase, In::Failed(_)));
    assert_eq!(bench.saved(), [""; 0]);
}

#[test]
fn what_comes_must_be_what_was_announced() {
    let hash = |bytes: &[u8]| digest(&SHA256, bytes).as_ref().to_vec();
    for (name, messages) in [
        ("more", vec![(Kind::Data, vec![1; 11])]),
        ("less", vec![(Kind::Data, vec![1; 9]), (Kind::End, hash(&[1; 9]))]),
        ("hash", vec![(Kind::Data, vec![1; 10]), (Kind::End, hash(&[2; 10]))]),
        ("empty", vec![(Kind::Data, vec![])]),
        ("other", vec![(Kind::Offer, vec![1])]),
        ("long", vec![(Kind::Data, vec![1; CHUNK + 1])]),
    ] {
        let bench = Bench::new(name);
        let mut channel = bench.offer_by_hand(&[("a", Some(10))]);
        assert_eq!(channel.hear(STALL).unwrap().0, Kind::Accept);
        for (kind, content) in messages {
            channel.say(kind, &content).unwrap();
        }
        assert_eq!(channel.hear(STALL).unwrap(), (Kind::Abort, vec![Reason::Broken as u8]), "{name}");
        drop(channel);
        assert!(matches!(bench.end().phase, In::Failed(_)), "{name}");
        assert_eq!(bench.saved(), [""; 0], "{name}");
    }
}

#[test]
fn a_name_cannot_leave_the_folder() {
    let bench = Bench::new("names");
    let bad = ["../../fuera.txt", "/etc/passwd", "..", ".profile", "C:\\x\\y.txt", ""];
    let files: Vec<_> = bad.iter().map(|name| (*name, Some(1))).collect();
    let mut channel = bench.offer_by_hand(&files);
    assert_eq!(channel.hear(STALL).unwrap().0, Kind::Accept);
    for _ in &bad {
        channel.say(Kind::Data, b"x").unwrap();
        channel.say(Kind::End, digest(&SHA256, b"x").as_ref()).unwrap();
        assert_eq!(channel.hear(STALL).unwrap().0, Kind::Saved);
    }
    drop(channel);
    assert_eq!(bench.end().phase, In::Done);
    assert_eq!(bench.saved(), ["C__x_y.txt", "_", "_ (1)", "_.._.._fuera.txt", "_.profile", "_etc_passwd"]);
    assert_eq!(names(&bench.place.root), ["Descargas", "cache"]);
}

#[test]
fn there_must_be_space() {
    let bench = Bench::new("space");
    let mut channel = bench.offer_by_hand(&[("a", Some(1 << 49))]);
    assert_eq!(channel.hear(STALL).unwrap(), (Kind::Abort, vec![Reason::NoSpace as u8]));
    drop(channel);
    assert!(matches!(bench.end().phase, In::Failed(text) if text.contains("espacio")));
}

#[test]
fn an_odd_offer_is_rejected() {
    let item = |size: &str| format!(r#"{{"from":"x","files":[{{"name":"a","size":{size}}}]}}"#);
    let many = format!(r#"{{"from":"x","files":[{}]}}"#, vec![r#"{"name":"a","size":1}"#; MAX_FILES + 1].join(","));
    let both = r#"{"from":"x","files":[{"name":"a","size":1}],"text":5}"#.to_owned();
    for bad in ["", "{", "[]", r#"{"from":"x"}"#, r#"{"from":"x","text":99999999}"#, &item("-1"), &item("18446744073709551615"), &many, &both] {
        assert_eq!(Offer::read(bad.as_bytes()), None, "{bad}");
    }
    let offer = Offer::read(br#"{"from":"\u001b[31m\u202eX\n","files":[{"name":"a/b","size":null}],"new":1}"#).unwrap();
    assert_eq!((&*offer.from, &*offer.files[0].name, offer.is_exact()), ("[31mX", "a_b", false));

    let bench = Bench::new("offer");
    let mut channel = bench.channel();
    channel.say(Kind::Offer, b"{}").unwrap();
    assert_eq!(channel.hear(STALL).unwrap(), (Kind::Abort, vec![Reason::Broken as u8]));
    drop(channel);
    assert!(matches!(bench.end().phase, In::Failed(_)));
}

#[test]
fn a_file_that_goes_away_is_told() {
    let bench = Bench::new("gone");
    let source = bench.source("a", b"x");
    std::fs::remove_file(source.path().unwrap()).unwrap();
    let sender = bench.send(Content::Files(vec![source]));
    assert!(matches!(end(&sender), Out::Failed(text) if text.contains("«a»")));
    assert!(matches!(bench.end().phase, In::Failed(text) if text.contains("no pudo leer")));
}

#[test]
fn checks_what_the_user_types() {
    let request = |target: &str, code: &str, text: &str| Request::new("x".into(), target, code, Content::Text(text.into())).map(|request| (request.host, request.port, request.code)).map_err(|error| error.message);
    assert_eq!(request("192.168.1.5", "123 456", "x").unwrap(), ("192.168.1.5".into(), PORT, "123456".into()));
    assert_eq!(request("192.168.1.5:99", "123-456", "x").unwrap().1, 99);
    for (target, code, text) in [("", "123456", "x"), ("a", "12345", "x"), ("a", "12345a", "x"), ("a", "123456", ""), ("a", "123456", &"x".repeat(MAX_TEXT + 1))] {
        assert!(request(target, code, text).is_err());
    }
    // An address of the internet is not even tried.
    let bench = Bench::new("remote");
    let sender = transmit::start(&bench.env(), Request::new("x".into(), "8.8.8.8", "123456", Content::Text("x".into())).unwrap());
    assert!(matches!(end(&sender), Out::Failed(text) if text.contains("red local")));
}
