//! What the small status window of computers tells: addresses, processor, memory,
//! speed of the connection and disk. Nothing here knows about the window.

mod clock;
mod format;
mod internet;
#[cfg(not(windows))]
#[path = "linux.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

use std::net::IpAddr;
use std::time::Duration;

use crate::net::{Task, address};
use crate::tools::my_ip;
use clock::{Every, Question};

/// Total since the system started, in any unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Ticks {
    busy: u64,
    total: u64,
}

/// Of something that has a limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Amount {
    used: u64,
    total: u64,
}

impl Amount {
    fn part(self) -> f32 {
        if self.total == 0 { 0.0 } else { self.used as f32 / self.total as f32 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    WiFi,
    Cable,
    Other,
    Vpn,
}

/// An interface that the user cares about, without its addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    name: String,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Private {
    link: Link,
    ip: IpAddr,
}

/// What can be shown, for the user to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Public,
    Private,
    Processor,
    Network,
    Disk,
}

impl Part {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Public, "public", "IP pública"),
        (Self::Private, "private", "IP privadas"),
        (Self::Processor, "processor", "CPU y RAM"),
        (Self::Network, "network", "Internet"),
        (Self::Disk, "disk", "Disco"),
    ];
}

/// Those that are not shown, by their names, as they are kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hidden(Vec<&'static str>);

impl Hidden {
    pub fn parse(text: &str) -> Self {
        Self(Part::ALL.iter().map(|part| part.1).filter(|name| text.split(',').any(|known| known == *name)).collect())
    }

    pub fn has(&self, part: Part) -> bool {
        Part::ALL.iter().any(|known| known.0 == part && self.0.contains(&known.1))
    }

    pub fn set(&mut self, part: Part, is_hidden: bool) {
        let name = Part::ALL.iter().find(|known| known.0 == part).expect("all are there").1;
        self.0.retain(|known| *known != name);
        if is_hidden {
            self.0.push(name);
        }
    }

    pub fn text(&self) -> String {
        self.0.join(",")
    }
}

/// What the button of the speed does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    Start,
    Stop,
}

/// A line of the window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub label: String,
    pub value: String,
    /// An address, which can be copied and covered.
    pub is_address: bool,
    pub measure: Option<Measure>,
    /// How full it is, or a negative number.
    pub part: f32,
}

type Public = Option<Result<IpAddr, String>>;

/// In bits in a second.
#[derive(Debug, Default)]
struct Speed {
    until_now: Option<u64>,
    end: Option<Result<u64, String>>,
}

const FAST: Duration = Duration::from_secs(2);
const SLOW: Duration = Duration::from_secs(60);
/// Reading the addresses takes a moment and nothing leaves the device.
const LINKS: Duration = Duration::from_secs(10);

/// Reads everything in its time. It does nothing by itself: the window asks.
pub struct Monitor {
    services: [String; 2],
    fast: Every,
    slow: Every,
    links: Every,
    question: Question,
    ticks: Option<Ticks>,
    processor: Option<f32>,
    memory: Option<Amount>,
    speed_service: String,
    measuring: Option<Task<Speed>>,
    /// The last speed, with the hour.
    speed: Option<Result<(u64, String), String>>,
    disk: Option<Amount>,
    private: Vec<Private>,
    asked: Option<Task<Public>>,
    public: Public,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new(my_ip::SERVICES.map(str::to_owned))
    }
}

impl Monitor {
    /// The services tell the address of who asks, the one of IPv4 first.
    pub fn new(services: [String; 2]) -> Self {
        Self {
            services,
            fast: Every::new(FAST),
            slow: Every::new(SLOW),
            links: Every::new(LINKS),
            question: Question::default(),
            ticks: None,
            processor: None,
            memory: None,
            speed_service: internet::SERVICE.into(),
            measuring: None,
            speed: None,
            disk: None,
            private: Vec::new(),
            asked: None,
            public: None,
        }
    }

    /// The window is on the screen again. What was measured before is old.
    pub fn resume(&mut self) {
        (self.fast, self.slow, self.links) = (Every::new(FAST), Every::new(SLOW), Every::new(LINKS));
        (self.ticks, self.processor) = (None, None);
        self.question.change();
    }

    /// Reads what is due. `now` is any clock that only goes forward.
    pub fn tick(&mut self, now: Duration, hidden: &Hidden) {
        let shows = |part| !hidden.has(part);
        if self.fast.is_due(now) && shows(Part::Processor) {
            let ticks = system::ticks();
            self.processor = self.ticks.zip(ticks).and_then(|(old, new)| load(old, new)).or(self.processor);
            self.ticks = ticks;
            self.memory = system::memory();
        }
        if self.slow.is_due(now) {
            self.disk = system::disk().filter(|_| shows(Part::Disk));
        }
        if (shows(Part::Private) || shows(Part::Public)) && self.links.is_due(now) {
            let private = private();
            if private != self.private {
                self.private = private;
                self.question.change();
            }
        }
        self.ask(now, shows(Part::Public));
        if !shows(Part::Network) {
            // Dropping it closes its connection.
            (self.measuring, self.speed) = (None, None);
        } else if let Some(task) = self.measuring.take_if(|task| task.is_done()) {
            let end = task.look(|speed| speed.end.take()).unwrap_or_else(|| Err("Sin respuesta".into()));
            self.speed = Some(end.map(|speed| (speed, jiff::ZonedDateTime::now().strftime("%H:%M").to_string())));
        }
    }

    /// Only when the user asks, since it downloads a lot. Asking again stops it.
    pub fn measure(&mut self) {
        if self.measuring.take().is_some() {
            return;
        }
        let service = self.speed_service.clone();
        self.measuring = Some(Task::start("speed", Speed::default(), move |handle| {
            let end = internet::measure(&service, handle.stop(), &|speed| handle.update(|state| state.until_now = Some(speed)));
            handle.update(|state| state.end = Some(end.map_err(|error| error.message)));
        }));
    }

    fn ask(&mut self, now: Duration, is_wanted: bool) {
        if !is_wanted {
            // Dropping it closes its connection.
            (self.asked, self.public) = (None, None);
            return;
        }
        if let Some(task) = self.asked.take_if(|task| task.is_done()) {
            let answer = task.look(|answer| answer.take()).unwrap_or_else(|| Err("Sin respuesta".into()));
            self.question.answered(answer.is_ok());
            self.public = Some(answer);
        }
        if self.asked.is_none() && !self.private.is_empty() && self.question.is_due(now) {
            self.question.asked(now);
            let services = self.services.clone();
            self.asked = Some(Task::start("public-ip", None, move |handle| {
                // Most connections without IPv4 have IPv6.
                let answer = my_ip::ask(&services[0], handle.stop()).or_else(|error| my_ip::ask(&services[1], handle.stop()).map_err(|_| error));
                handle.update(|state| *state = Some(answer.map_err(|error| error.message)));
            }));
        }
    }

    /// An answer is about to come, so it is worth looking again soon.
    pub fn is_asking(&self) -> bool {
        self.asked.is_some() || self.measuring.is_some()
    }

    pub fn lines(&self, hidden: &Hidden) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut add = |part: Part, label: &str, value: Option<String>, filled: f32| {
            if !hidden.has(part) {
                lines.push(Line { label: label.into(), value: value.unwrap_or_else(|| "…".into()), is_address: false, measure: None, part: filled });
            }
        };
        let full = |amount: Option<Amount>| amount.map_or(0.0, Amount::part);
        add(Part::Processor, "CPU", self.processor.map(format::percent), self.processor.unwrap_or(0.0));
        add(Part::Processor, "RAM", self.memory.map(format::memory), full(self.memory));
        if let Some(disk) = self.disk {
            add(Part::Disk, "Disco", Some(format::disk(disk)), disk.part());
        }
        if !hidden.has(Part::Network) {
            let (value, measure) = match (&self.measuring, &self.speed) {
                (Some(task), _) => (task.look(|speed| speed.until_now).map_or_else(|| "midiendo…".into(), |speed| format!("{}…", format::speed(speed))), Measure::Stop),
                (None, Some(Ok((speed, hour)))) => (format!("{} · {hour}", format::speed(*speed)), Measure::Start),
                (None, Some(Err(_))) => ("no se pudo medir".into(), Measure::Start),
                (None, None) => ("sin medir".into(), Measure::Start),
            };
            lines.push(Line { label: "Internet".into(), value, is_address: false, measure: Some(measure), part: -1.0 });
        }
        let mut addresses = Vec::new();
        if !hidden.has(Part::Public) {
            let (value, is_address) = match &self.public {
                Some(Ok(ip)) => (ip.to_string(), true),
                _ if self.private.is_empty() => ("sin conexión".into(), false),
                Some(Err(_)) if self.asked.is_none() => ("sin respuesta".into(), false),
                _ => ("…".into(), false),
            };
            addresses.push(Line { label: "IP pública".into(), value, is_address, measure: None, part: -1.0 });
        }
        if !hidden.has(Part::Private) {
            let is_alone = |kind| self.private.iter().filter(|own| own.link.kind == kind).count() == 1;
            for Private { link, ip } in &self.private {
                let label = match link.kind {
                    Kind::WiFi => "Wi-Fi",
                    Kind::Cable => "Cable",
                    Kind::Vpn => "VPN",
                    Kind::Other => "",
                };
                let label = if label.is_empty() || !is_alone(link.kind) { &link.name } else { label };
                addresses.push(Line { label: label.into(), value: ip.to_string(), is_address: true, measure: None, part: -1.0 });
            }
        }
        addresses.extend(lines);
        addresses
    }
}

/// The addresses of IPv4 that the user cares about: they are what people type. Those of
/// IPv6 change by themselves, and are in «Mi IP».
fn private() -> Vec<Private> {
    let links = system::links();
    let main = address::main_address().map(IpAddr::V4);
    let all = address::interfaces().unwrap_or_default();
    let mut found: Vec<Private> = all
        .into_iter()
        // Without a network, the computer gives itself one that serves for little.
        .filter(|own| matches!(own.ip, IpAddr::V4(ip) if !ip.is_link_local()))
        .filter_map(|own| {
            let link = links.iter().find(|link| link.name == own.name).cloned();
            // The one that goes out counts even if it is of an unknown kind.
            let link = link.or_else(|| (Some(own.ip) == main).then_some(Link { name: own.name, kind: Kind::Other }))?;
            Some(Private { link, ip: own.ip })
        })
        .collect();
    found.sort_by_key(|own| own.link.kind);
    found.truncate(6);
    found
}

fn load(old: Ticks, new: Ticks) -> Option<f32> {
    let total = new.total.checked_sub(old.total).filter(|&total| total > 0)?;
    Some((new.busy.saturating_sub(old.busy) as f32 / total as f32).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::http::tests::serve;
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn measures_between_two_readings() {
        let ticks = |busy, total| Ticks { busy, total };
        assert_eq!(load(ticks(100, 1000), ticks(150, 1200)), Some(0.25));
        assert_eq!(load(ticks(100, 1000), ticks(100, 1000)), None);
        assert_eq!(load(ticks(100, 1000), ticks(50, 900)), None);
    }

    #[test]
    fn remembers_what_is_hidden() {
        let mut hidden = Hidden::parse("network,battery,uptime,unknown,public");
        assert!(hidden.has(Part::Public) && hidden.has(Part::Network) && !hidden.has(Part::Disk));
        hidden.set(Part::Public, false);
        hidden.set(Part::Disk, true);
        hidden.set(Part::Disk, true);
        assert_eq!(hidden.text(), "network,disk");
        assert_eq!(Hidden::parse(&hidden.text()), hidden);
        assert_eq!(Hidden::parse(""), Hidden::default());
    }

    /// A service that counts who asks.
    fn service() -> (String, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let own = count.clone();
        let url = serve(move |_, stream| {
            own.fetch_add(1, Ordering::SeqCst);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n203.0.113.7").unwrap();
        });
        (url, count)
    }

    fn connected(url: &str) -> Monitor {
        let mut monitor = Monitor::new([url.to_owned(), url.to_owned()]);
        // Whatever the computer of the test has.
        monitor.links = Every::never();
        monitor.private = vec![Private { link: Link { name: "eth0".into(), kind: Kind::Cable }, ip: "192.0.2.5".parse().unwrap() }];
        monitor
    }

    fn settle(monitor: &mut Monitor, now: Duration, hidden: &Hidden) {
        while monitor.asked.as_ref().is_some_and(|task| !task.is_done()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        monitor.tick(now, hidden);
    }

    #[test]
    fn asks_nobody_when_the_public_address_is_off() {
        let (url, count) = service();
        let mut monitor = connected(&url);
        let hidden = Hidden::parse("public");
        for minute in 0..300 {
            monitor.tick(Duration::from_secs(minute * 60), &hidden);
            monitor.resume();
            monitor.links = Every::never();
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        assert!(monitor.lines(&hidden).iter().all(|line| line.label != "IP pública"));
        assert!(monitor.lines(&hidden).iter().any(|line| line.label == "Cable" && line.value == "192.0.2.5"));
    }

    #[test]
    fn asks_every_half_hour_and_forgets_when_it_is_turned_off() {
        let (url, count) = service();
        let mut monitor = connected(&url);
        let all = Hidden::default();
        for second in (0..=3600).step_by(20) {
            let now = Duration::from_secs(second);
            monitor.tick(now, &all);
            settle(&mut monitor, now, &all);
        }
        assert_eq!(count.load(Ordering::SeqCst), 3);
        assert!(monitor.lines(&all).iter().any(|line| line.value == "203.0.113.7" && line.is_address));
        monitor.tick(Duration::from_secs(3601), &Hidden::parse("public"));
        assert!(monitor.public.is_none());
    }

    #[test]
    fn does_not_ask_without_a_network() {
        let (url, count) = service();
        let mut monitor = connected(&url);
        monitor.private.clear();
        monitor.tick(Duration::ZERO, &Hidden::default());
        assert!(!monitor.is_asking() && count.load(Ordering::SeqCst) == 0);
        assert!(monitor.lines(&Hidden::default()).iter().any(|line| line.value == "sin conexión"));
    }

    #[test]
    fn measures_the_speed_only_when_asked() {
        let count = Arc::new(AtomicUsize::new(0));
        let own = count.clone();
        let url = serve(move |_, stream| {
            // The first one never ends, and the second one is refused.
            if own.fetch_add(1, Ordering::SeqCst) == 0 {
                let _ = write!(stream, "HTTP/1.1 200 OK\r\n\r\n");
                while stream.write_all(&[0; 1000]).is_ok() {
                    std::thread::sleep(Duration::from_millis(10));
                }
            } else {
                write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").unwrap();
            }
        });
        let mut monitor = connected("http://192.0.2.1");
        monitor.speed_service = url;
        let hidden = Hidden::parse("public");
        let line = |monitor: &Monitor| monitor.lines(&hidden).into_iter().find(|line| line.label == "Internet").map(|line| (line.value, line.measure.unwrap()));
        for minute in 0..300 {
            monitor.tick(Duration::from_secs(minute * 60), &hidden);
        }
        assert_eq!((line(&monitor), count.load(Ordering::SeqCst)), (Some(("sin medir".into(), Measure::Start)), 0));

        monitor.measure();
        while !line(&monitor).unwrap().0.starts_with('↓') {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(monitor.is_asking() && line(&monitor).unwrap().1 == Measure::Stop);
        monitor.measure();
        assert_eq!((line(&monitor), monitor.is_asking()), (Some(("sin medir".into(), Measure::Start)), false));

        monitor.measure();
        while !monitor.measuring.as_ref().unwrap().is_done() {
            std::thread::sleep(Duration::from_millis(5));
        }
        monitor.tick(Duration::from_secs(20_000), &hidden);
        assert_eq!((line(&monitor), count.load(Ordering::SeqCst)), (Some(("no se pudo medir".into(), Measure::Start)), 2));

        monitor.speed = Some(Ok((94_000_000, "14:32".into())));
        assert_eq!(line(&monitor).unwrap().0, "↓ 94 Mb/s · 14:32");
        monitor.tick(Duration::from_secs(20_001), &Hidden::parse("network"));
        assert!(monitor.speed.is_none());
    }

    #[test]
    fn reads_this_computer() {
        let mut monitor = connected("http://192.0.2.1");
        let hidden = Hidden::parse("public");
        monitor.links = Every::new(LINKS);
        monitor.tick(Duration::ZERO, &hidden);
        std::thread::sleep(Duration::from_millis(300));
        monitor.tick(FAST, &hidden);
        let lines = monitor.lines(&hidden);
        for label in ["CPU", "RAM", "Disco"] {
            let line = lines.iter().find(|line| line.label == label).unwrap_or_else(|| panic!("{label}: {lines:?}"));
            assert!(line.value != "…" && line.part <= 1.0, "{line:?}");
        }
    }
}
