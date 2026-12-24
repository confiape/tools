//! The videos of a playlist: which ones to download, and how each one went.

use std::time::Duration;

use super::video_download::{ProgressView, format_duration};
use super::saved::openable;
use crate::env::SavedFile;
use crate::error::Error;
use crate::media::{Entry, ErrorCode, Job, MediaError};
use crate::ui::{Cell, Row, Tone, Ui};

/// Between two videos, to be gentle with the site.
const PAUSE: Duration = Duration::from_secs(1);
/// In a row. Then the site or the connection does not work, and going on is of no use.
const MAX_FAILURES: usize = 3;

#[derive(Debug, Clone, PartialEq)]
enum State {
    Pending,
    Now,
    Saved(SavedFile),
    Failed(MediaError),
}

#[derive(Debug, Clone)]
struct Item {
    entry: Entry,
    is_chosen: bool,
    state: State,
}

#[derive(Debug, Clone)]
pub struct List {
    pub title: String,
    is_cut: bool,
    items: Vec<Item>,
    /// Videos of the current run, and how many of them ended.
    total: usize,
    done: usize,
    /// Why it ended before its time.
    stopped: Option<&'static str>,
}

impl From<crate::media::List> for List {
    fn from(list: crate::media::List) -> Self {
        let items = list.entries.into_iter().map(|entry| Item { entry, is_chosen: true, state: State::Pending });
        Self { title: list.title, is_cut: list.is_cut, items: items.collect(), total: 0, done: 0, stopped: None }
    }
}

fn videos(count: usize) -> String {
    if count == 1 { "1 video".into() } else { format!("{count} videos") }
}

impl List {
    fn count(&self, matches: impl Fn(&Item) -> bool) -> usize {
        self.items.iter().filter(|item| matches(item)).count()
    }

    fn is_pending(item: &Item) -> bool {
        item.is_chosen && !matches!(item.state, State::Saved(_))
    }

    /// How many a download would take.
    pub fn pending(&self) -> usize {
        self.count(Self::is_pending)
    }

    pub fn start(&mut self) {
        self.total = self.pending();
        self.done = 0;
        self.stopped = None;
        for item in &mut self.items {
            if Self::is_pending(item) {
                item.state = State::Pending;
            }
        }
    }

    fn next(&mut self) -> Option<(usize, String)> {
        let at = self.items.iter().position(|item| item.is_chosen && item.state == State::Pending)?;
        self.items[at].state = State::Now;
        Some((at, self.items[at].entry.url.clone()))
    }

    /// Leaves as pending what was cancelled halfway.
    pub fn finish(&mut self) {
        for item in &mut self.items {
            if item.state == State::Now {
                item.state = State::Pending;
            }
        }
        self.total = 0;
    }

    /// "Descargando 2 de 10", with what the current one says.
    pub fn progress(&self, current: &ProgressView) -> ProgressView {
        let title = self.items.iter().find(|item| item.state == State::Now).map_or("", |item| &item.entry.title);
        let part = (self.done as f64 + f64::from(current.percent.unwrap_or(0)) / 100.0) / self.total.max(1) as f64;
        let mut detail = vec![title, &*current.label, &current.detail];
        detail.retain(|part| !part.is_empty());
        ProgressView { label: format!("Descargando {} de {}", (self.done + 1).min(self.total), self.total).into(), percent: Some((part * 100.0) as u8), detail: detail.join(" · ") }
    }

    /// Applies the clicks and shows the videos.
    pub fn show(&mut self, ui: &mut Ui, is_busy: bool) {
        if !is_busy {
            if let Some(item) = ui.clicked_with("video:").and_then(|at| at.parse::<usize>().ok()).and_then(|at| self.items.get_mut(at)) {
                item.is_chosen = !item.is_chosen;
            }
            for (id, value) in [("all", true), ("none", false)] {
                if ui.clicked(id) {
                    self.items.iter_mut().for_each(|item| item.is_chosen = value);
                }
            }
        }
        ui.heading(&self.title);
        let known: f64 = self.items.iter().filter_map(|item| item.entry.duration).sum();
        let length = if known > 0.0 { format!(" · {}", format_duration(known)) } else { String::new() };
        ui.note(&format!("{}{length} · {} para descargar", videos(self.items.len()), self.pending()));
        if self.is_cut {
            ui.note(&format!("Solo se muestran los primeros {}.", self.items.len()));
        }
    }

    pub fn show_rows(&self, ui: &mut Ui, is_busy: bool) {
        ui.flow(|ui| {
            ui.button("all", "Marcar todos", "check").disabled(is_busy || self.items.iter().all(|item| item.is_chosen));
            ui.button("none", "Desmarcar todos", "close").disabled(is_busy || !self.items.iter().any(|item| item.is_chosen));
        });
        let rows = self.items.iter().enumerate().map(|(at, item)| {
            let mut title = Cell::new(format!("{}. {}", at + 1, item.entry.title));
            title = match &item.state {
                State::Pending => title,
                State::Now => title.note("Descargando").tone(Tone::Accent),
                State::Saved(_) => title.note("Descargado, púlsalo para abrirlo").tone(Tone::Muted),
                State::Failed(error) => title.note(error.message).tone(Tone::Danger),
            };
            let check = if is_busy { Cell::default() } else { Cell::check(format!("video:{at}"), item.entry.title.clone(), item.is_chosen) };
            let row = Row::from(vec![check, title, Cell::new(item.entry.duration.map(format_duration).unwrap_or_default()).tone(Tone::Muted)]);
            if let State::Saved(file) = &item.state { openable(row, file, at) } else { row }
        });
        ui.table("videos", &["", "Video", "Duración"], &[0.0, 1.0, 80.0], rows.collect());
    }

    /// The file of a video, if it was downloaded.
    pub fn file(&self, at: usize) -> Option<&SavedFile> {
        self.items.get(at).and_then(|item| if let State::Saved(file) = &item.state { Some(file) } else { None })
    }

    pub fn files(&self) -> Vec<SavedFile> {
        (0..self.items.len()).filter_map(|at| self.file(at)).cloned().collect()
    }

    /// What the last download left.
    pub fn show_summary(&self, ui: &mut Ui) -> bool {
        let (saved, failed) = (self.count(|item| matches!(item.state, State::Saved(_))), self.count(|item| matches!(item.state, State::Failed(_))));
        if let Some(reason) = self.stopped {
            ui.error(&Error::new(format!("La descarga de la lista se detuvo. {reason}")), "");
        }
        if failed > 0 {
            ui.warnings(vec![format!("{} no se {} descargar. La lista dice por qué.", videos(failed), if failed == 1 { "pudo" } else { "pudieron" })]);
        }
        if saved > 0 {
            ui.success(&format!("{} en la carpeta «{}» de Descargas", if saved == 1 { "1 video guardado".into() } else { format!("{saved} videos guardados") }, folder(&self.title)));
        }
        saved > 0
    }
}

/// Folder in Downloads for the videos of a list.
pub fn folder(title: &str) -> String {
    crate::files::names::received(if title.trim().is_empty() { "Lista" } else { title })
}

/// Gives access to a list that is shared with the screen.
pub type Share<'a> = dyn Fn(&mut dyn FnMut(&mut List)) + 'a;

/// Downloads one after another. Those that fail are skipped.
pub fn run(job: &Job, list: &Share, download: &dyn Fn(&str) -> Result<SavedFile, MediaError>) -> Result<(), MediaError> {
    let mut failures = 0;
    loop {
        let mut next = None;
        list(&mut |list| next = list.next());
        let Some((at, url)) = next else { return Ok(()) };
        let result = download(&url);
        job.check()?;
        let stop = match &result {
            Ok(_) => {
                failures = 0;
                None
            }
            Err(error) => {
                failures += 1;
                let is_general = matches!(error.code, ErrorCode::BotCheck | ErrorCode::RateLimited | ErrorCode::DiskFull | ErrorCode::CannotSave);
                (is_general || failures == MAX_FAILURES).then_some(error.message)
            }
        };
        let mut is_last = true;
        list(&mut |list| {
            list.items[at].state = match &result {
                Ok(file) => State::Saved(file.clone()),
                Err(error) => State::Failed(error.clone()),
            };
            list.done += 1;
            is_last = list.done >= list.total;
            list.stopped = stop.filter(|_| !is_last);
        });
        if stop.is_some() || is_last {
            return Ok(());
        }
        let start = std::time::Instant::now();
        while start.elapsed() < PAUSE && !cfg!(test) {
            job.check()?;
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn sample(count: usize) -> List {
        let entry = |at: usize| Entry { title: format!("Video {at}"), url: at.to_string(), duration: Some(60.0) };
        crate::media::List { title: "Mi: lista".into(), entries: (0..count).map(entry).collect(), is_cut: false }.into()
    }

    /// Runs with these failures and gives the addresses that were asked for.
    fn go(list: &RefCell<List>, job: &Job, fail: impl Fn(&str) -> Option<ErrorCode>) -> (Vec<String>, Result<(), MediaError>) {
        let asked = RefCell::new(Vec::new());
        list.borrow_mut().start();
        let result = run(job, &|change| change(&mut list.borrow_mut()), &|url| {
            asked.borrow_mut().push(url.to_owned());
            fail(url).map_or(Ok(SavedFile::default()), |code| Err(MediaError::new(code)))
        });
        list.borrow_mut().finish();
        (asked.into_inner(), result)
    }

    #[test]
    fn downloads_the_chosen_ones_and_skips_those_that_fail() {
        let list = RefCell::new(sample(5));
        list.borrow_mut().items[1].is_chosen = false;
        let (asked, result) = go(&list, &Job::default(), |url| (url == "2").then_some(ErrorCode::Private));
        assert_eq!((asked.join(" ").as_str(), result), ("0 2 3 4", Ok(())));
        assert_eq!(list.borrow().pending(), 1);
        // Again: only what is missing.
        let (asked, _) = go(&list, &Job::default(), |_| None);
        assert_eq!((asked, list.borrow().pending()), (vec!["2".to_owned()], 0));
    }

    #[test]
    fn stops_when_going_on_is_of_no_use() {
        let list = RefCell::new(sample(9));
        assert_eq!(go(&list, &Job::default(), |url| (url == "1").then_some(ErrorCode::RateLimited)).0, ["0", "1"]);
        assert!(list.borrow().stopped.is_some());
        let list = RefCell::new(sample(9));
        assert_eq!(go(&list, &Job::default(), |url| (url != "1").then_some(ErrorCode::Network)).0.len(), 5);
        // The last one leaves nothing to stop.
        let list = RefCell::new(sample(1));
        go(&list, &Job::default(), |_| Some(ErrorCode::RateLimited)).1.unwrap();
        assert!(list.borrow().stopped.is_none());
    }

    #[test]
    fn cancelling_keeps_the_finished_ones() {
        let (list, job) = (RefCell::new(sample(4)), Job::default());
        let (asked, result) = go(&list, &job, |url| {
            if url == "1" {
                job.cancel();
            }
            None
        });
        assert_eq!((asked.len(), result.unwrap_err().code), (2, ErrorCode::Cancelled));
        assert_eq!(list.borrow().pending(), 3);
    }

    #[test]
    fn tells_the_progress_of_all() {
        let mut list = sample(4);
        list.start();
        list.next();
        list.done = 1;
        let view = list.progress(&ProgressView { label: "Descargando audio".into(), percent: Some(50), detail: "1 MB".into() });
        assert_eq!((&*view.label, view.percent, &*view.detail), ("Descargando 2 de 4", Some(37), "Video 0 · Descargando audio · 1 MB"));
        assert_eq!(folder("Mi: lista"), "Mi_ lista");
        assert_eq!(folder("../.."), "_.._");
    }
}
