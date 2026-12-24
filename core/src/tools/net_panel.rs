//! What the tools for the network share.

use std::net::IpAddr;
use std::time::Duration;

use crate::env::Access;
use crate::error::Error;
use crate::net::address;
use crate::ui::Ui;

pub const REFRESH: Duration = Duration::from_millis(150);

/// Windows asks once, when the tool starts to listen, and keeps blocking after a no.
pub fn firewall_note(ui: &mut Ui) {
    if cfg!(windows) {
        ui.note("La primera vez, Windows pregunta si permites que Tools use la red: acepta. Si antes dijiste que no, cámbialo en Seguridad de Windows > Firewall y protección de red > Permitir una aplicación a través del firewall, y marca Tools Slint en el tipo de red que usas.");
    }
}

/// "0,4 ms", "12 ms" or "1,2 s".
pub fn time(time: Duration) -> String {
    let millis = time.as_secs_f64() * 1000.0;
    let text = if millis < 9.95 {
        format!("{millis:.1} ms")
    } else if millis < 999.5 {
        format!("{millis:.0} ms")
    } else {
        format!("{:.1} s", millis / 1000.0)
    };
    text.replace('.', ",")
}

/// Android asks the user before an application talks to the local network. The
/// work that was asked for waits for the answer.
#[derive(Default)]
pub struct Gate {
    is_waiting: bool,
    is_denied: bool,
}

impl Gate {
    /// Whether to start now. `wants` is that the user has just asked for it, and
    /// `is_local` that it goes to the local network.
    pub fn pass(&mut self, ui: &mut Ui, wants: bool, is_local: bool) -> bool {
        if wants {
            *self = Self::default();
            if !is_local {
                return true;
            }
        } else if !self.is_waiting {
            return false;
        }
        let access = ui.env.local_network(wants);
        self.is_waiting = access == Access::Missing;
        self.is_denied = access == Access::Denied;
        if self.is_waiting {
            ui.refresh_after(REFRESH);
        }
        access == Access::Granted
    }

    /// Same, for a button whose work is always in the local network.
    pub fn pass_click(&mut self, ui: &mut Ui, id: &str) -> bool {
        let wants = ui.clicked(id);
        self.pass(ui, wants, true)
    }

    pub fn show(&self, ui: &mut Ui) {
        if self.is_waiting {
            ui.status("Android pide permiso para encontrar y conectarse a los dispositivos de la red local");
        } else if self.is_denied {
            ui.error(&Error::new("Sin ese permiso, Android no deja llegar a la red local. Se cambia en Ajustes > Aplicaciones > Tools > Permisos > Dispositivos cercanos"), "");
        }
    }
}

/// Whether a host may be in the local network, by how it is written.
pub fn is_local(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(ip) => address::is_local(ip) && !ip.is_loopback(),
        Err(_) => host != "localhost" && (!host.contains('.') || [".local", ".lan", ".home", ".internal", ".home.arpa"].iter().any(|end| host.ends_with(end))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_times() {
        assert_eq!([400, 9940, 9960, 999_400, 999_600].map(|micros| time(Duration::from_micros(micros))), ["0,4 ms", "9,9 ms", "10 ms", "999 ms", "1,0 s"]);
    }

    #[test]
    fn tells_what_needs_permission() {
        assert_eq!(["192.168.1.1", "127.0.0.1", "8.8.8.8", "nas", "nas.local", "example.com", "localhost"].map(is_local), [true, false, false, true, true, false, false]);
    }
}
