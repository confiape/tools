//! What the window library does not offer on Wayland: taking the keyboard with a
//! permission. It uses the connection of the window, but with its own queue of events.

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

struct State;

/// Uses the permission that another program gave to take the keyboard.
pub fn activate(window: &slint::Window, token: &str) {
    let handles = window.with_winit_window(|window| match (window.display_handle().ok()?.as_raw(), window.window_handle().ok()?.as_raw()) {
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => Some((display.display, window.surface)),
        _ => None,
    });
    let Some(Some((display, surface))) = handles else { return };
    // SAFETY: the window, with its connection and its surface, lives while this runs in its thread.
    let display = Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) });
    let surface = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) };
    let Ok((globals, queue)) = registry_queue_init::<State>(&display) else { return };
    let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ()) else { return };
    if let Some(surface) = surface.ok().and_then(|id| WlSurface::from_id(&display, id).ok()) {
        activation.activate(token.to_owned(), &surface);
    }
    activation.destroy();
    let _ = display.flush();
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(State: XdgActivationV1);
