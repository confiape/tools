//! The backend: the `telluride-rs` crate, a Rust port of parts of yt-dlp.
//! Nothing outside this folder knows about it.

mod errors;
mod list;
mod network;
mod progress;
mod select;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use telluride::download::{self, Config};
use telluride::extractor::Context;
use telluride::http::{Fetcher, Request};
use telluride::model::Info;
use telluride::{app, js};
use url::Url;

pub use self::list::{ListLink, list_link};
use self::network::{Network, Route};
use super::{Backend, Downloaded, Entry, ErrorCode, Format, Job, List, MediaError, MediaInfo, Progress};

/// Stream addresses expire after some hours.
const INFO_LIFETIME: Duration = Duration::from_secs(60 * 60);
/// Of a playlist or a channel: two requests to YouTube.
const MAX_ENTRIES: usize = 200;
const MAX_THUMBNAIL: usize = 3 * 1024 * 1024;

#[derive(Default)]
pub struct Telluride {
    /// The last video looked up, so downloading it does not start again.
    last: Mutex<Option<Lookup>>,
}

#[derive(Clone)]
struct Lookup {
    url: Url,
    info: Info,
    time: Instant,
}

impl Telluride {
    /// `cache` keeps the site scripts already analyzed, which saves several seconds.
    pub fn new(cache: PathBuf) -> Self {
        js::set_cache_dir(cache);
        Self::default()
    }

    /// Looks the video up on a thread of its own: the script engine cannot be
    /// stopped halfway, so on cancelling it is left to finish by itself.
    fn look_up(&self, url: &Url, route: Route, job: &Job) -> Result<Info, MediaError> {
        let (send, receive) = mpsc::channel();
        let (page, network) = (url.clone(), Network::new(job, route));
        std::thread::spawn(move || {
            let context = Context { fetcher: &network, max_entries: 1 };
            let _ = send.send(app::extract_video(&context, page.as_str()));
        });
        let info = network::wait(&receive, job, None);
        job.check()?;
        let info = info.ok_or_else(|| MediaError::new(ErrorCode::Other))?;
        let info = info.map_err(|error| errors::translate(&error))?;
        if info.formats.is_empty() {
            return Err(MediaError::new(ErrorCode::NoMedia));
        }
        *self.last.lock().unwrap() = Some(Lookup { url: url.clone(), info: info.clone(), time: Instant::now() });
        Ok(info)
    }

    /// The light route first. The full one covers what it cannot open.
    fn find(&self, url: &Url, job: &Job) -> Result<Info, MediaError> {
        if !list::is_youtube_video(url) {
            return self.look_up(url, Route::Full, job);
        }
        match self.look_up(url, Route::Light, job) {
            Err(error) if !matches!(error.code, ErrorCode::Network | ErrorCode::Cancelled) => self.look_up(url, Route::Full, job),
            result => result,
        }
    }

    fn known(&self, url: &Url) -> Option<Info> {
        let last = self.last.lock().unwrap();
        last.as_ref().filter(|last| last.url == *url && last.time.elapsed() < INFO_LIFETIME).map(|last| last.info.clone())
    }
}

impl Backend for Telluride {
    fn info(&self, url: &Url, job: &Job) -> Result<MediaInfo, MediaError> {
        let info = self.find(url, job)?;
        let thumbnail = info.thumbnail.as_deref().and_then(|address| thumbnail(address, job));
        job.check()?;
        Ok(MediaInfo {
            height: info.formats.iter().filter(|format| format.has_video()).filter_map(|format| format.height).max(),
            title: info.title,
            uploader: info.uploader.filter(|name| !name.is_empty()),
            site: site_name(&info.extractor_key).or(url.host_str()).map(str::to_owned),
            duration: info.duration.map(|seconds| seconds as f64),
            thumbnail,
        })
    }

    fn list(&self, url: &Url, job: &Job) -> Result<List, MediaError> {
        let (send, receive) = mpsc::channel();
        let (page, network) = (url.clone(), Network::new(job, Route::Light));
        std::thread::spawn(move || {
            let context = Context { fetcher: &network, max_entries: MAX_ENTRIES };
            let _ = send.send(app::extract_playlist(&context, page.as_str()));
        });
        let found = network::wait(&receive, job, None);
        job.check()?;
        let found = found.ok_or_else(|| MediaError::new(ErrorCode::Other))?.map_err(|error| match errors::translate(&error) {
            MediaError { code: ErrorCode::NotFound | ErrorCode::NoMedia, detail, .. } => MediaError { detail, ..MediaError::new(ErrorCode::Playlist) },
            error => error,
        })?;
        let is_cut = found.entries.len() >= MAX_ENTRIES;
        let entries: Vec<Entry> = found
            .entries
            .into_iter()
            .filter(|entry| super::parse_url(&entry.url).is_ok_and(|url| !matches!(list_link(&url), Some(ListLink::Only))))
            .map(|entry| Entry { title: if entry.title.is_empty() || entry.title == entry.id { "Sin título".into() } else { entry.title }, url: entry.url, duration: entry.duration.map(|seconds| seconds as f64) })
            .collect();
        if entries.is_empty() {
            return Err(MediaError::new(ErrorCode::Playlist));
        }
        Ok(List { title: found.title, entries, is_cut })
    }

    fn download(&self, url: &Url, format: Format, folder: &Path, job: &Job, progress: &dyn Fn(Progress)) -> Result<Downloaded, MediaError> {
        let network = Network::new(job, Route::Full);
        let mut info = match self.known(url) {
            Some(info) => info,
            None => self.find(url, job)?,
        };
        let title = info.title.clone();
        select::keep_only(&mut info, format)?;

        // YouTube refuses the end of some videos to the light route. Better to
        // know before downloading the rest.
        if info.extractor_key == "Youtube" && info.formats.iter().any(|format| network.refuses_the_end(format)) {
            job.check()?;
            info = self.look_up(url, Route::Full, job)?;
            select::keep_only(&mut info, format)?;
        }
        job.check()?;

        // The name inside the temporary folder. The real one is given when saving.
        info.title = "media".into();
        info.id = "1".into();
        let mut output = progress::Reader::new(select::first_stage(&info, format), progress);
        let config = Config { dir: folder.to_owned(), ..Config::from_env() };
        let context = Context { fetcher: &network, max_entries: 1 };
        download::download_with(&context, &info, !matches!(format, Format::Video { .. }), &mut output, &config).map_err(|error| errors::translate(&error))?;
        Ok(Downloaded { file: finished_file(folder)?, title })
    }
}

fn site_name(key: &str) -> Option<&str> {
    match key {
        "" | "Generic" => None,
        "Youtube" => Some("YouTube"),
        _ => Some(key),
    }
}

/// The only visible file left: the crate deletes the pieces after joining them.
fn finished_file(folder: &Path) -> Result<PathBuf, MediaError> {
    let entries = std::fs::read_dir(folder).map_err(|error| MediaError::from_io(&error))?;
    let mut files = entries.flatten().map(|entry| entry.path()).filter(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        !name.starts_with('.')
    });
    match (files.next(), files.next()) {
        (Some(file), None) => Ok(file),
        _ => Err(MediaError::with_detail(ErrorCode::Other, "Unexpected files after the download")),
    }
}

/// The image, or nothing when it fails: it is only decoration.
fn thumbnail(address: &str, job: &Job) -> Option<Arc<[u8]>> {
    let mut request = Request::get(address);
    request.timeout = Some(Duration::from_secs(8));
    let response = Network::new(job, Route::Full).fetch(&request).ok()?;
    if response.status != 200 || response.body.len() > MAX_THUMBNAIL {
        return None;
    }
    is_image(&response.body).then(|| response.body.into())
}

/// Judged by the content, so nothing else (an SVG, a web page) reaches the screen as an image.
fn is_image(bytes: &[u8]) -> bool {
    matches!(bytes, [0xff, 0xd8, 0xff, ..] | [0x89, b'P', b'N', b'G', ..] | [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] | [b'G', b'I', b'F', b'8', ..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_job_stops_before_downloading() {
        let job = Job::default();
        job.cancel();
        let url = super::super::parse_url("https://media.invalid/video.mp4").unwrap();
        assert_eq!(Telluride::default().info(&url, &job).unwrap_err().code, ErrorCode::Cancelled);
    }

    #[test]
    fn recognizes_images_by_content() {
        assert!(is_image(b"\xff\xd8\xff\xe0...."));
        assert!(is_image(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!is_image(b"<svg xmlns=..."));
        assert!(!is_image(b""));
    }

    /// `cargo test -p tools-core -- --ignored`. Useful after changing the version of the crate.
    #[test]
    #[ignore = "uses the network"]
    fn downloads_real_videos() {
        let root = std::env::temp_dir().join(format!("tools-core-live-{}", std::process::id()));
        let backend = Telluride::new(root.join("cache"));
        // Free films by the Blender Foundation. The second one needs the full route.
        for id in ["SkVqJ1SGeL0", "YE7VzlLtp-4"] {
            let url = super::super::parse_url(&format!("https://www.youtube.com/watch?v={id}")).unwrap();
            let start = Instant::now();
            let info = backend.info(&url, &Job::default()).unwrap();
            println!("{} in {:.1?}", info.title, start.elapsed());
            assert!(info.thumbnail.is_some());
            for (format, extension) in [(Format::Video { quality: super::super::Quality::P480 }, "mp4"), (Format::Audio, "m4a")] {
                let folder = root.join(format!("{id}-{extension}"));
                std::fs::create_dir_all(&folder).unwrap();
                let start = Instant::now();
                let done = backend.download(&url, format, &folder, &Job::default(), &|_| {}).unwrap();
                println!("{} in {:.1?}", done.file.display(), start.elapsed());
                assert_eq!(done.file.extension().unwrap(), extension);
                assert!(std::fs::metadata(&done.file).unwrap().len() > 1_000_000);
            }
        }
        if std::env::var_os("KEEP_MEDIA").is_none() {
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// Which sites work: `MEDIA_LINKS="https://… https://…" cargo test -p tools-core tries_links -- --ignored --nocapture`.
    #[test]
    #[ignore = "uses the network, with the links that it receives"]
    fn tries_links() {
        let root = std::env::temp_dir().join(format!("tools-core-links-{}", std::process::id()));
        let backend = Telluride::new(root.join("cache"));
        for (at, link) in std::env::var("MEDIA_LINKS").unwrap_or_default().split_whitespace().enumerate() {
            let folder = root.join(at.to_string());
            std::fs::create_dir_all(&folder).unwrap();
            let url = super::super::parse_url(link).unwrap();
            let quality = super::super::Quality::P480;
            let result = backend.info(&url, &Job::default()).and_then(|info| {
                println!("{link}\n  {:?} {:?} {:?} s, {:?}p, image {}", info.site, info.title, info.duration, info.height, info.thumbnail.is_some());
                backend.download(&url, Format::Video { quality }, &folder, &Job::default(), &|_| {})
            });
            match result {
                Ok(done) => println!("  OK {} {}", done.file.display(), std::fs::metadata(&done.file).unwrap().len()),
                Err(error) => println!("  {link} {:?} {:?}", error.code, error.detail),
            }
        }
        if std::env::var_os("KEEP_MEDIA").is_none() {
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// Lists of `MEDIA_LINKS`, as [`tries_links`].
    #[test]
    #[ignore = "uses the network, with the links that it receives"]
    fn tries_lists() {
        let backend = Telluride::default();
        for link in std::env::var("MEDIA_LINKS").unwrap_or_default().split_whitespace() {
            let url = super::super::parse_url(link).unwrap();
            println!("{link} {:?}", list_link(&url));
            match backend.list(&url, &Job::default()) {
                Ok(list) => println!("  {:?}, {} entries, cut: {}\n  {:?}\n  {:?}", list.title, list.entries.len(), list.is_cut, list.entries.first(), list.entries.last()),
                Err(error) => println!("  {error:?}"),
            }
        }
    }
}
