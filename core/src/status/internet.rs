//! How fast the connection downloads. It is only measured when the user asks.

use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::net::{Stop, http};

/// It answers with as many bytes as it is asked for, and refuses 100 MB or more.
pub const SERVICE: &str = "https://speed.cloudflare.com/__down?bytes=90000000";

const TIME: Duration = Duration::from_secs(5);
/// With what it takes to connect. A connection that stalls ends here.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Connections start slowly, whatever their speed.
const START: Duration = Duration::from_secs(1);
/// Less than this says nothing.
const LEAST: Duration = Duration::from_millis(100);

/// What has come, and when.
#[derive(Debug, Default)]
struct Meter {
    total: u64,
    /// The first data, and the first after the slow start, each with the total until then.
    first: Option<(Duration, u64)>,
    steady: Option<(Duration, u64)>,
}

impl Meter {
    fn add(&mut self, now: Duration, count: usize) {
        self.total += count as u64;
        let (first, _) = *self.first.get_or_insert((now, self.total));
        if self.steady.is_none() && now - first >= START {
            self.steady = Some((now, self.total));
        }
    }

    /// Bits in a second.
    fn speed(&self, now: Duration) -> Option<u64> {
        let since = |(start, before): (Duration, u64), least: Duration| {
            let time = now.checked_sub(start).filter(|&time| time >= least)?;
            Some(((self.total - before) as f64 * 8.0 / time.as_secs_f64()) as u64)
        };
        // A fast connection can end before the slow start does.
        self.steady.and_then(|steady| since(steady, START)).or_else(|| since(self.first?, LEAST))
    }

    fn is_enough(&self, now: Duration) -> bool {
        self.first.is_some_and(|(first, _)| now - first >= TIME)
    }
}

/// Downloads for a few seconds without keeping anything. `tell` gets the speed until then, in
/// bits in a second.
pub fn measure(url: &str, stop: &Stop, tell: &dyn Fn(u64)) -> Result<u64> {
    let mut meter = Meter::default();
    let start = Instant::now();
    let response = http::receive(&http::Request { timeout: TIMEOUT, ..http::Request::get(url) }, stop, &mut |data| {
        let now = start.elapsed();
        meter.add(now, data.len());
        if let Some(speed) = meter.speed(now) {
            tell(speed);
        }
        !meter.is_enough(now)
    })?;
    if response.status != 200 {
        return Err(Error::new("El servicio respondió otra cosa. Prueba más tarde"));
    }
    if response.cut == Some(http::Cut::Broken) {
        return Err(Error::new("Se cortó la conexión"));
    }
    meter.speed(start.elapsed()).ok_or_else(|| Error::new("No llegó lo suficiente para medir"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::http::tests::serve;
    use std::cell::Cell;
    use std::io::Write;

    fn at(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn leaves_out_the_slow_start() {
        let mut meter = Meter::default();
        assert_eq!(meter.speed(at(500)), None);
        meter.add(at(2000), 1000);
        assert_eq!(meter.speed(at(2050)), None);
        // 1000 bytes in half a second, without those that opened the way.
        meter.add(at(2500), 1000);
        assert_eq!(meter.speed(at(2500)), Some(16_000));
        meter.add(at(3000), 0);
        for step in 1..=8 {
            meter.add(at(3000 + step * 500), 50_000);
        }
        assert_eq!(meter.speed(at(7000)), Some(800_000));
        // Waiting for more counts too.
        assert_eq!(meter.speed(at(11_000)), Some(400_000));
        assert!(!meter.is_enough(at(6999)) && meter.is_enough(at(7000)));
    }

    #[test]
    fn measures_what_comes() {
        let url = serve(|_, stream| {
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 500000\r\n\r\n").unwrap();
            for _ in 0..10 {
                stream.write_all(&[0; 50_000]).unwrap();
                std::thread::sleep(at(50));
            }
        });
        let told = Cell::new(0);
        let speed = measure(&url, &Stop::default(), &|speed| told.set(speed)).unwrap();
        // 8 Mb/s at most, and less in a busy computer.
        assert!((500_000..12_000_000).contains(&speed) && told.get() > 0, "{speed}");
    }

    #[test]
    fn does_not_believe_what_is_not_a_download() {
        let answer = |text: &'static str| {
            let url = serve(move |_, stream| write!(stream, "HTTP/1.1 {text}").unwrap());
            measure(&url, &Stop::default(), &|_| {}).unwrap_err().message
        };
        assert!(answer("403 Forbidden\r\nContent-Length: 1\r\n\r\nx").contains("otra cosa"));
        assert!(answer("200 OK\r\nContent-Length: 1\r\n\r\nx").contains("suficiente"));
        assert!(answer("200 OK\r\nContent-Length: 10\r\n\r\nx").contains("cortó"));
    }
}
