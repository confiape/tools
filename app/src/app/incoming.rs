//! Content that comes from outside: what other applications share, and the
//! clipboard. It never closes the open tool without a way back.

use std::hash::{BuildHasher, RandomState};

use slint::{ModelRc, VecModel};
use tools_core::detect::{self, Content, Fit};
use tools_core::registry::find;
use tools_core::ui::Picked;

use super::{App, Overlay, with};
use crate::host::{Host, STACK};
use crate::ui::{Shell, ToolLink};

/// What another application gave.
#[derive(Default)]
pub struct Shared {
    pub text: Option<String>,
    pub files: Vec<Picked>,
    /// The text of the file, when it is only one and has text.
    pub content: Option<String>,
    /// Why there is nothing, for the user.
    pub problem: Option<String>,
}

/// Content that waits for the user to choose a tool.
pub struct Choice {
    shared: Shared,
    fits: Vec<Fit>,
}

/// Previous tool with its work, for when the user goes back.
pub struct Kept {
    /// Pages in the history when it was open.
    pub depth: usize,
    pub host: Option<Host>,
    pub generation: u32,
    pub view: tools_core::ui::View,
}

/// Each one keeps its memory.
const MAX_KEPT: usize = 3;

/// The clipboard, as far as it is remembered: never its content.
#[derive(Default)]
pub struct Offer {
    fit: Option<Fit>,
    /// Of the content in the offer, and of the one that must not be offered again.
    mark: Option<u64>,
    dismissed: Option<u64>,
    /// Different in each run, so the marks say nothing outside.
    marks: RandomState,
    /// Only the last look counts.
    #[cfg(not(target_os = "android"))]
    look: u32,
}

/// For what reads texts of others, whose parsers are recursive. Only the part
/// that is used takes memory.
pub fn in_big_thread(work: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new().name("detect".into()).stack_size(STACK).spawn(work) {
        eprintln!("tools-slint: {error}");
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn detect_shared(shared: &Shared) -> Vec<Fit> {
    if shared.files.is_empty() {
        return shared.text.as_deref().map(detect::shared_text).unwrap_or_default();
    }
    let names: Vec<&str> = shared.files.iter().map(|file| file.name.as_str()).collect();
    detect::shared_files(&names, shared.content.as_deref())
}

impl App {
    /// Opens what is shared, or asks with which tool.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn receive(&self, shared: Shared) {
        in_big_thread(move || {
            let fits = detect_shared(&shared);
            let _ = slint::invoke_from_event_loop(move || with(|app| app.offer_tools(shared, fits, false)));
        });
    }

    fn offer_tools(&mut self, shared: Shared, mut fits: Vec<Fit>, is_unclear: bool) {
        if fits.len() == 1 {
            return self.open_with(&fits.remove(0), shared);
        }
        self.close_overlay();
        let title = match (&shared.files[..], fits.first()) {
            (_, None) => "No se pudo abrir lo que compartiste".to_owned(),
            ([file], _) => format!("Abrir «{}» con", file.name),
            ([], Some(fit)) if is_unclear => format!("Copiaste {}. Abrir con", fit.what),
            ([], Some(fit)) => format!("Abrir {} con", fit.what),
            (files, _) => format!("Abrir {} archivos con", files.len()),
        };
        let links = fits.iter().filter_map(|fit| find(fit.tool)).map(|tool| ToolLink { id: tool.id.into(), name: tool.name.into(), description: tool.description.into() });
        let shell = self.shell();
        shell.set_choices(ModelRc::new(VecModel::from(links.collect::<Vec<_>>())));
        shell.set_choices_title(title.into());
        shell.set_choices_note(if fits.is_empty() { shared.problem.clone().unwrap_or_else(|| "No tenía contenido.".into()) } else { String::new() }.into());
        shell.set_choice(0);
        shell.set_chooser(true);
        self.overlay = Some(Overlay::Chooser);
        self.choice = Some(Choice { shared, fits });
    }

    pub fn choose(&mut self, at: usize) {
        let Some(Choice { shared, fits }) = self.choice.take() else { return };
        self.close_overlay();
        if let Some(fit) = fits.get(at) {
            self.open_with(fit, shared);
        }
    }

    fn open_with(&mut self, fit: &Fit, shared: Shared) {
        let content = if fit.takes_files { Content::Files(shared.files) } else { Content::Text(shared.content.or(shared.text).unwrap_or_default()) };
        self.open_beside(fit.tool);
        for (id, event) in fit.events(content) {
            self.send(&id, event);
        }
    }

    /// Opens a page and keeps the tool that was open, so going back finds it as it was.
    pub fn open_beside(&mut self, page: &str) {
        self.close_overlay();
        if let Some(host) = self.tool.take() {
            self.kept.push(Kept { depth: self.history.len(), host: Some(host), generation: self.generation, view: self.screen.view.clone() });
            if self.kept.len() > MAX_KEPT {
                self.kept.remove(0);
            }
        }
        // From a page without a tool there is nothing to keep, nor from the same one.
        self.history.push(page.to_owned());
        self.show_page();
    }

    /// The tool that was kept for this page, after going back.
    pub fn take_kept(&mut self) -> Option<Kept> {
        self.kept.retain(|kept| kept.depth <= self.history.len());
        (self.kept.last()?.depth == self.history.len()).then(|| self.kept.pop()).flatten()
    }

    // The clipboard.

    fn mark(&self, text: &str) -> u64 {
        // Only its start is looked at sometimes.
        let start: String = text.chars().take(2000).collect();
        self.offer.marks.hash_one(start)
    }

    /// What the application copies is not offered to it again.
    pub fn copied(&mut self, text: &str) {
        self.offer.dismissed = Some(self.mark(text));
    }

    pub fn hide_offer(&mut self) {
        self.offer.fit = None;
        self.shell().set_offer(Default::default());
    }

    pub fn dismiss_offer(&mut self) {
        self.offer.dismissed = self.offer.mark;
        self.hide_offer();
        self.keep_focus();
    }

    /// Looks at the clipboard once, if the start page is in front of the user.
    #[cfg(not(target_os = "android"))]
    pub fn look_at_clipboard(&mut self) {
        if !self.page().is_empty() || !self.desktop.is_focused || self.desktop.is_hidden || self.services.settings.get("clipboard").as_deref() == Some("off") {
            return;
        }
        self.offer.look = self.offer.look.wrapping_add(1);
        let look = self.offer.look;
        crate::platform::peek_clipboard(detect::LIMIT, move |text| {
            let fit = text.as_deref().and_then(|text| detect::text(text).into_iter().next());
            let _ = slint::invoke_from_event_loop(move || {
                with(|app| {
                    if look == app.offer.look && app.page().is_empty() {
                        app.show_offer(fit, text.as_deref().unwrap_or_default());
                    }
                });
            });
        });
    }

    #[cfg(not(target_os = "android"))]
    fn show_offer(&mut self, fit: Option<Fit>, text: &str) {
        let mark = self.mark(text);
        let tool = fit.as_ref().filter(|_| self.offer.dismissed != Some(mark)).and_then(|fit| find(fit.tool));
        let (Some(fit), Some(tool)) = (fit, tool) else { return self.hide_offer() };
        self.shell().set_offer(format!("Copiaste {}", fit.what).into());
        self.shell().set_offer_tool(tool.name.into());
        self.offer.mark = Some(mark);
        self.offer.fit = Some(fit);
    }

    /// Reads the clipboard because the user asked: with the offered tool, or with the ones that fit.
    pub fn paste_and_detect(&mut self) {
        let wanted = self.offer.fit.take().map(|fit| fit.tool);
        self.hide_offer();
        let text = self.clipboard_text();
        if text.is_empty() {
            return self.report("detect", Err("Portapapeles sin texto o sin permiso"));
        }
        self.copied(&text);
        in_big_thread(move || {
            let mut fits = detect::text(&text);
            let is_unclear = fits.is_empty();
            if is_unclear {
                fits = detect::shared_text(&text);
            } else if let Some(at) = fits.iter().position(|fit| Some(fit.tool) == wanted) {
                fits = vec![fits.swap_remove(at)];
            }
            let shared = Shared { text: Some(text), ..Shared::default() };
            let _ = slint::invoke_from_event_loop(move || with(|app| app.offer_tools(shared, fits, is_unclear)));
        });
    }
}

pub fn connect(shell: &Shell) {
    shell.on_choose(|at| with(|app| app.choose(at as usize)));
    shell.on_paste_and_detect(|| with(App::paste_and_detect));
    shell.on_dismiss_offer(|| with(App::dismiss_offer));
}
