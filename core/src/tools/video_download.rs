//! Video and audio downloads. The current video and its download live outside
//! the screen, so a download goes on, and can be followed, after visiting
//! another tool.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use regex::Regex;
use url::Url;

use crate::env::{Env, SavedFile};
use crate::error::Error;
use crate::files::work::{Origin, Source, State as WorkState, Target, Work};
use crate::files::{Task, media as local};
use crate::js;
use crate::media::{self, Backend, ErrorCode, Format, Job, Jobs, ListLink, MediaError, MediaInfo, Progress, Quality, Saver, Stage, Telluride};
use crate::tools::file_panel::check_can_save;
use crate::tools::video_list::{self, List};
use crate::tools::saved::Opener;
use crate::ui::{Event, Ui};

/// The first web address in the text: phones often share it after the title.
pub fn find_url(text: &str) -> Option<String> {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>"]+"#).unwrap());
    let address = ADDRESS.find(text)?.as_str().trim_end_matches([')', '.', ',', ';', ':', '!', '?', '»', '”', '\'', ']']);
    Url::parse(address).is_ok().then(|| address.to_owned())
}

/// 3725 becomes "1:02:05".
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    let (hours, minutes, rest) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{rest:02}") } else { format!("{minutes}:{rest:02}") }
}

/// Decimal units with up to one decimal: 12345678 becomes "12,3 MB".
pub fn format_size(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0.0);
    let mut unit = 0;
    while unit < UNITS.len() - 1 && value >= if unit == 0 { 1000.0 } else { 999.95 } {
        value /= 1000.0;
        unit += 1;
    }
    // Halves go up, as in the browser.
    let tenths = if unit < 2 { (value + 0.5).floor() * 10.0 } else { (value * 10.0 + 0.5).floor() } as u64;
    let decimals = if tenths.is_multiple_of(10) { String::new() } else { format!(",{}", tenths % 10) };
    format!("{}{decimals} {}", tenths / 10, UNITS[unit])
}

#[derive(Debug, PartialEq)]
pub struct ProgressView {
    pub label: Cow<'static, str>,
    /// From 0 to 100, when it can be known.
    pub percent: Option<u8>,
    pub detail: String,
}

pub fn describe_progress(progress: &Progress) -> ProgressView {
    let label = match progress.stage {
        Stage::Preparing => "Preparando la descarga",
        Stage::Video => "Descargando video",
        Stage::Audio => "Descargando audio",
        Stage::Media => "Descargando",
        Stage::Merging => "Uniendo video y audio",
        Stage::Converting => "Pasando a MP3",
        Stage::Saving => "Guardando en Descargas",
    };
    let total = progress.total.filter(|&total| total > 0);
    let percent = progress.downloaded.zip(total).map(|(done, total)| (done as f64 / total as f64 * 100.0).min(100.0) as u8);
    let mut details = Vec::new();
    if let Some(done) = progress.downloaded {
        let done = format_size(done as f64);
        details.push(total.map_or(done.clone(), |total| format!("{done} de {}", format_size(total as f64))));
    }
    if let Some(speed) = progress.speed.filter(|&speed| speed > 0.0) {
        details.push(format!("{}/s", format_size(speed)));
    }
    if let Some(eta) = progress.eta.filter(|&eta| eta >= 1.0) {
        details.push(format!("quedan {}", format_duration(eta)));
    }
    ProgressView { label: label.into(), percent, detail: details.join(" · ") }
}

/// "Blender · 10:35 · hasta 2160p · YouTube"
pub fn describe_info(info: &MediaInfo) -> String {
    let duration = info.duration.filter(|&duration| duration > 0.0).map(format_duration);
    let height = info.height.filter(|&height| height > 0).map(|height| format!("hasta {height}p"));
    [info.uploader.clone(), duration, height, info.site.clone()].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    Searching,
    Ready,
    Downloading,
    Done,
}

#[derive(Default)]
struct Session {
    text: String,
    phase: Phase,
    /// The address that `info` belongs to.
    url: String,
    info: Option<MediaInfo>,
    progress: Option<Progress>,
    saved: Option<SavedFile>,
    list: Option<List>,
    /// The list that the video was opened from.
    around: Option<Url>,
    error: Option<MediaError>,
    is_cancelling: bool,
    /// Part of the MP3 that is done.
    converted: f32,
}

impl Session {
    fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Searching | Phase::Downloading)
    }

    /// The one of a row of the list, or the only one.
    fn file(&self, at: Option<usize>) -> Option<SavedFile> {
        at.map_or(self.saved.as_ref(), |at| self.list.as_ref()?.file(at)).cloned()
    }

    /// Those that can be opened now.
    fn files(&self) -> Vec<SavedFile> {
        self.list.as_ref().map_or_else(|| self.saved.iter().cloned().collect(), List::files)
    }

    fn set_text(&mut self, text: &str) {
        // What is on screen no longer matches the address.
        if !self.is_busy() {
            *self = Self { text: text.to_owned(), ..Self::default() };
        }
    }

    fn start(&mut self, during: Phase) {
        self.phase = during;
        self.error = None;
        self.saved = None;
        self.progress = None;
        self.is_cancelling = false;
    }

    /// Ends the work, well in `next` or back in `back`.
    fn finish(&mut self, next: Phase, back: Phase, result: Result<(), MediaError>) {
        self.phase = if result.is_ok() { next } else { back };
        self.error = result.err().filter(|error| error.code != ErrorCode::Cancelled);
        self.is_cancelling = false;
        if let Some(list) = &mut self.list {
            list.finish();
        }
    }
}

static SESSION: LazyLock<Mutex<Session>> = LazyLock::new(Mutex::default);
static JOBS: LazyLock<Jobs> = LazyLock::new(Jobs::default);

fn session() -> MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deletes what is left in the folder of temporary files, for when the application starts and ends.
pub fn clean_cache(env: &dyn Env) {
    if let Some(cache) = env.cache_folder() {
        media::clean_stale(&cache.join("media"));
        media::clean_stale(&cache.join("received"));
        crate::files::disk::clean_stale(&cache.join("files"));
    }
}

/// Cancels the download and waits for its clean-up, for when the application closes.
pub fn shut_down() {
    JOBS.shut_down(Duration::from_secs(3));
}

fn backend(env: &dyn Env) -> Result<&'static dyn Backend, MediaError> {
    static BACKEND: OnceLock<Telluride> = OnceLock::new();
    let cache = env.cache_folder().ok_or_else(|| MediaError::new(ErrorCode::CannotSave))?;
    Ok(BACKEND.get_or_init(|| Telluride::new(cache.join("telluride"))))
}

/// Runs the only job allowed at a time, in a thread that may block.
fn run(next: Phase, back: Phase, work: impl FnOnce(&Job) -> Result<(), MediaError> + Send + 'static) {
    let task = move || {
        let result = JOBS.run(work);
        session().finish(next, back, result);
    };
    if let Err(error) = std::thread::Builder::new().name("media".into()).stack_size(8 * 1024 * 1024).spawn(task) {
        session().finish(next, back, Err(MediaError::with_detail(ErrorCode::Other, error)));
    }
}

fn search(env: &Arc<dyn Env>) {
    let address = {
        let mut session = session();
        if session.is_busy() {
            return;
        }
        session.info = None;
        session.list = None;
        session.around = None;
        session.start(Phase::Searching);
        find_url(&session.text)
    };
    let url = address.as_deref().ok_or_else(|| MediaError::new(ErrorCode::InvalidUrl)).and_then(media::parse_url);
    let url = match url {
        Ok(url) => url,
        Err(error) => return session().finish(Phase::Ready, Phase::Idle, Err(error)),
    };
    match media::list_link(&url) {
        Some(ListLink::Only) => return read_list(env, url),
        Some(ListLink::Around(list)) => session().around = Some(list),
        None => {}
    }
    let env = env.clone();
    run(Phase::Ready, Phase::Idle, move |job| {
        let info = backend(&*env)?.info(&url, job)?;
        let mut session = session();
        session.url = url.into();
        session.info = Some(info);
        Ok(())
    });
}

fn read_list(env: &Arc<dyn Env>, url: Url) {
    let env = env.clone();
    run(Phase::Ready, Phase::Idle, move |job| {
        let list = backend(&*env)?.list(&url, job)?;
        session().list = Some(list.into());
        Ok(())
    });
}

/// Changes the video on the screen for the list that it belongs to.
fn open_list(env: &Arc<dyn Env>) {
    let url = {
        let mut session = session();
        if session.is_busy() {
            return;
        }
        let Some(url) = session.around.take() else { return };
        session.info = None;
        session.start(Phase::Searching);
        url
    };
    read_list(env, url);
}

/// Where to save, with the folder inside.
struct Downloads<'a>(&'a dyn Env, Option<&'a str>);

impl Saver for Downloads<'_> {
    type Saved = SavedFile;

    fn save(&self, file: &Path, name: &str) -> Result<SavedFile, MediaError> {
        self.0.save_download(file, name, self.1)
    }
}

/// Keeps the application working in the background while it exists.
struct Awake<'a>(&'a dyn Env);

impl<'a> Awake<'a> {
    fn new(env: &'a dyn Env) -> Self {
        env.set_downloading(true);
        Self(env)
    }
}

impl Drop for Awake<'_> {
    fn drop(&mut self) {
        self.0.set_downloading(false);
    }
}

/// Bits per second of an MP3, more than what the sites give.
const MP3_RATE: u32 = 192;

/// Makes an MP3 with the same process as the tools for files.
fn to_mp3(env: &Arc<dyn Env>, file: &Path, job: &Job) -> Result<PathBuf, MediaError> {
    let failed = |detail: String| MediaError::with_detail(ErrorCode::CannotConvert, detail);
    let source = Source { name: "media".into(), size: None, place: Origin::Path(file.to_owned()) };
    let target = Target { folder: file.parent().map(Path::to_owned), name: "media".into(), always_folder: false };
    let work = Work::start(env, Task::Media(local::Task::Mp3(MP3_RATE)), vec![source], Some(target));
    let outcome = loop {
        // Dropping it stops the process.
        job.check()?;
        match work.state() {
            WorkState::Finished(result) => break result.map_err(failed)?,
            WorkState::Running(part, _) => {
                session().converted = part.max(0.0);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if let Some(Err(error)) = outcome.items.into_iter().next() {
        return Err(failed(error));
    }
    outcome.saved.and_then(|saved| saved.path).ok_or_else(|| failed("No file".into()))
}

fn save(env: &Arc<dyn Env>, url: &str, folder: Option<&str>, format: Format, job: &Job) -> Result<SavedFile, MediaError> {
    let url = media::parse_url(url)?;
    let temp = env.cache_folder().ok_or_else(|| MediaError::new(ErrorCode::CannotSave))?.join("media");
    media::clean_stale(&temp);
    let progress = |progress| session().progress = Some(progress);
    media::download(backend(&**env)?, &Downloads(&**env, folder), &|file, job| to_mp3(env, file, job), &temp, &url, format, job, &progress)
}

fn download(env: &Arc<dyn Env>, format: Format) {
    let url = {
        let mut session = session();
        if session.is_busy() || session.info.is_none() {
            return;
        }
        session.start(Phase::Downloading);
        session.url.clone()
    };
    let env = env.clone();
    run(Phase::Done, Phase::Ready, move |job| {
        let _awake = Awake::new(&*env);
        let saved = save(&env, &url, None, format, job)?;
        env.finished("Descarga terminada", std::slice::from_ref(&saved));
        session().saved = Some(saved);
        Ok(())
    });
}

fn download_list(env: &Arc<dyn Env>, format: Format) {
    let folder = {
        let mut session = session();
        if session.is_busy() {
            return;
        }
        let Some(list) = session.list.as_mut().filter(|list| list.pending() > 0) else { return };
        list.start();
        let folder = video_list::folder(&list.title);
        session.start(Phase::Downloading);
        folder
    };
    let env = env.clone();
    run(Phase::Ready, Phase::Ready, move |job| {
        let _awake = Awake::new(&*env);
        let change = |change: &mut dyn FnMut(&mut List)| {
            if let Some(list) = &mut session().list {
                change(list);
            }
        };
        let new = std::cell::RefCell::new(Vec::new());
        let result = video_list::run(job, &change, &|url| {
            session().progress = None;
            let saved = save(&env, url, Some(&folder), format, job)?;
            session().saved = Some(saved.clone());
            new.borrow_mut().push(saved.clone());
            Ok(saved)
        });
        if result.is_ok() && !new.borrow().is_empty() {
            env.finished("Lista descargada", &new.borrow());
        }
        result
    });
}

fn cancel() {
    session().is_cancelling = true;
    JOBS.cancel();
}

const QUALITIES: [(Quality, &str); 4] = [(Quality::Best, "La mejor"), (Quality::P1080, "1080p"), (Quality::P720, "720p"), (Quality::P480, "480p")];

fn chosen_format(ui: &Ui) -> Format {
    match (ui.choice("kind"), ui.choice("audio")) {
        (0, _) => Format::Video { quality: QUALITIES[ui.choice("quality").min(3)].0 },
        (_, 0) => Format::Audio,
        _ => Format::Mp3,
    }
}

fn show_formats(ui: &mut Ui, id: &str, label: &str, enabled: bool) {
    ui.flow(|ui| {
        if ui.segmented("kind", "Contenido", &["Video", "Solo audio"]) == 0 {
            ui.segmented("quality", "Calidad máxima", &QUALITIES.map(|(_, name)| name));
        } else {
            ui.segmented("audio", "Formato del audio", &["Original", "MP3"]);
        }
        ui.button(id, label, "save").main().disabled(!enabled);
    });
    ui.note(match chosen_format(ui) {
        Format::Video { .. } => "Se guarda en MP4 siempre que el sitio lo tenga; si no, en WebM o MKV.",
        Format::Audio => "Se guarda como lo da el sitio, sin convertirlo: M4A si existe, y si no, Opus dentro de un WebM u otro formato.",
        Format::Mp3 => "Se convierte al terminar. Suena algo peor que el original y pesa más, pero funciona en todas partes.",
    });
}

#[derive(Default)]
struct State {
    opener: Opener,
    /// Address that came from another application during a download.
    waiting: Option<String>,
}

pub fn show(ui: &mut Ui) {
    let State { mut opener, mut waiting } = ui.state();
    let env = ui.env.clone();
    let known = session().text.clone();
    ui.default_text("url", &known);
    if let Some(text) = ui.typed("url").map(str::to_owned) {
        if matches!(ui.event_of("url"), Some(Event::Fill(_))) && session().is_busy() {
            waiting = Some(text);
            ui.set_text("url", &known);
        } else {
            session().set_text(&text);
            waiting = None;
        }
    }
    if ui.clicked("use-waiting")
        && !session().is_busy()
        && let Some(text) = waiting.take()
    {
        session().set_text(&text);
        ui.set_text("url", &text);
    }
    let is_pasted = matches!(ui.event_of("url"), Some(Event::Replace(text)) if !js::is_blank(text));
    let can_save = check_can_save(ui, "Aquí no se pueden descargar videos.");
    if !can_save {
        // Not even the search, which can be long and is only for the download.
    } else if is_pasted || ui.clicked("url:enter") || ui.clicked("search") {
        search(&env);
    } else if ui.clicked("cancel") {
        cancel();
    } else if ui.clicked("open-list") {
        open_list(&env);
    } else if ui.clicked("download") {
        download(&env, chosen_format(ui));
    } else if ui.clicked("download-list") {
        download_list(&env, chosen_format(ui));
    }
    opener.update(ui, |at| session().file(at), || session().files());

    let mut session = session();
    let is_busy = session.is_busy();
    ui.query("url", "Enlace del video o de la lista")
        .placeholder("https://www.youtube.com/watch?v=…")
        .disabled(is_busy || !can_save)
        .invalid(session.error.as_ref().is_some_and(|error| error.code == ErrorCode::InvalidUrl));
    ui.flow(|ui| {
        ui.paste_button("url", "Pegar y buscar").disabled(is_busy || !can_save);
        ui.button("search", "Buscar", "search").disabled(is_busy || !can_save || js::is_blank(&session.text));
    });
    if waiting.is_some() {
        ui.note(if is_busy { "Hay otro enlace esperando a que termine este video." } else { "Hay otro enlace esperando." });
        ui.flow(|ui| {
            ui.button("use-waiting", "Usar el otro enlace", "").disabled(is_busy);
        });
    }

    if let Some(info) = &session.info {
        ui.split(|ui| {
            if let Some(image) = &info.thumbnail {
                ui.image("", image.clone()).width(280);
            }
        });
        ui.heading(&info.title);
        ui.note(&describe_info(info));
        if !is_busy {
            show_formats(ui, "download", "Descargar", true);
        }
    }
    if session.around.is_some() && !is_busy {
        ui.note("Este video es parte de una lista.");
        ui.flow(|ui| {
            ui.button("open-list", "Ver la lista completa", "");
        });
    }
    if let Some(list) = &mut session.list {
        list.show(ui, is_busy);
        if !is_busy {
            let label = match list.pending() {
                1 => "Descargar 1 video".into(),
                count => format!("Descargar {count} videos"),
            };
            show_formats(ui, "download-list", &label, list.pending() > 0);
        }
    }

    if is_busy {
        let preparing = Progress::stage(Stage::Preparing);
        let progress = session.progress.as_ref().unwrap_or(&preparing);
        let view = match session.phase {
            Phase::Searching => ProgressView { label: "Buscando".into(), percent: None, detail: String::new() },
            _ => {
                let mut view = describe_progress(progress);
                if progress.stage == Stage::Converting {
                    view.percent = Some((session.converted * 100.0) as u8);
                }
                match &session.list {
                    Some(list) => list.progress(&view),
                    None => view,
                }
            }
        };
        let percent = view.percent.map(|percent| format!(" {percent} %")).unwrap_or_default();
        ui.progress(&format!("{}…{percent}", if session.is_cancelling { "Cancelando" } else { &view.label }), view.percent.map_or(-1.0, |percent| f32::from(percent) / 100.0));
        ui.flow(|ui| {
            ui.button("cancel", "Cancelar", "").disabled(session.is_cancelling);
            if !view.detail.is_empty() {
                ui.note(&view.detail);
            } else if session.phase == Phase::Searching || progress.stage == Stage::Preparing {
                ui.note("La primera vez puede tardar medio minuto o más.");
            }
        });
        ui.refresh_after(Duration::from_millis(200));
    }

    if let Some(error) = &session.error {
        ui.error(&Error::new(error.message), "");
        if let Some(detail) = &error.detail
            && ui.details("detail", "Detalle técnico")
        {
            ui.output("Detalle", detail.as_str()).lines(4);
        }
    }

    let has_new = match &session.list {
        Some(list) => !is_busy && list.show_summary(ui),
        None => {
            if let Some(saved) = &session.saved {
                ui.success(&format!("Guardado en Descargas: {}", saved.name));
            }
            true
        }
    };
    if has_new {
        opener.show_actions(ui, &session.files(), "");
    }
    if let Some(list) = &session.list {
        list.show_rows(ui, is_busy);
    }
    ui.note("Solo videos públicos, sin iniciar sesión. Funciona con YouTube, Instagram, X, Facebook, TikTok, clips de Twitch y otros sitios. Descarga únicamente lo que tengas permiso para guardar.");
    drop(session);
    ui.keep(State { opener, waiting });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::file_panel::tests::{Phone, screen};
    use crate::ui::Driver;

    #[test]
    fn finds_the_address_in_a_text() {
        for (text, url) in [
            ("https://youtu.be/abc?si=1&t=5", "https://youtu.be/abc?si=1&t=5"),
            ("  HTTP://example.com/v \n", "HTTP://example.com/v"),
            ("Mira esto: https://example.com/v.", "https://example.com/v"),
            ("(https://example.com/v)", "https://example.com/v"),
            ("https://a.com/1 https://b.com/2", "https://a.com/1"),
        ] {
            assert_eq!(find_url(text).as_deref(), Some(url), "{text}");
        }
        for text in ["", "video", "example.com/v", "file:///etc/passwd", "javascript:alert(1)", "--exec ls", "https://"] {
            assert_eq!(find_url(text), None, "{text}");
        }
    }

    #[test]
    fn formats_durations_and_sizes() {
        assert_eq!([0.0, 9.6, 65.0, 3725.0, -1.0].map(format_duration), ["0:00", "0:10", "1:05", "1:02:05", "0:00"]);
        assert_eq!([0.0, 999.0, 1500.0, 12_345_678.0, 999_960_000.0, 2e9].map(format_size), ["0 B", "999 B", "2 KB", "12,3 MB", "1 GB", "2 GB"]);
    }

    #[test]
    fn shows_every_known_figure() {
        let progress = Progress { stage: Stage::Video, downloaded: Some(5_000_000), total: Some(20_000_000), speed: Some(1e6), eta: Some(15.0) };
        let detail = "5 MB de 20 MB · 1 MB/s · quedan 0:15".to_owned();
        assert_eq!(describe_progress(&progress), ProgressView { label: "Descargando video".into(), percent: Some(25), detail });
    }

    #[test]
    fn does_not_invent_what_is_unknown() {
        let base = Progress::stage(Stage::Video);
        let view = describe_progress(&Progress { downloaded: Some(5_000_000), ..base.clone() });
        assert_eq!((view.percent, &*view.detail), (None, "5 MB"));
        assert_eq!(describe_progress(&Progress { downloaded: Some(0), total: Some(0), ..base.clone() }).percent, None);
        let merging = ProgressView { label: "Uniendo video y audio".into(), percent: None, detail: String::new() };
        assert_eq!(describe_progress(&Progress::stage(Stage::Merging)), merging);
        // The size can be an estimate.
        assert_eq!(describe_progress(&Progress { downloaded: Some(12), total: Some(10), ..base }).percent, Some(100));
    }

    #[test]
    fn describes_a_video_with_what_the_site_gives() {
        let info = MediaInfo { title: "x".into(), uploader: Some("Blender".into()), duration: Some(635.0), height: Some(2160), site: Some("YouTube".into()), thumbnail: None };
        assert_eq!(describe_info(&info), "Blender · 10:35 · hasta 2160p · YouTube");
        assert_eq!(describe_info(&MediaInfo { uploader: None, duration: None, height: None, ..info }), "YouTube");
    }

    /// The only test that touches the shared session.
    #[test]
    fn explains_what_to_paste() {
        let mut tool = Driver::new(show);
        assert!(tool.view.find("search").unwrap().disabled);
        tool.type_in("url", "sin enlace").click("search");
        assert_eq!(tool.error(), Some("Pega un enlace completo que empiece por http:// o https://."));
        assert!(tool.view.find("url").unwrap().invalid);
        tool.type_in("url", "otro");
        assert_eq!(tool.error(), None);
        drop(tool);
        let mut tool = Driver::new(show);
        assert_eq!(&*tool.view.find("url").unwrap().text, "otro");
        // What another application shares starts nothing.
        tool.send("url", Event::Fill("https://youtu.be/aqz-KE-bpKQ".into()));
        assert_eq!(&*session().text, "https://youtu.be/aqz-KE-bpKQ");
        assert!(!session().is_busy() && !tool.view.find("search").unwrap().disabled);

        // The user chooses in a list.
        let entries = ["Uno", "Dos"].map(|title| media::Entry { title: title.into(), url: "https://youtu.be/x".into(), duration: Some(65.0) });
        session().list = Some(media::List { title: "Mis videos".into(), entries: entries.into(), is_cut: false }.into());
        tool.send("", Event::Tick);
        assert_eq!(tool.view.find("download-list").unwrap().label, "Descargar 2 videos");
        tool.press("video:0");
        assert_eq!(tool.view.find("download-list").unwrap().label, "Descargar 1 video");
        tool.click("none");
        assert!(tool.view.find("download-list").unwrap().disabled);
        tool.click("all").choose("kind", 1).choose("audio", 1);
        assert!(!tool.view.find("download-list").unwrap().disabled);
        assert_eq!(tool.view.find("videos").unwrap().rows.len(), 2);
        tool.type_in("url", "otra cosa");
        assert!(tool.view.find("videos").is_none());

        // Before Android 10, it says so at first and looks for nothing.
        let mut tool = Driver::with(Arc::new(Phone { can_save: true }), show);
        assert!(!screen(&tool).contains("Android 10") && !tool.view.find("search").unwrap().disabled);
        tool = Driver::with(Arc::new(Phone { can_save: false }), show);
        assert!(screen(&tool).contains("Android 10") && tool.view.find("url").unwrap().disabled);
        assert!(tool.view.find("search").unwrap().disabled);
        tool.send("url", Event::Replace("sin enlace".into())).click("search");
        assert!(tool.error().is_none() && !session().is_busy());
    }
}
