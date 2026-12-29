//! Talks to PulseAudio or PipeWire by itself: it does not need programs or libraries of the system.

use std::ffi::CString;
use std::io::{BufReader, Read};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::Sender;

use anyhow::{Context, Result};
use pulseaudio::protocol::{self, Command};

use super::RATE;

pub fn record(device: Option<&str>, out: &Sender<Vec<f32>>) -> Result<()> {
    let path = pulseaudio::socket_path_from_env().context("no se encuentra PulseAudio ni PipeWire")?;
    let mut sock = BufReader::new(UnixStream::connect(path)?);
    let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let max = protocol::MAX_VERSION;
    let auth = protocol::AuthParams { version: max, supports_shm: false, supports_memfd: false, cookie };
    protocol::write_command_message(sock.get_mut(), 0, &Command::Auth(auth), max)?;
    let (_, reply) = protocol::read_reply_message::<protocol::AuthReply>(&mut sock, max)?;
    let version = max.min(reply.version);

    let mut props = protocol::Props::new();
    props.set(protocol::Prop::ApplicationName, CString::new("Tools")?);
    protocol::write_command_message(sock.get_mut(), 1, &Command::SetClientName(props), version)?;
    protocol::read_reply_message::<protocol::SetClientNameReply>(&mut sock, version)?;

    let mut props = protocol::Props::new();
    props.set(protocol::Prop::MediaName, CString::new("Tools")?);
    let params = protocol::RecordStreamParams {
        source_name: Some(CString::new(device.unwrap_or("@DEFAULT_MONITOR@"))?),
        sample_spec: protocol::SampleSpec {
            format: protocol::SampleFormat::S16Le,
            channels: 1,
            sample_rate: RATE as u32,
        },
        channel_map: protocol::ChannelMap::mono(),
        cvolume: Some(protocol::ChannelVolume::norm(1)),
        buffer_attr: protocol::stream::BufferAttr {
            fragment_size: (RATE / 10 * 2) as u32, // 100 ms
            max_length: u32::MAX,
            ..Default::default()
        },
        flags: protocol::stream::StreamFlags { adjust_latency: true, ..Default::default() },
        props,
        ..Default::default()
    };
    protocol::write_command_message(sock.get_mut(), 2, &Command::CreateRecordStream(params), version)?;
    protocol::read_reply_message::<protocol::CreateRecordStreamReply>(&mut sock, version)?;

    let mut buf = Vec::new();
    loop {
        let desc = protocol::read_descriptor(&mut sock)?;
        buf.resize(desc.length as usize, 0);
        sock.read_exact(&mut buf)?;
        if desc.channel == u32::MAX {
            // A notice of the server. It only matters if it closed the capture.
            if let Ok((_, Command::RecordStreamKilled(_))) =
                Command::read_tag_prefixed(&mut std::io::Cursor::new(&buf), version)
            {
                anyhow::bail!("el sistema cerró la captura");
            }
            continue;
        }
        let samples =
            buf.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0).collect();
        if out.send(samples).is_err() {
            return Ok(());
        }
    }
}
