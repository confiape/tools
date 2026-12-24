//! Chooses the streams. The crate always takes the best ones of any kind,
//! which often means a WebM; here MP4 comes first and the height has a limit.

use telluride::download::select::protocol_of;
use telluride::model::{Format as Stream, Info};

use super::super::{ErrorCode, Format, MediaError, Stage};

/// Leaves in `info` only what has to be downloaded: a video and its audio, or a single file.
pub fn keep_only(info: &mut Info, format: Format) -> Result<(), MediaError> {
    let streams: Vec<&Stream> = info.formats.iter().filter(|stream| protocol_of(stream).is_supported() && !stream.url.is_empty()).collect();
    let chosen = match format {
        Format::Audio | Format::Mp3 => audio(&streams),
        Format::Video { quality } => video(&streams, quality.max_height()),
    };
    info.formats = chosen.into_iter().cloned().collect();
    if info.formats.is_empty() {
        Err(MediaError::new(ErrorCode::NoMedia))
    } else {
        Ok(())
    }
}

pub fn first_stage(info: &Info, format: Format) -> Stage {
    match (format, info.formats.len()) {
        (Format::Audio | Format::Mp3, _) => Stage::Audio,
        (_, 1) => Stage::Media,
        _ => Stage::Video,
    }
}

fn is_mp4(stream: &Stream) -> bool {
    matches!(stream.ext.as_str(), "mp4" | "m4a" | "m4v" | "mov")
}

/// The best stream with this rank. The crate lists them from worst to best.
fn best<'a, R: Ord>(streams: impl Iterator<Item = &'a Stream>, rank: impl Fn(&Stream) -> R) -> Option<&'a Stream> {
    streams.max_by_key(|stream| rank(stream))
}

/// Sound without picture. `-drc` marks a copy with the volume leveled.
fn best_audio<'a>(streams: &[&'a Stream], mp4: bool) -> Option<&'a Stream> {
    let audio = streams.iter().copied().filter(|stream| stream.has_audio() && !stream.has_video());
    best(audio, |stream| (is_mp4(stream) == mp4, !stream.format_id.ends_with("-drc")))
}

fn audio<'a>(streams: &[&'a Stream]) -> Vec<&'a Stream> {
    let alone = best_audio(streams, true);
    // Otherwise the sound is copied out of a video: one of medium size is enough.
    let medium = || {
        let both = || streams.iter().copied().filter(|stream| stream.has_audio());
        both().filter(|stream| stream.height.is_some_and(|height| height >= 360)).min_by_key(|stream| stream.height).or_else(|| both().next_back())
    };
    alone.or_else(medium).into_iter().collect()
}

fn video<'a>(streams: &[&'a Stream], limit: Option<u32>) -> Vec<&'a Stream> {
    let pictures = || streams.iter().copied().filter(|stream| stream.has_video());
    let has_audio = streams.iter().any(|stream| stream.has_audio() && !stream.has_video());
    // A video without sound is the last resort.
    let usable = |stream: &&Stream| stream.has_audio() || has_audio;
    let fits = |stream: &&Stream| match (limit, short_side(stream)) {
        (Some(limit), Some(size)) => size <= limit,
        _ => true,
    };
    let rank = |stream: &Stream| {
        let codec = stream.vcodec.as_str();
        // H.264 plays everywhere.
        let codec = if codec.starts_with("avc1") || codec.starts_with("h264") { 1 } else { 0 };
        (short_side(stream), is_mp4(stream), codec)
    };
    let picture = best(pictures().filter(usable).filter(fits), rank)
        // Everything is larger than asked: take the smallest.
        .or_else(|| pictures().filter(usable).min_by_key(|stream| short_side(stream)))
        .or_else(|| best(pictures(), rank));

    let Some(picture) = picture else {
        // Some sites do not say what a stream has.
        return streams.last().copied().into_iter().collect();
    };
    let sound = if picture.has_audio() { None } else { best_audio(streams, is_mp4(picture)) };
    std::iter::once(picture).chain(sound).collect()
}

/// "720p" is the height of a wide video and the width of a tall one.
fn short_side(stream: &Stream) -> Option<u32> {
    match (stream.width, stream.height) {
        (Some(width), Some(height)) => Some(width.min(height)),
        (_, height) => height,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Quality;
    use super::*;
    use telluride::download::select::{choose_with, native_merge_supported, Plan};

    fn stream(id: &str, ext: &str, vcodec: &str, acodec: &str, size: (u32, u32)) -> Stream {
        let mut stream = Stream::new(id, format!("https://cdn.example/{id}"), ext);
        stream.vcodec = vcodec.into();
        stream.acodec = acodec.into();
        (stream.width, stream.height) = (Some(size.0).filter(|size| *size > 0), Some(size.1).filter(|size| *size > 0));
        stream
    }

    /// Like YouTube: H.264 up to 1080p, and more only in other codecs.
    fn youtube() -> Vec<Stream> {
        vec![
            stream("251-drc", "webm", "none", "opus", (0, 0)),
            stream("140", "m4a", "none", "mp4a.40.2", (0, 0)),
            stream("140-drc", "m4a", "none", "mp4a.40.2", (0, 0)),
            stream("251", "webm", "none", "opus", (0, 0)),
            stream("18", "mp4", "avc1.42001E", "mp4a.40.2", (640, 360)),
            stream("135", "mp4", "avc1.4D401E", "none", (854, 480)),
            stream("136", "mp4", "avc1.4D401F", "none", (1280, 720)),
            stream("247", "webm", "vp9", "none", (1280, 720)),
            stream("398", "mp4", "av01.0.05M.08", "none", (1280, 720)),
            stream("137", "mp4", "avc1.640028", "none", (1920, 1080)),
            stream("399", "mp4", "av01.0.08M.08", "none", (1920, 1080)),
            stream("401", "mp4", "av01.0.13M.08", "none", (3840, 2160)),
            stream("315", "webm", "vp9", "none", (3840, 2160)),
        ]
    }

    fn chosen(formats: Vec<Stream>, format: Format) -> Vec<String> {
        let mut info = Info { formats, ..Info::default() };
        keep_only(&mut info, format).unwrap();
        info.formats.into_iter().map(|stream| stream.format_id).collect()
    }

    const fn up_to(quality: Quality) -> Format {
        Format::Video { quality }
    }

    #[test]
    fn respects_the_quality_and_prefers_h264_with_aac() {
        assert_eq!(chosen(youtube(), up_to(Quality::P1080)), ["137", "140"]);
        assert_eq!(chosen(youtube(), up_to(Quality::P720)), ["136", "140"]);
        assert_eq!(chosen(youtube(), up_to(Quality::P480)), ["135", "140"]);
        assert_eq!(chosen(youtube(), up_to(Quality::Best)), ["401", "140"]);
    }

    #[test]
    fn the_crate_joins_the_choice_into_an_mp4() {
        for quality in [Quality::Best, Quality::P720] {
            let mut info = Info { formats: youtube(), ..Info::default() };
            keep_only(&mut info, up_to(quality)).unwrap();
            let plan = choose_with(&info, &native_merge_supported);
            assert!(matches!(plan, Some(Plan::Merge { ref ext, .. }) if ext == "mp4"), "{plan:?}");
        }
    }

    #[test]
    fn audio_only_prefers_m4a() {
        assert_eq!(chosen(youtube(), Format::Audio), ["140"]);
        let opus: Vec<_> = youtube().into_iter().filter(|stream| !stream.acodec.starts_with("mp4a")).collect();
        assert_eq!(chosen(opus, Format::Audio), ["251"]);
        let joined = vec![stream("240", "mp4", "avc1", "mp4a", (426, 240)), stream("480", "mp4", "avc1", "mp4a", (854, 480)), stream("1080", "mp4", "avc1", "mp4a", (1920, 1080))];
        assert_eq!(chosen(joined, Format::Audio), ["480"]);
    }

    #[test]
    fn measures_tall_videos_by_their_width() {
        let tall = vec![stream("a", "mp4", "avc1", "mp4a", (720, 1280)), stream("b", "mp4", "avc1", "mp4a", (1080, 1920))];
        assert_eq!(chosen(tall, up_to(Quality::P720)), ["a"]);
    }

    #[test]
    fn always_finds_something_to_download() {
        let large = vec![stream("720", "mp4", "avc1", "mp4a", (1280, 720)), stream("1080", "mp4", "avc1", "mp4a", (1920, 1080))];
        assert_eq!(chosen(large, up_to(Quality::P480)), ["720"]);
        let unknown = vec![Stream::new("0", "https://cdn.example/v.mp4", "mp4")];
        assert_eq!(chosen(unknown, up_to(Quality::P480)), ["0"]);
        let silent = vec![stream("s", "mp4", "avc1", "none", (640, 360))];
        assert_eq!(chosen(silent, up_to(Quality::Best)), ["s"]);
        let vp9 = vec![stream("o", "webm", "none", "opus", (0, 0)), stream("m", "m4a", "none", "mp4a", (0, 0)), stream("v", "webm", "vp9", "none", (640, 360))];
        assert_eq!(chosen(vp9, up_to(Quality::Best)), ["v", "o"]);
        assert_eq!(keep_only(&mut Info::default(), Format::Audio).unwrap_err().code, ErrorCode::NoMedia);
    }
}
