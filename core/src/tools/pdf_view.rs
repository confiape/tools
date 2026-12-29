//! Shows a PDF, one page at a time.

use std::time::Duration;

use crate::error::Error;
use crate::files::pdf::{Shown, Task};
use crate::files::work::{Source, Work};
use crate::files::{Found, Task as Any};
use crate::tools::file_panel::{Accepts, Files, PDF, number};
use crate::ui::{Event, Ui};

const ONE: Accepts = Accepts { label: "Elige un PDF", extensions: PDF, several: false, folders: false };
/// Percentages of the width of the frame.
const ZOOMS: [u32; 9] = [50, 75, 100, 125, 150, 200, 250, 300, 400];
const FIT: usize = 2;
const REFRESH: Duration = Duration::from_millis(30);

/// A page with a width in pixels.
type Wanted = (usize, u32);

/// The pages of a PDF, which can be one that another tool made.
pub struct Viewer {
    /// Known after the first page.
    pages: Option<usize>,
    page: usize,
    zoom: usize,
    /// Pixels of the frame. Nothing is drawn before the screen tells it.
    width: Option<u32>,
    /// Stays on the screen until the one that is wanted is ready.
    shown: Option<(Wanted, Shown)>,
    /// The page that probably comes next, or why it cannot be drawn.
    next: Option<(Wanted, Result<Shown, String>)>,
    failed: Option<(Wanted, String)>,
    work: Option<Work>,
    working_on: Wanted,
    /// Changes with each page, which starts at its top.
    turns: u32,
}

impl Default for Viewer {
    fn default() -> Self {
        Self { pages: None, page: 0, zoom: FIT, width: None, shown: None, next: None, failed: None, work: None, working_on: (0, 0), turns: 0 }
    }
}

impl Viewer {
    fn wanted(&self) -> Option<Wanted> {
        Some((self.page, (u64::from(self.width?) * u64::from(ZOOMS[self.zoom]) / 100) as u32))
    }

    /// Starts again with another file. The frame is the same.
    pub fn restart(&mut self, ui: &mut Ui) {
        *self = Self { width: self.width, turns: self.turns + 1, ..Self::default() };
        ui.set_text("page", "1");
    }

    fn go(&mut self, ui: &mut Ui, page: usize) {
        self.page = page;
        ui.set_text("page", &(page + 1).to_string());
    }

    fn apply(&mut self, ui: &mut Ui) {
        if let Some(&Event::Width(width)) = ui.event_of("view") {
            self.width = Some(width.max(1));
        }
        if let Some(pages) = self.pages {
            let clicked = |id: &str| ui.clicked(id) || ui.clicked(&format!("{id}:below"));
            if clicked("previous") && self.page > 0 {
                self.go(ui, self.page - 1);
            } else if clicked("next") && self.page + 1 < pages {
                self.go(ui, self.page + 1);
            } else if ui.typed("page").is_some()
                && let Ok(page) = number(ui, "page", "Página", 1, pages as u64)
            {
                self.page = page as usize - 1;
            }
        }
        if ui.clicked("zoom-out") {
            self.zoom = self.zoom.saturating_sub(1);
        } else if ui.clicked("zoom-in") {
            self.zoom = (self.zoom + 1).min(ZOOMS.len() - 1);
        } else if ui.clicked("fit") {
            self.zoom = FIT;
        }
    }

    /// Keeps what ended, and starts what is missing: first the page that is wanted, and then the one after it.
    fn draw(&mut self, ui: &mut Ui, file: Option<&Source>) {
        if let Some(result) = Work::take_result(&mut self.work) {
            let result = result.and_then(|outcome| outcome.items.into_iter().next().unwrap_or_else(|| Err("No se pudo dibujar la página".into())));
            let result = match result {
                Ok(Found::Page(shown)) => Ok(shown),
                Ok(_) => unreachable!("the task only gives pages"),
                Err(error) => Err(error),
            };
            self.next = Some((self.working_on, result));
        }
        let (Some(wanted), Some(file)) = (self.wanted(), file.cloned()) else {
            self.work = None;
            return;
        };
        if let Some((_, result)) = self.next.take_if(|(ready, _)| *ready == wanted) {
            match result {
                Ok(shown) => {
                    self.pages = Some(shown.pages);
                    if self.shown.as_ref().is_none_or(|((page, _), _)| *page != wanted.0) {
                        self.turns += 1;
                    }
                    // Going back, the one before is the next one.
                    self.next = self.shown.replace((wanted, shown)).filter(|(old, _)| *old == (wanted.0 + 1, wanted.1)).map(|(old, shown)| (old, Ok(shown)));
                    self.failed = None;
                }
                Err(error) => {
                    self.shown = None;
                    self.failed = Some((wanted, error));
                }
            }
        }
        let has_ended = self.is_ready(wanted) || self.has_failed(wanted);
        let following = (wanted.0 + 1, wanted.1);
        let missing = if !has_ended {
            Some(wanted)
        } else if self.pages.is_some_and(|pages| following.0 < pages) && self.next.as_ref().is_none_or(|(ready, _)| *ready != following) {
            Some(following)
        } else {
            None
        };
        match missing {
            Some(missing) if self.work.is_none() || self.working_on != missing => {
                // Dropping the one before stops it, so a late page never replaces a newer one.
                self.work = Some(Work::start(&ui.env, Any::Pdf(Task::Show { page: missing.0, width: missing.1 }), vec![file], None));
                self.working_on = missing;
            }
            Some(_) => {}
            None => self.work = None,
        }
        if self.work.is_some() {
            ui.refresh_after(REFRESH);
        }
    }

    fn is_ready(&self, wanted: Wanted) -> bool {
        self.shown.as_ref().is_some_and(|(shown, _)| *shown == wanted)
    }

    fn has_failed(&self, wanted: Wanted) -> bool {
        self.failed.as_ref().is_some_and(|(failed, _)| *failed == wanted)
    }

    fn show_controls(&self, ui: &mut Ui, pages: usize) {
        let is_valid = number(ui, "page", "Página", 1, pages as u64);
        ui.flow(|ui| {
            ui.button("previous", "Anterior", "").disabled(self.page == 0);
            ui.input("page", "Página", 64).invalid(is_valid.is_err());
            ui.status(&format!("de {pages}"));
            ui.button("next", "Siguiente", "").disabled(self.page + 1 >= pages);
            ui.button("zoom-out", "Alejar", "").disabled(self.zoom == 0);
            ui.status(&format!("{} %", ZOOMS[self.zoom]));
            ui.button("zoom-in", "Acercar", "").disabled(self.zoom + 1 == ZOOMS.len());
            ui.button("fit", "Ajustar al ancho", "").disabled(self.zoom == FIT);
        });
        if let Err(error) = is_valid {
            ui.note(&error.message);
        }
    }

    /// Applies the last event and shows the controls and the page. Without a file, only forgets the work.
    pub fn show(&mut self, ui: &mut Ui, file: Option<&Source>) {
        self.apply(ui);
        self.draw(ui, file);
        if file.is_none() {
            return;
        }
        if let Some(pages) = self.pages {
            self.show_controls(ui, pages);
        }
        if let Some((_, error)) = &self.failed
            && self.shown.is_none()
        {
            ui.error(&Error::new(error.clone()), "");
        }
        // Without any page there is nothing to go back to.
        if self.failed.is_none() || self.pages.is_some() {
            let is_other = self.shown.as_ref().is_none_or(|((page, _), _)| *page != self.page);
            let is_waiting = is_other && self.wanted().is_none_or(|wanted| !self.has_failed(wanted));
            let label = match (&self.shown, self.pages) {
                (Some(((page, _), _)), Some(pages)) => format!("Página {} de {pages}", page + 1),
                _ => "Página".into(),
            };
            let png = self.shown.as_ref().map(|(_, shown)| shown.png.clone());
            let zoom = ZOOMS[self.zoom] as f32 / 100.0;
            ui.page("view", &label, png, zoom, self.turns).message = if is_waiting { "Dibujando la página…".into() } else { String::new() };
            // There the page has no frame of its own, so the other buttons are out of sight at its end.
            if cfg!(target_os = "android")
                && let Some(pages) = self.pages
            {
                ui.flow(|ui| {
                    ui.button("previous:below", "Página anterior", "").disabled(self.page == 0);
                    ui.button("next:below", "Página siguiente", "").disabled(self.page + 1 >= pages);
                });
            }
        }
    }
}

#[derive(Default)]
struct State {
    files: Files,
    viewer: Viewer,
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    if state.files.update(ui, ONE) {
        state.viewer.restart(ui);
    }
    state.files.show(ui, ONE, false, &|_| None);
    state.viewer.show(ui, state.files.list.first());
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::files::pdf::tests::sample_pdf;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::Driver;

    /// Width and height of the page on the screen.
    fn size(tool: &Driver) -> (u32, u32) {
        let png = tool.view.find("view").unwrap().file.as_ref().unwrap().content.bytes();
        let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        (side(16), side(20))
    }

    fn label(tool: &Driver) -> &str {
        &tool.view.find("view").unwrap().label
    }

    fn open(scratch: &Scratch, pages: usize) -> Driver {
        let path = scratch.file("a.pdf", sample_pdf(pages));
        let mut tool = Driver::new(show);
        tool.send("files", pick(&[&path]));
        assert!(tool.view.refresh.is_none() && tool.view.find("next").is_none(), "it waits for the width");
        tool.send("view", Event::Width(200));
        settle(&mut tool);
        tool
    }

    #[test]
    fn turns_the_pages() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, 3);
        // Page N of the sample is N × 100 wide and 50 high.
        assert_eq!((label(&tool), size(&tool)), ("Página 1 de 3", (200, 100)));
        assert!(tool.view.find("previous").unwrap().disabled);
        let start = tool.view.find("view").unwrap().revision;
        // It was ready before asking for it.
        tool.click("next");
        assert_eq!((label(&tool), size(&tool)), ("Página 2 de 3", (200, 50)));
        assert_eq!((&*tool.view.find("page").unwrap().text, tool.view.find("view").unwrap().revision), ("2", start + 1));
        tool.type_in("page", "3");
        settle(&mut tool);
        assert_eq!((label(&tool), size(&tool)), ("Página 3 de 3", (200, 33)));
        assert!(tool.view.find("next").unwrap().disabled);
        // The keyboard can ask for it anyway.
        tool.press("next");
        assert_eq!(label(&tool), "Página 3 de 3");
        for wrong in ["", "0", "4", "x"] {
            tool.type_in("page", wrong);
            assert!(tool.view.find("page").unwrap().invalid && label(&tool) == "Página 3 de 3");
        }
        assert_eq!(list(&scratch.0), ["a.pdf"]);
    }

    #[test]
    fn changes_the_size() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, 2);
        let start = tool.view.find("view").unwrap().revision;
        tool.click("zoom-in").click("zoom-in");
        // The old one stays, bigger, until the new one is ready.
        assert_eq!((size(&tool), tool.view.find("view").unwrap().zoom), ((200, 100), 1.5));
        assert!(tool.view.find("view").unwrap().message.is_empty());
        settle(&mut tool);
        assert_eq!((size(&tool), tool.view.find("view").unwrap().revision), ((300, 150), start));
        tool.click("fit");
        settle(&mut tool);
        assert!(size(&tool) == (200, 100) && tool.view.find("fit").unwrap().disabled);
        for _ in 0..20 {
            tool.press("zoom-out");
        }
        tool.send("view", Event::Width(400));
        settle(&mut tool);
        assert_eq!(size(&tool), (200, 100));
    }

    #[test]
    fn shows_the_last_page_asked_for() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, 30);
        for _ in 0..20 {
            tool.press("next");
        }
        tool.press("previous");
        settle(&mut tool);
        assert_eq!((label(&tool), size(&tool)), ("Página 20 de 30", (200, 5)));
        // Another file starts again, with the width that is known.
        let other = scratch.file("b.pdf", sample_pdf(1));
        tool.send("files", pick(&[&other]));
        assert!(tool.view.find("view").unwrap().file.is_none());
        settle(&mut tool);
        assert_eq!((label(&tool), &*tool.view.find("page").unwrap().text), ("Página 1 de 1", "1"));
        tool.click("remove:0");
        assert!(tool.view.find("view").is_none() && tool.view.refresh.is_none());
    }

    #[test]
    fn tells_what_cannot_be_shown() {
        let scratch = Scratch::new();
        let bad = scratch.file("malo.pdf", "%PDF-1.4\nbasura");
        let mut tool = Driver::new(show);
        tool.send("files", pick(&[&bad])).send("view", Event::Width(200));
        settle(&mut tool);
        assert_eq!(tool.error(), Some("«malo.pdf» está dañado: no se puede leer"));
        assert!(tool.view.find("view").is_none());

        // Only one page is wrong: the others can be seen.
        let mut tool = open(&scratch, 4);
        scratch.file("a.pdf", sample_pdf(2));
        tool.type_in("page", "4");
        settle(&mut tool);
        assert_eq!(tool.error(), Some("El PDF cambió: vuelve a elegirlo"));
        assert!(tool.view.find("view").unwrap().file.is_none());
        tool.type_in("page", "2");
        settle(&mut tool);
        assert_eq!((tool.error(), size(&tool)), (None, (200, 50)));
    }
}
