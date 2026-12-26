//! What the window library does not offer on Wayland: taking the keyboard with a
//! permission, in the connection of the window but with its own queue of events, and
//! looking at the clipboard without the place where the window receives it.

use std::io::Read;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client as ext;
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols_wlr::data_control::v1::client as wlr;

use super::SECRET_FORMATS;

/// What the clipboard offers now.
#[derive(Default)]
struct State(Option<Offer>);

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

/// The first of these formats that the clipboard has, up to about `limit` bytes. An error
/// means that the desktop does not let programs look at it this way, as GNOME.
pub fn read_clipboard(formats: &[&str], limit: usize, time: Duration) -> Result<Option<Vec<u8>>, ()> {
    let end = Instant::now() + time;
    let display = Connection::connect_to_env().map_err(drop)?;
    let (globals, mut queue) = registry_queue_init::<State>(&display).map_err(drop)?;
    let own = queue.handle();
    let seat = globals.bind::<WlSeat, _, _>(&own, 1..=1, ()).map_err(drop)?;
    if let Ok(manager) = globals.bind::<ext::ext_data_control_manager_v1::ExtDataControlManagerV1, _, _>(&own, 1..=1, ()) {
        manager.get_data_device(&seat, &own, ());
    } else {
        // The name that it had before, still the only one in many.
        let manager = globals.bind::<wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, _, _>(&own, 1..=1, ()).map_err(drop)?;
        manager.get_data_device(&seat, &own, ());
    }
    let mut state = State::default();
    queue.roundtrip(&mut state).map_err(drop)?;
    Ok(state.0.and_then(|offer| offer.read(&display, formats, limit, end)))
}

impl Offer {
    fn read(&self, display: &Connection, formats: &[&str], limit: usize, end: Instant) -> Option<Vec<u8>> {
        let offered = self.formats();
        if offered.iter().any(|format| SECRET_FORMATS.contains(&format.as_str())) {
            return None;
        }
        let format = formats.iter().find(|&&format| offered.iter().any(|other| other == format))?;
        let (mut from, to) = std::io::pipe().ok()?;
        self.receive((*format).to_owned(), to.as_fd());
        display.flush().ok()?;
        // Only the other program has it now, so that its end is noticed.
        drop(to);
        let mut out = Vec::new();
        let mut part = [0; 1 << 16];
        while out.len() < limit {
            if !super::wait(&[from.as_raw_fd()], Some(end)) {
                return None;
            }
            match from.read(&mut part).ok()? {
                0 => break,
                length => out.extend(&part[..length]),
            }
        }
        Some(out)
    }
}

delegate_noop!(State: ignore WlSeat);

/// Both protocols are the same one with other names.
macro_rules! data_control {
    ($($kind:ident: $manager:path, $device:path, $device_event:path, $offer:path, $offer_event:path;)*) => {
        enum Offer {
            $($kind($offer),)*
        }

        impl Offer {
            fn formats(&self) -> Vec<String> {
                let formats = match self {
                    $(Self::$kind(offer) => offer.data::<Mutex<Vec<String>>>(),)*
                };
                formats.map(|formats| formats.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap_or_default()
            }

            fn receive(&self, format: String, to: std::os::fd::BorrowedFd<'_>) {
                match self {
                    $(Self::$kind(offer) => offer.receive(format, to),)*
                }
            }
        }

        $(
            delegate_noop!(State: $manager);

            impl Dispatch<$device, ()> for State {
                fn event(state: &mut Self, _: &$device, event: <$device as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                    use $device_event as Event;
                    if let Event::Selection { id } = event {
                        state.0 = id.map(Offer::$kind);
                    }
                }

                event_created_child!(State, $device, [0 => ($offer, Mutex::default())]);
            }

            impl Dispatch<$offer, Mutex<Vec<String>>> for State {
                fn event(_: &mut Self, _: &$offer, event: <$offer as Proxy>::Event, formats: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
                    use $offer_event as Event;
                    if let Event::Offer { mime_type } = event {
                        formats.lock().unwrap_or_else(PoisonError::into_inner).push(mime_type);
                    }
                }
            }
        )*
    };
}

data_control! {
    Ext: ext::ext_data_control_manager_v1::ExtDataControlManagerV1, ext::ext_data_control_device_v1::ExtDataControlDeviceV1, ext::ext_data_control_device_v1::Event,
        ext::ext_data_control_offer_v1::ExtDataControlOfferV1, ext::ext_data_control_offer_v1::Event;
    Wlr: wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, wlr::zwlr_data_control_device_v1::Event,
        wlr::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, wlr::zwlr_data_control_offer_v1::Event;
}
