//! Screen of `net::send`. The work lives in the state, so it ends when the tool is closed.

use std::time::Instant;

use crate::error::Error;
use crate::js;
use crate::net::Task;
use crate::net::send::discover::{self, Peer};
use crate::net::send::receive::{self, Options, Phase as In, State as Receiving};
use crate::net::send::transmit::{self, Content, Phase as Out, Request};
use crate::net::send::{Offer, PORT, Progress};
use crate::ui::{Cell, Row, Tone, Ui};

use super::file_panel::{Accepts, Files, MAX_ROWS, check_can_save, count, show_progress, size};
use super::saved::Opener;
use super::net_panel::{self, Gate, REFRESH};

const ACCEPTS: Accepts = Accepts { label: "Elige los archivos", extensions: &[], several: true, folders: false };

#[derive(Default)]
struct State {
    files: Files,
    sending: Option<Task<Out>>,
    receiving: Option<Task<Receiving>>,
    search: Option<Task<Vec<Peer>>>,
    /// To know how fast it goes.
    started: Option<Instant>,
    error: Option<Error>,
    opener: Opener,
    /// For each thing that needs the local network.
    gates: [Gate; 3],
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    let is_sending = state.sending.as_ref().is_some_and(|task| !task.is_done());
    let is_receiving = state.receiving.as_ref().is_some_and(|task| !task.is_done());
    // Above the result of sending, it would push it out of a small screen.
    let has_tried = state.sending.is_some() || state.error.is_some() || ui.clicked("send") || ui.clicked("code:enter");
    if !is_sending && !is_receiving && (!has_tried || ui.choice("mode") == 1) {
        check_can_save(ui, "Aquí se pueden recibir textos, pero no archivos. Enviar funciona igual.");
    }
    // Changing sides would stop what is going on.
    let mode = if is_sending {
        0
    } else if is_receiving {
        1
    } else {
        ui.segmented("mode", "Qué hacer", &["Enviar", "Recibir"])
    };
    if mode == 0 { show_send(ui, &mut state) } else { show_receive(ui, &mut state) }
    ui.keep(state);
}

fn summary(offer: &Offer) -> String {
    if offer.text.is_some() {
        return "un texto".into();
    }
    let total = if offer.is_exact() { format!(", {}", size(offer.total())) } else { String::new() };
    count(offer.files.len(), "archivo", "archivos") + &total
}

fn show_transfer(ui: &mut Ui, state: &mut State, verb: &str, progress: &Progress) {
    let start = *state.started.get_or_insert_with(Instant::now);
    let part = progress.total.map_or(-1.0, |total| if total == 0 { 1.0 } else { progress.done as f32 / total as f32 });
    let is_all = verb == "Recibiendo" && progress.total == Some(progress.done);
    show_progress(ui, part, if is_all { "Guardando en Descargas" } else { verb });
    let mut details = Vec::new();
    if !progress.name.is_empty() {
        let which = if progress.files > 1 { format!("{} de {}: ", progress.file, progress.files) } else { String::new() };
        details.push(which + &progress.name);
    }
    let done = size(progress.done);
    details.push(progress.total.map_or(done.clone(), |total| format!("{done} de {}", size(total))));
    let seconds = start.elapsed().as_secs_f64();
    if seconds > 0.5 {
        details.push(format!("{}/s", size((progress.done as f64 / seconds) as u64)));
    }
    ui.note(&details.join(" · "));
}

fn show_send(ui: &mut Ui, state: &mut State) {
    let is_text = ui.choice("content") == 1;
    if state.files.update(ui, ACCEPTS) || ui.changed("content") {
        state.sending = None;
    }
    if ui.clicked("cancel")
        && let Some(task) = &state.sending
    {
        task.stop();
    }
    if state.gates[0].pass_click(ui, "search") {
        state.search = Some(discover::search(&ui.env));
    }
    let peers = state.search.as_ref().map(|task| task.look(|peers| peers.clone())).unwrap_or_default();
    if let Some(peer) = ui.clicked_with("peer:").and_then(|at| peers.get(at.parse::<usize>().ok()?)) {
        ui.set_text("target", &peer.target());
        ui.focus("code", 0, 0);
    }
    let wants = ui.clicked("send") || ui.clicked("code:enter");
    if wants {
        state.sending = None;
        state.started = None;
        state.error = None;
    }
    let content = if is_text { Content::Text(ui.text("text").to_string()) } else { Content::Files(state.files.list.clone()) };
    match Request::new(ui.env.device_name(), &ui.text("target"), &ui.text("code"), content) {
        Err(error) if wants => state.error = Some(error),
        Err(_) => {}
        Ok(request) => {
            if state.gates[1].pass(ui, wants, true) {
                state.search = None;
                state.sending = Some(transmit::start(&ui.env, request));
            }
        }
    }

    let phase = state.sending.as_ref().map(|task| (task.look(|phase| phase.clone()), task.is_done()));
    if let Some((phase, false)) = &phase {
        match phase {
            Out::Sending(progress) => show_transfer(ui, state, "Enviando", progress),
            Out::Waiting => {
                ui.progress("Esperando a que acepten en el otro dispositivo…", -1.0);
            }
            _ => ui.progress("Conectando…", -1.0),
        }
        ui.flow(|ui| {
            ui.button("cancel", "Cancelar", "close");
        });
        ui.refresh_after(REFRESH);
        return;
    }

    ui.segmented("content", "Contenido", &["Archivos", "Texto"]);
    if is_text {
        ui.panel("text", "Texto").lines(6);
    } else {
        state.files.show(ui, ACCEPTS, false, &|_| None);
    }
    ui.heading("A qué dispositivo");
    ui.note("En el otro, abre Tools, entra aquí mismo y pulsa «Recibir». Los dos deben estar en la misma red Wi-Fi.");
    let is_searching = state.search.as_ref().is_some_and(|task| !task.is_done());
    ui.flow(|ui| {
        ui.input("target", "Dirección", 170).placeholder("192.168.1.7");
        ui.input("code", "Código", 100).placeholder("123 456");
        ui.button("search", "Buscar dispositivos", "search").disabled(is_searching);
    });
    state.gates[0].show(ui);
    if state.search.is_some() {
        if !peers.is_empty() {
            let row = |(at, peer): (usize, &Peer)| Row::from(vec![Cell::new(&peer.name).note(peer.target()), Cell { button: format!("peer:{at}"), ..Cell::new("Elegir") }]);
            ui.table("peers", &[], &[1.0, 96.0], peers.iter().enumerate().map(row).collect());
        }
        if is_searching {
            ui.progress("Buscando…", -1.0);
            ui.refresh_after(REFRESH * 2);
        } else if peers.is_empty() {
            ui.status("No se encontró ninguno. Escribe la dirección que muestra el otro dispositivo: algunas redes no dejan que se encuentren solos");
        }
    }
    let is_ready = if is_text { !ui.text("text").is_empty() } else { !state.files.list.is_empty() };
    let is_ready = is_ready && !js::is_blank(&ui.text("target")) && !js::is_blank(&ui.text("code"));
    ui.flow(|ui| {
        ui.button("send", "Enviar", "").disabled(!is_ready).main();
    });
    state.gates[1].show(ui);
    if let Some(error) = &state.error {
        ui.error(error, "");
    }
    match phase {
        Some((Out::Done, _)) => ui.success("Enviado. Ya está en el otro dispositivo"),
        Some((Out::Failed(error), _)) => {
            ui.error(&Error::new(error), "");
        }
        _ => {}
    }
}

fn show_receive(ui: &mut Ui, state: &mut State) {
    if ui.clicked("cancel")
        && let Some(task) = &state.receiving
    {
        task.stop();
    }
    if state.gates[2].pass_click(ui, "receive") {
        state.started = None;
        state.receiving = Some(receive::start(&ui.env, Options { name: ui.env.device_name(), port: PORT, announce: true }));
    }
    for (id, answer) in [("accept", true), ("reject", false)] {
        if ui.clicked(id)
            && let Some(task) = &state.receiving
        {
            task.look(|state| state.decision = Some(answer));
        }
    }
    let files = state.receiving.as_ref().map(|task| task.look(|state| state.files.clone())).unwrap_or_default();
    state.opener.update_with(ui, &files);

    let current = state.receiving.as_ref().map(|task| (task.look(|state| state.clone()), task.is_done()));
    let Some((receiving, is_done)) = current else {
        let place = if ui.env.can_save() { " Lo que llega se guarda en Descargas." } else { "" };
        ui.note(&format!("Este dispositivo solo escucha en la red mientras recibe, y deja de hacerlo al salir de esta herramienta.{place}"));
        net_panel::firewall_note(ui);
        show_start(ui, "Recibir");
        state.gates[2].show(ui);
        return;
    };
    match &receiving.phase {
        In::Starting => ui.progress("Preparando…", -1.0),
        In::Waiting { code, addresses, port, wrong, is_announced } => {
            ui.big_time("Código", &format!("{} {}", &code[..3], &code[3..]), Tone::Normal);
            ui.note("Escríbelo en el otro dispositivo, en «Enviar». Sirve una sola vez.");
            if addresses.is_empty() {
                ui.warnings(vec!["Este dispositivo no está en ninguna red local. Conéctalo a la misma Wi-Fi que el otro".into()]);
            } else {
                let row = |address: &crate::net::address::Interface| Row::from(vec![Cell { copy: true, ..Cell::mono(receive::describe(address.ip, *port)) }.note(&address.name)]);
                ui.table("addresses", &["Dirección de este dispositivo"], &[1.0], addresses.iter().map(row).collect());
            }
            if !is_announced {
                ui.note("El otro no lo encontrará solo: escribe allí la dirección.");
            }
            if *wrong > 0 {
                ui.warnings(vec![format!("Alguien escribió un código que no es ({wrong} de {})", receive::ATTEMPTS)]);
            }
            ui.progress("Esperando al otro dispositivo…", -1.0);
        }
        In::Offered(offer) => {
            ui.heading(&format!("«{}» quiere enviarte {}", offer.from, summary(offer)));
            if !offer.files.is_empty() {
                let row = |item: &crate::net::send::Item| Row::from(vec![Cell::new(&item.name), Cell::new(item.size.map_or("tamaño desconocido".into(), size))]);
                ui.table("offered", &["Archivo", "Tamaño"], &[2.4, 1.0], offer.files.iter().take(MAX_ROWS).map(row).collect());
                if offer.files.len() > MAX_ROWS {
                    ui.note(&format!("Se muestran los primeros {MAX_ROWS}."));
                }
            }
            ui.flow(|ui| {
                ui.button("accept", "Aceptar", "check").main();
                ui.button("reject", "Rechazar", "close");
            });
        }
        In::Receiving(progress) => show_transfer(ui, state, "Recibiendo", progress),
        In::Done => ui.success(&match receiving.files.len() {
            0 => format!("Texto recibido de «{}»", receiving.from),
            files => format!("Guardado en Descargas: {}, de «{}»", count(files, "archivo", "archivos"), receiving.from),
        }),
        In::Failed(error) => {
            ui.error(&Error::new(error.clone()), "");
            if !receiving.files.is_empty() {
                ui.note(&format!("Antes de eso se guardaron completos en Descargas: {}.", count(receiving.files.len(), "archivo", "archivos")));
            }
        }
    }
    if !is_done {
        if !matches!(receiving.phase, In::Offered(_)) {
            ui.flow(|ui| {
                ui.button("cancel", if matches!(receiving.phase, In::Receiving(_)) { "Cancelar" } else { "Dejar de recibir" }, "close");
            });
        }
        ui.refresh_after(REFRESH);
        return;
    }
    if let Some(text) = &receiving.text {
        ui.output("Texto recibido", text.as_str()).lines(10);
    }
    if !receiving.files.is_empty() {
        state.opener.show(ui, &receiving.files);
    }
    show_start(ui, "Recibir más");
    state.gates[2].show(ui);
}

fn show_start(ui: &mut Ui, label: &str) {
    ui.flow(|ui| {
        ui.button("receive", label, "").main();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::file_panel::tests::{Phone, screen, settle};
    use crate::ui::Driver;

    #[test]
    fn listens_only_after_the_button() {
        let mut tool = Driver::new(show);
        tool.choose("mode", 1);
        assert!(tool.view.find("receive").is_some() && tool.view.find("time").is_none() && tool.view.refresh.is_none());
    }

    #[test]
    fn says_when_files_cannot_be_received() {
        for can_save in [false, true] {
            let mut tool = Driver::with(std::sync::Arc::new(Phone { can_save }), show);
            assert_eq!(screen(&tool).contains("Android 10"), !can_save);
            tool.choose("mode", 1);
            let text = screen(&tool);
            assert_eq!((text.contains("Android 10"), text.contains("se guarda en Descargas")), (!can_save, can_save), "{text}");
            // A text can still come.
            assert!(!tool.view.find("receive").unwrap().disabled);
        }
    }

    #[test]
    fn the_result_of_sending_replaces_the_warning() {
        let mut tool = Driver::with(std::sync::Arc::new(Phone { can_save: false }), show);
        tool.choose("content", 1).type_in("text", "hola").type_in("target", "127.0.0.1:1").type_in("code", "12 34");
        assert!(screen(&tool).contains("Android 10"));
        // What is wrong with the form, and then what happened.
        tool.click("send");
        assert!(tool.error().unwrap().contains("6 números") && !screen(&tool).contains("Android 10"));
        tool.type_in("code", "123 456").click("send");
        settle(&mut tool);
        assert!(tool.error().is_some() && !screen(&tool).contains("Android 10"));
        tool.choose("mode", 1);
        assert!(screen(&tool).contains("Android 10"));
    }

    #[test]
    fn asks_for_what_is_missing() {
        let mut tool = Driver::new(show);
        tool.choose("content", 1).type_in("text", "hola").type_in("target", "192.0.2.1");
        assert!(tool.view.find("send").unwrap().disabled);
        tool.type_in("code", "12 34").click("send");
        assert!(tool.error().unwrap().contains("6 números"));
    }

    #[test]
    fn tells_what_is_offered() {
        let item = |size| crate::net::send::Item { name: "a".into(), size };
        let offer = |files, text| Offer { from: "x".into(), files, text };
        assert_eq!(summary(&offer(vec![item(Some(1_500_000)), item(Some(0))], None)), "2 archivos, 1,5 MB");
        assert_eq!(summary(&offer(vec![item(None)], None)), "1 archivo");
        assert_eq!(summary(&offer(vec![], Some(4))), "un texto");
    }
}
