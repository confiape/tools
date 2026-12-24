//! Plays short mono sounds with what each system already has, without an
//! audio library.

pub use imp::{play, stop_sound};

#[cfg(windows)]
mod imp {
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, PoisonError};

    use crate::platform::SILENT;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_LOOP, SND_MEMORY, SND_NODEFAULT};

    /// Windows reads it while it sounds.
    static SOUND: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    /// Plays the samples `times` times. More than once repeats until stopped.
    pub fn play(samples: Vec<i16>, rate: u32, times: u32) {
        let mut sound = SOUND.lock().unwrap_or_else(PoisonError::into_inner);
        silence();
        *sound = wav(&samples, rate);
        let flags = SND_MEMORY | SND_ASYNC | SND_NODEFAULT | if times > 1 { SND_LOOP } else { 0 };
        // SAFETY: with SND_MEMORY it is a pointer to a WAV file, which stays in place until `silence`.
        let done = unsafe { PlaySoundW(sound.as_ptr().cast(), std::ptr::null_mut(), flags) } != 0;
        SILENT.store(!done, Ordering::Relaxed);
    }

    pub fn stop_sound() {
        let _sound = SOUND.lock().unwrap_or_else(PoisonError::into_inner);
        silence();
    }

    fn silence() {
        // SAFETY: without a sound, it stops the current one.
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
    }

    fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
        let size = samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + samples.len() * 2);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        // PCM, one channel.
        out.extend([1, 0, 1, 0]);
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2).to_le_bytes());
        // Bytes and bits of each sample.
        out.extend([2, 0, 16, 0]);
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        out.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        out
    }
}

/// PulseAudio, which PipeWire also serves, or ALSA. They are loaded only to
/// play, so the application starts without them.
#[cfg(not(windows))]
mod imp {
    use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::platform::SILENT;

    /// Number of the sound that is playing. A new one stops the previous one.
    static CURRENT: AtomicU32 = AtomicU32::new(0);

    pub fn play(samples: Vec<i16>, rate: u32, times: u32) {
        let id = CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
        let run = move || {
            SILENT.store(false, Ordering::Relaxed);
            let done = Library::open(c"libpulse-simple.so.0").and_then(|library| pulse(&library, &samples, rate, times, id));
            if done.is_none() {
                let done = Library::open(c"libasound.so.2").and_then(|library| alsa(&library, &samples, rate, times, id));
                if done.is_none() {
                    SILENT.store(true, Ordering::Relaxed);
                    eprintln!("tools-slint: no sound output");
                }
            }
        };
        if let Err(error) = std::thread::Builder::new().name("sound".into()).spawn(run) {
            eprintln!("tools-slint: {error}");
        }
    }

    pub fn stop_sound() {
        CURRENT.fetch_add(1, Ordering::SeqCst);
    }

    struct Library(*mut c_void);

    impl Library {
        fn open(name: &CStr) -> Option<Self> {
            // SAFETY: system libraries, whose start code is meant to be loaded this way.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            (!handle.is_null()).then_some(Self(handle))
        }

        fn function(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: the handle is open.
            let address = unsafe { libc::dlsym(self.0, name.as_ptr()) };
            (!address.is_null()).then_some(address)
        }
    }

    /// Gives `write` a tenth of a second at a time, until it ends or another sound starts.
    fn feed(samples: &[i16], rate: u32, times: u32, id: u32, write: impl Fn(&[i16]) -> bool) -> bool {
        let tenth = (rate / 10) as usize;
        let chunks = (0..times).flat_map(|_| samples.chunks(tenth));
        for chunk in chunks {
            if CURRENT.load(Ordering::SeqCst) != id {
                return false;
            }
            if !write(chunk) {
                break;
            }
        }
        true
    }

    #[repr(C)]
    struct PulseFormat {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    struct PulseBuffer {
        max: u32,
        target: u32,
        prebuffer: u32,
        minimum: u32,
        fragment: u32,
    }

    fn pulse(library: &Library, samples: &[i16], rate: u32, times: u32, id: u32) -> Option<()> {
        type New = unsafe extern "C" fn(
            *const c_char,
            *const c_char,
            c_int,
            *const c_char,
            *const c_char,
            *const PulseFormat,
            *const c_void,
            *const PulseBuffer,
            *mut c_int,
        ) -> *mut c_void;
        type Write = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
        type Drain = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
        type Free = unsafe extern "C" fn(*mut c_void);

        const PLAYBACK: c_int = 1;
        const S16LE: c_int = 3;
        let format = PulseFormat { format: S16LE, rate, channels: 1 };
        // A short buffer, so it stops soon.
        let buffer = PulseBuffer { max: u32::MAX, target: rate / 5 * 2, prebuffer: u32::MAX, minimum: u32::MAX, fragment: u32::MAX };
        // SAFETY: the signatures are the ones of pulse/simple.h, and every pointer is valid during its call.
        unsafe {
            let new: New = std::mem::transmute(library.function(c"pa_simple_new")?);
            let write: Write = std::mem::transmute(library.function(c"pa_simple_write")?);
            let drain: Drain = std::mem::transmute(library.function(c"pa_simple_drain")?);
            let free: Free = std::mem::transmute(library.function(c"pa_simple_free")?);
            let null = std::ptr::null_mut();
            let stream = new(std::ptr::null(), c"Tools".as_ptr(), PLAYBACK, std::ptr::null(), c"Alarma".as_ptr(), &format, std::ptr::null(), &buffer, null);
            if stream.is_null() {
                return None;
            }
            if feed(samples, rate, times, id, |chunk| write(stream, chunk.as_ptr().cast(), size_of_val(chunk), null) == 0) {
                drain(stream, null);
            }
            free(stream);
        }
        Some(())
    }

    fn alsa(library: &Library, samples: &[i16], rate: u32, times: u32, id: u32) -> Option<()> {
        type Open = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
        type SetParams = unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
        type WriteFrames = unsafe extern "C" fn(*mut c_void, *const c_void, libc::c_ulong) -> libc::c_long;
        type OnStream = unsafe extern "C" fn(*mut c_void) -> c_int;

        const PLAYBACK: c_int = 0;
        const S16LE: c_int = 2;
        const INTERLEAVED: c_int = 3;
        // SAFETY: the signatures are the ones of alsa/pcm.h, and every pointer is valid during its call.
        unsafe {
            let open: Open = std::mem::transmute(library.function(c"snd_pcm_open")?);
            let set_params: SetParams = std::mem::transmute(library.function(c"snd_pcm_set_params")?);
            let write: WriteFrames = std::mem::transmute(library.function(c"snd_pcm_writei")?);
            let drain: OnStream = std::mem::transmute(library.function(c"snd_pcm_drain")?);
            let close: OnStream = std::mem::transmute(library.function(c"snd_pcm_close")?);
            let mut stream = std::ptr::null_mut();
            if open(&mut stream, c"default".as_ptr(), PLAYBACK, 0) < 0 {
                return None;
            }
            let ready = set_params(stream, S16LE, INTERLEAVED, 1, rate, 1, 200_000) >= 0;
            if ready && feed(samples, rate, times, id, |chunk| write(stream, chunk.as_ptr().cast(), chunk.len() as libc::c_ulong) >= 0) {
                drain(stream);
            }
            close(stream);
            ready.then_some(())
        }
    }
}
