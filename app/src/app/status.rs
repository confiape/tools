//! The state of the computer, which the small window and the panel show. It is measured once for both.

use std::rc::Rc;
use std::time::{Duration, Instant};

use i_slint_core::platform::Clipboard;
use i_slint_core::window::WindowInner;
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tools_core::env::Env;
use tools_core::status::{Hidden, Line, Measure, Monitor, Part};

use super::{App, with};
use crate::platform;
use crate::ui::{Mini, MiniLine, MiniPart};

const REFRESH: Duration = Duration::from_secs(2);
/// While an answer is about to come.
const SOON: Duration = Duration::from_millis(300);

/// Only while something shows it.
pub struct Status {
    monitor: Monitor,
    hidden: Hidden,
    lines: Vec<Line>,
    start: Instant,
    refresh: Timer,
    feedback: Timer,
}

pub fn parts(hidden: &Hidden) -> ModelRc<MiniPart> {
    let parts: Vec<_> = Part::ALL.iter().map(|&(part, _, name)| MiniPart { name: name.into(), shown: !hidden.has(part) }).collect();
    Rc::new(VecModel::from(parts)).into()
}

impl App {
    pub(super) fn hidden_parts(&self) -> Hidden {
        Hidden::parse(&self.services.setting("mini-hidden").unwrap_or_default())
    }

    /// What both windows have.
    pub(super) fn connect_status(&self, mini: &Mini) {
        mini.set_name(platform::device_name().into());
        mini.set_lines(self.desktop.status_lines.clone().into());
        mini.set_covered(self.is_on("mini-covered"));
        mini.on_cover(|on| with(|app| app.cover(on)));
        mini.on_copy(|line| with(|app| app.copy_line(line as usize)));
        mini.on_measure(|| with(App::measure_speed));
    }

    fn each_mini(&self, action: impl Fn(Mini)) {
        action(Mini::get(&self.window));
        if let Some(small) = &self.desktop.mini {
            action(Mini::get(&small.window));
        }
    }

    pub(super) fn has_panel_status(&self) -> bool {
        self.services.setting("panel-status").as_deref() != Some("off")
    }

    /// Starts or stops measuring, after something that shows it comes or goes.
    pub(super) fn follow_status(&mut self) {
        let is_in_panel = self.desktop.panel.is_on && !self.desktop.is_hidden && self.has_panel_status();
        if self.desktop.mini.is_none() && !is_in_panel {
            // It closes its connections too.
            self.desktop.status = None;
        } else if self.desktop.status.is_none() {
            self.desktop.status = Some(Status {
                monitor: Monitor::default(),
                hidden: self.hidden_parts(),
                lines: Vec::new(),
                start: Instant::now(),
                refresh: Timer::default(),
                feedback: Timer::default(),
            });
            self.each_mini(|mini| mini.set_copied(-1));
            self.tick_status();
        }
    }

    /// What can happen from the small window itself has to wait until it is done.
    fn tick_status(&mut self) {
        self.look_at_mini();
        let Some(status) = &mut self.desktop.status else { return };
        status.monitor.tick(status.start.elapsed(), &status.hidden);
        self.write_status();
        self.refresh_status();
    }

    fn refresh_status(&self) {
        let Some(status) = &self.desktop.status else { return };
        let time = if status.monitor.is_asking() { SOON } else { REFRESH };
        status.refresh.start(TimerMode::SingleShot, time, || with(App::tick_status));
    }

    /// Changes only what is different, so that only that is drawn.
    fn write_status(&mut self) {
        let covered = self.is_on("mini-covered");
        let Some(status) = &mut self.desktop.status else { return };
        status.lines = status.monitor.lines(&status.hidden);
        let shown = status.lines.iter().map(|line| MiniLine {
            label: line.label.as_str().into(),
            value: if line.is_address && covered { "••••••••".into() } else { SharedString::from(&line.value) },
            copyable: line.is_address,
            measurable: line.measure.is_some(),
            measuring: line.measure == Some(Measure::Stop),
            // More detail than this is not seen.
            part: (line.part * 22.0).round() / 22.0,
        });
        let shown: Vec<MiniLine> = shown.collect();
        let model = &self.desktop.status_lines;
        if shown.len() == model.row_count() {
            for (at, line) in shown.into_iter().enumerate() {
                if model.row_data(at).as_ref() != Some(&line) {
                    model.set_row_data(at, line);
                }
            }
        } else {
            model.set_vec(shown);
        }
        self.settle_mini();
    }

    pub(super) fn set_mini_part(&mut self, at: usize, on: bool) {
        let mut hidden = self.hidden_parts();
        hidden.set(Part::ALL[at].0, !on);
        self.services.set_setting("mini-hidden", &hidden.text());
        self.options().set_mini_parts(parts(&hidden));
        if let Some(status) = &mut self.desktop.status {
            status.hidden = hidden;
            status.monitor.resume();
            self.tick_status();
        }
    }

    pub(super) fn set_panel_status(&mut self, on: bool) {
        self.services.set_setting("panel-status", if on { "on" } else { "off" });
        self.options().set_panel_status(on);
        self.follow_status();
    }

    fn cover(&mut self, on: bool) {
        self.services.set_setting("mini-covered", if on { "on" } else { "off" });
        self.each_mini(|mini| mini.set_covered(on));
        self.write_status();
    }

    fn measure_speed(&mut self) {
        let Some(status) = &mut self.desktop.status else { return };
        status.monitor.measure();
        self.write_status();
        self.refresh_status();
    }

    fn copy_line(&mut self, at: usize) {
        let Some(status) = &self.desktop.status else { return };
        let Some(line) = status.lines.get(at).filter(|line| line.is_address) else { return };
        if !platform::copy_from_mini(&line.value) {
            let context = WindowInner::from_pub(self.window.window()).context().clone();
            context.platform().set_clipboard_text(&line.value, Clipboard::DefaultClipboard);
        }
        self.each_mini(|mini| mini.set_copied(at as i32));
        status.feedback.start(TimerMode::SingleShot, Duration::from_millis(1400), || with(|app| app.each_mini(|mini| mini.set_copied(-1))));
    }
}
