use super::*;
use crate::files::disk::tests::Scratch;
use crate::files::{Made, Task as Any, perform};

/// Six seconds, a key picture every two, and turned a quarter to the right as in a phone.
const CLIP: &[u8] = include_bytes!("../../../data/test/clip.mp4");

fn run(folder: &Scratch, name: &str, content: &[u8], task: Task) -> std::result::Result<Found, String> {
    let path = folder.file(name, content);
    let out = folder.0.join("out");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir(&out).unwrap();
    let found = perform(Any::Media(task), &[Input::from_path(&path)], &out).remove(0);
    let left = std::fs::read_dir(&out).unwrap().count();
    assert_eq!(left, usize::from(matches!(found, Ok(Found::Made(_)))), "{found:?}");
    found
}

fn make(folder: &Scratch, name: &str, content: &[u8], task: Task) -> std::result::Result<(Made, Vec<u8>), String> {
    run(folder, name, content, task).map(|found| {
        let Found::Made(made) = found else { panic!() };
        let bytes = std::fs::read(folder.0.join("out").join(&made.name)).unwrap();
        assert_eq!(bytes.len() as u64, made.after);
        (made, bytes)
    })
}

fn info(folder: &Scratch, name: &str, content: &[u8]) -> Info {
    let Found::Media(info) = run(folder, name, content, Task::Inspect).unwrap() else { panic!() };
    info
}

fn part(start: f64, end: f64) -> Task {
    Task::Cut(Range { start, end: Some(end) })
}

/// A second of silence and one of a tone, in stereo.
fn wav() -> Vec<u8> {
    const RATE: u32 = 8000;
    let sound: Vec<u8> = (0..RATE * 2).flat_map(|at| [if at < RATE { 0 } else { ((at as f32 * 0.6).sin() * 9000.0) as i16 }; 2]).flat_map(i16::to_le_bytes).collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + sound.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 4).to_le_bytes());
    out.extend(b"\x04\0\x10\0data");
    out.extend((sound.len() as u32).to_le_bytes());
    out.extend(sound);
    out
}

#[test]
fn reads_and_writes_times() {
    for (text, seconds) in [("83", 83.0), ("1:23.5", 83.5), ("1:02:03", 3723.0), (" 0:07,25 ", 7.25), ("90:00", 5400.0), ("0", 0.0)] {
        assert_eq!(parse_time(text), Some(seconds), "{text}");
    }
    for text in ["", ":", "1:", "1:60", "-1", "a", "1:2:3:4", "1e5", "nan", "1.5:20"] {
        assert_eq!(parse_time(text), None, "{text}");
    }
    assert_eq!((show_time(83.5).as_str(), show_time(3723.0).as_str(), show_time(59.96).as_str()), ("1:23.5", "1:02:03", "1:00"));
}

#[test]
fn tells_what_a_file_has() {
    let folder = Scratch::new();
    let clip = info(&folder, "a.mp4", CLIP);
    assert!((clip.seconds.unwrap() - 6.0).abs() < 0.1, "{clip:?}");
    assert_eq!(clip.video, Some(Video { codec: "H.264".into(), width: 120, height: 160, rate: Some(10.0) }));
    assert_eq!((clip.audio, clip.copy.as_deref(), clip.can_cut), (Some(Audio { codec: "AAC".into(), rate: 22050, channels: 1 }), Some("m4a"), true));
    let sound = info(&folder, "a.wav", &wav());
    assert_eq!((sound.seconds, sound.video, sound.copy), (Some(2.0), None, None));
}

#[test]
fn cuts_at_the_key_picture_before() {
    let folder = Scratch::new();
    let (made, bytes) = make(&folder, "viaje.mp4", CLIP, part(3.0, 4.5)).unwrap();
    assert_eq!(made.name, "viaje (recorte).mp4");
    assert_eq!(made.notes, ["Empieza en 0:02, que es el fotograma clave anterior a 0:03"]);
    let cut = info(&folder, "b.mp4", &bytes);
    // Still turned, and with the same sound.
    assert_eq!(cut.video.map(|video| (video.width, video.height)), Some((120, 160)));
    let seconds = cut.seconds.unwrap();
    assert!((2.4..2.8).contains(&seconds), "{seconds}");
    let (_, tracks) = container::demux(&mut std::io::Cursor::new(&bytes)).unwrap();
    for track in &tracks {
        let first = (0..track.samples.len()).map(|at| time(track, at)).min().unwrap();
        // Only what is needed to decode the sound goes before.
        assert!(seconds_of(track, first).abs() < 0.12, "{:?}: {first}", track.meta.kind);
    }
    assert!(tracks[0].samples[0].sync);

    let (whole, _) = make(&folder, "viaje.mp4", CLIP, Task::Cut(Range::default())).unwrap();
    assert!(whole.notes.is_empty());
    assert!(make(&folder, "a.mp4", CLIP, part(9.0, 10.0)).unwrap_err().contains("después del final"));
    assert!(make(&folder, "a.mp4", CLIP, part(3.0, 2.0)).unwrap_err().contains("después del inicio"));
}

fn seconds_of(track: &Track, ticks: i64) -> f64 {
    seconds(track, ticks)
}

#[test]
fn takes_the_sound_apart() {
    let folder = Scratch::new();
    let (made, bytes) = make(&folder, "a.mp4", CLIP, Task::Sound).unwrap();
    assert_eq!(made.name, "a.m4a");
    let sound = info(&folder, "b.m4a", &bytes);
    assert!(sound.video.is_none() && (sound.seconds.unwrap() - 6.0).abs() < 0.1, "{sound:?}");
    assert!(make(&folder, "a.wav", &wav(), Task::Sound).unwrap_err().contains("Elige MP3"));
}

#[test]
fn cuts_plain_sound() {
    let folder = Scratch::new();
    let (made, bytes) = make(&folder, "a.wav", &wav(), part(0.5, 1.5)).unwrap();
    assert_eq!((made.name.as_str(), bytes.len()), ("a (recorte).wav", 44 + 32000));
    assert_eq!(info(&folder, "b.wav", &bytes).seconds, Some(1.0));
    assert_eq!(bytes[44..], wav()[44 + 16000..44 + 48000]);

    // Pieces of 128 kbps at 44.1 kHz without content, after tags and a table.
    let mut mp3 = b"ID3\x04\0\0\0\0\0\x05title".to_vec();
    let mut piece = vec![0; 417];
    piece[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x40]);
    let mut table = piece.clone();
    table[36..40].copy_from_slice(b"Info");
    mp3.extend(&table);
    for _ in 0..200 {
        mp3.extend(&piece);
    }
    mp3.extend(b"TAG and the old ones");
    let whole = info(&folder, "a.mp3", &mp3);
    assert!((whole.seconds.unwrap() - 200.0 * 1152.0 / 44100.0).abs() < 1e-6, "{whole:?}");
    let (_, bytes) = make(&folder, "a.mp3", &mp3, part(1.0, 3.0)).unwrap();
    assert!(bytes.starts_with(b"ID3") && bytes[15..].windows(4).any(|bytes| bytes == b"Xing"));
    let cut = info(&folder, "b.mp3", &bytes).seconds.unwrap();
    assert!((cut - 2.0).abs() < 0.06, "{cut}");
}

#[test]
fn damaged_files_are_errors() {
    let folder = Scratch::new();
    for (name, content) in [("a.mp4", &CLIP[..2000]), ("a.mp4", b"\0\0\0\x18ftypmp42nothing more here"), ("a.webm", b"\x1a\x45\xdf\xa3"), ("a.wav", b"RIFF\0\0\0\0WAVE"), ("a.txt", b"hola, no soy un video"), ("a.mp3", &[0xff; 5000])] {
        for task in [part(0.0, 1.0), Task::Sound] {
            assert!(make(&folder, name, content, task).is_err(), "{name}");
        }
    }
    // Any byte can be wrong: it may fail, but it has to end.
    for at in (0..CLIP.len().min(9000)).step_by(37) {
        let mut wrong = CLIP.to_vec();
        wrong[at] ^= 0xff;
        let _ = make(&folder, "a.mp4", &wrong, part(1.0, 3.0));
    }
}

/// Only where the system has the decoders.
#[cfg(target_os = "linux")]
#[test]
fn converts_with_the_decoders_of_the_system() {
    let folder = Scratch::new();
    let (made, bytes) = match make(&folder, "a.wav", &wav(), Task::Mp3(64)) {
        Err(error) if error.contains("Falta") => return eprintln!("skipped: {error}"),
        result => result.unwrap(),
    };
    assert_eq!(made.name, "a.mp3");
    assert!((info(&folder, "b.mp3", &bytes).seconds.unwrap() - 2.0).abs() < 0.2);
    let options = Gif { range: Range { start: 1.0, end: Some(3.0) }, width: 60, rate: 5 };
    let (made, bytes) = match make(&folder, "a.mp4", CLIP, Task::Gif(options)) {
        Err(error) if error.contains("Falta") => return eprintln!("skipped: {error}"),
        result => result.unwrap(),
    };
    assert_eq!((made.name.as_str(), made.notes[0].as_str()), ("a.gif", "60 × 80, 0:02 a 5 imágenes por segundo"));
    let mut decoder = ::gif::DecodeOptions::new().read_info(&bytes[..]).unwrap();
    assert_eq!((decoder.width(), decoder.height()), (60, 80));
    let mut length = 0;
    while let Some(frame) = decoder.read_next_frame().unwrap() {
        length += frame.delay;
    }
    assert_eq!(length, 200);
    assert!(make(&folder, "a.wav", &wav(), Task::Gif(options)).unwrap_err().contains("no tiene video"));
}
