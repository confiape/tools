//! What the small status window of computers tells: addresses, processor, memory,
//! network, disk and battery. Nothing here knows about the window.

mod clock;
mod format;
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

/// Bytes since the system started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Traffic {
    down: u64,
    up: u64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Battery {
    percent: u8,
    is_charging: bool,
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
    Battery,
    Uptime,
}

impl Part {
    pub const ALL: [(Self, &'static str, &'static str); 7] = [
        (Self::Public, "public", "IP pública"),
        (Self::Private, "private", "IP privadas"),
        (Self::Processor, "processor", "CPU y RAM"),
        (Self::Network, "network", "Red"),
        (Self::Disk, "disk", "Disco"),
        (Self::Battery, "battery", "Batería"),
        (Self::Uptime, "uptime", "Tiempo encendido"),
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

/// A line of the window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub label: String,
    pub value: String,
    /// An address, which can be copied and covered.
    pub is_address: bool,
    /// How full it is, or a negative number.
    pub part: f32,
}

type Public = Option<Result<IpAddr, String>>;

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
    traffic: Option<(Duration, Traffic)>,
    /// Bytes in a second.
    speed: Option<Traffic>,
    disk: Option<Amount>,
    battery: Option<Battery>,
    uptime: Option<Duration>,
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
            traffic: None,
            speed: None,
            disk: None,
            battery: None,
            uptime: None,
            private: Vec::new(),
            asked: None,
            public: None,
        }
    }

    /// The window is on the screen again. What was measured before is old.
    pub fn resume(&mut self) {
        (self.fast, self.slow, self.links) = (Every::new(FAST), Every::new(SLOW), Every::new(LINKS));
        (self.ticks, self.traffic, self.processor, self.speed) = (None, None, None, None);
        self.question.change();
    }

    /// Reads what is due. `now` is any clock that only goes forward.
    pub fn tick(&mut self, now: Duration, hidden: &Hidden) {
        let shows = |part| !hidden.has(part);
        if self.fast.is_due(now) {
            if shows(Part::Processor) {
                let ticks = system::ticks();
                self.processor = self.ticks.zip(ticks).and_then(|(old, new)| load(old, new)).or(self.processor);
                self.ticks = ticks;
                self.memory = system::memory();
            }
            if shows(Part::Network) {
                let traffic = system::traffic().map(|traffic| (now, traffic));
                self.speed = self.traffic.zip(traffic).and_then(|(old, new)| speed(old, new)).or(self.speed);
                self.traffic = traffic;
            }
        }
        if self.slow.is_due(now) {
            self.disk = system::disk().filter(|_| shows(Part::Disk));
            self.battery = system::battery().filter(|_| shows(Part::Battery));
            self.uptime = system::uptime().filter(|_| shows(Part::Uptime));
        }
        if (shows(Part::Private) || shows(Part::Public)) && self.links.is_due(now) {
            let private = private();
            if private != self.private {
                self.private = private;
                self.question.change();
            }
        }
        self.ask(now, shows(Part::Public));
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
        self.asked.is_some()
    }

    pub fn lines(&self, hidden: &Hidden) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut add = |part: Part, label: &str, value: Option<String>, filled: f32| {
            if !hidden.has(part) {
                lines.push(Line { label: label.into(), value: value.unwrap_or_else(|| "…".into()), is_address: false, part: filled });
            }
        };
        let full = |amount: Option<Amount>| amount.map_or(0.0, Amount::part);
        add(Part::Processor, "CPU", self.processor.map(format::percent), self.processor.unwrap_or(0.0));
        add(Part::Processor, "RAM", self.memory.map(format::memory), full(self.memory));
        add(Part::Network, "Red", self.speed.map(format::speed), -1.0);
        if let Some(disk) = self.disk {
            add(Part::Disk, "Disco", Some(format::disk(disk)), disk.part());
        }
        if let Some(battery) = self.battery {
            add(Part::Battery, "Batería", Some(format::battery(battery)), f32::from(battery.percent) / 100.0);
        }
        if let Some(uptime) = self.uptime {
            add(Part::Uptime, "Encendido", Some(format::uptime(uptime)), -1.0);
        }
        let mut addresses = Vec::new();
        if !hidden.has(Part::Public) {
            let (value, is_address) = match &self.public {
                Some(Ok(ip)) => (ip.to_string(), true),
                _ if self.private.is_empty() => ("sin conexión".into(), false),
                Some(Err(_)) if self.asked.is_none() => ("sin respuesta".into(), false),
                _ => ("…".into(), false),
            };
            addresses.push(Line { label: "IP pública".into(), value, is_address, part: -1.0 });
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
                addresses.push(Line { label: label.into(), value: ip.to_string(), is_address: true, part: -1.0 });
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

fn speed((before, old): (Duration, Traffic), (now, new): (Duration, Traffic)) -> Option<Traffic> {
    let seconds = now.checked_sub(before)?.as_secs_f64();
    // An interface that goes away takes its count with it.
    let (down, up) = (new.down.checked_sub(old.down)?, new.up.checked_sub(old.up)?);
    (seconds > 0.0).then_some(Traffic { down: (down as f64 / seconds) as u64, up: (up as f64 / seconds) as u64 })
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
        let traffic = |down, up| Traffic { down, up };
        let at = Duration::from_secs;
        assert_eq!(speed((at(10), traffic(1000, 0)), (at(12), traffic(5000, 100))), Some(traffic(2000, 50)));
        assert_eq!(speed((at(10), traffic(1000, 0)), (at(12), traffic(10, 0))), None);
        assert_eq!(speed((at(10), traffic(1000, 0)), (at(10), traffic(1000, 0))), None);
    }

    #[test]
    fn remembers_what_is_hidden() {
        let mut hidden = Hidden::parse("disk,unknown,public");
        assert!(hidden.has(Part::Public) && hidden.has(Part::Disk) && !hidden.has(Part::Network));
        hidden.set(Part::Public, false);
        hidden.set(Part::Battery, true);
        hidden.set(Part::Battery, true);
        assert_eq!(hidden.text(), "disk,battery");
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
    fn reads_this_computer() {
        let mut monitor = connected("http://192.0.2.1");
        let hidden = Hidden::parse("public");
        monitor.links = Every::new(LINKS);
        monitor.tick(Duration::ZERO, &hidden);
        std::thread::sleep(Duration::from_millis(300));
        monitor.tick(FAST, &hidden);
        let lines = monitor.lines(&hidden);
        for label in ["CPU", "RAM", "Red", "Disco", "Encendido"] {
            let line = lines.iter().find(|line| line.label == label).unwrap_or_else(|| panic!("{label}: {lines:?}"));
            assert!(line.value != "…" && line.part <= 1.0, "{line:?}");
        }
    }
}
