//! Runs the open tool in its own thread, so long texts never stop the window.
//! The thread, and all the memory of the tool, goes away when it is closed.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Instant;

use tools_core::env::Env;
use tools_core::registry::Tool;
use tools_core::ui::{Event, Ui, View};

/// Parsers are recursive. Only the part that is used takes memory.
pub const STACK: usize = 64 * 1024 * 1024;

pub struct Host {
    events: Sender<(String, Event)>,
}

impl Host {
    /// `deliver` receives, in the thread of the tool, each new screen.
    pub fn open(tool: &'static Tool, env: Arc<dyn Env>, deliver: impl Fn(View) + Send + 'static) -> std::io::Result<Self> {
        let (events, inbox) = channel();
        std::thread::Builder::new().name(tool.id.into()).stack_size(STACK).spawn(move || {
            serve(tool, env, &inbox, deliver);
            release_memory();
        })?;
        Ok(Self { events })
    }

    pub fn send(&self, id: &str, event: Event) {
        // Fails only while closing.
        let _ = self.events.send((id.to_owned(), event));
    }
}

fn serve(tool: &'static Tool, env: Arc<dyn Env>, inbox: &Receiver<(String, Event)>, deliver: impl Fn(View)) {
    let mut ui = Ui::new(env);
    let mut next = Some((String::new(), Event::Tick));
    loop {
        let Some((id, event)) = next.take() else { return };
        // Skip the results of texts that are already old.
        let mut last = (id, event);
        while matches!(last.1, Event::Text(_)) {
            match inbox.try_recv() {
                Ok(newer) => {
                    ui.apply(&last.0, &last.1);
                    last = newer;
                }
                Err(_) => break,
            }
        }
        let view = ui.run(tool.show, &last.0, last.1);
        let refresh = view.refresh.map(|time| Instant::now() + time);
        deliver(view);
        next = match refresh {
            None => inbox.recv().ok(),
            Some(at) => match inbox.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => Some((String::new(), Event::Tick)),
                Err(RecvTimeoutError::Disconnected) => None,
            },
        };
    }
}

/// Gives the memory that the tool used back to the system.
fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it can be called at any time from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}
