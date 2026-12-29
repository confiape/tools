//! Captures with WASAPI what goes to an output of sound, whatever program it comes from.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVE_FORMAT_PCM, WAVEFORMATEX, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::HSTRING;

use super::RATE;

/// How often the sound is taken.
const STEP: Duration = Duration::from_millis(50);
/// How often it looks whether the user chose another output.
const LOOK: Duration = Duration::from_secs(1);
/// Of the buffer of Windows, in units of 100 ns: with this, a busy computer does not lose sound.
const BUFFER: i64 = 10_000_000;

pub fn record(device: Option<&str>, out: &Sender<Vec<f32>>) -> Result<()> {
    // SAFETY: the calls of COM get what they ask for, and only this thread uses them.
    unsafe {
        // Again after an error: then it only says that it was done.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        loop {
            let output = match device {
                Some(id) => devices.GetDevice(&HSTRING::from(id)),
                None => devices.GetDefaultAudioEndpoint(eRender, eConsole),
            }
            .context("no hay ninguna salida de sonido")?;
            let id = name(&output)?;
            let is_same = || device.is_some() || devices.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|now| name(&now)).is_ok_and(|now| now == id);
            if !listen(&output, is_same, out)? {
                return Ok(());
            }
        }
    }
}

/// Until there is another output, or nobody wants more: then it returns false.
unsafe fn listen(output: &IMMDevice, is_same: impl Fn() -> bool, out: &Sender<Vec<f32>>) -> Result<bool> {
    unsafe {
        let client: IAudioClient = output.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // Windows converts it from whatever the output uses.
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format, None)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut looked = Instant::now();
        loop {
            std::thread::sleep(STEP);
            let mut samples = Vec::new();
            // If nothing sounds, there is nothing to take.
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                capture.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    samples.resize(samples.len() + count as usize, 0.0);
                } else {
                    let sound = std::slice::from_raw_parts(data.cast::<i16>(), count as usize);
                    samples.extend(sound.iter().map(|&sample| sample as f32 / 32768.0));
                }
                capture.ReleaseBuffer(count)?;
            }
            if !samples.is_empty() && out.send(samples).is_err() {
                return Ok(false);
            }
            if looked.elapsed() >= LOOK {
                if !is_same() {
                    return Ok(true);
                }
                looked = Instant::now();
            }
        }
    }
}

unsafe fn name(device: &IMMDevice) -> windows::core::Result<Vec<u16>> {
    unsafe {
        let id = device.GetId()?;
        let name = id.as_wide().to_vec();
        CoTaskMemFree(Some(id.0 as _));
        Ok(name)
    }
}
