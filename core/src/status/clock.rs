//! When to read and when to ask. The time always comes from outside, so tests can give any.

use std::time::Duration;

/// The first time, and then once in each period.
#[derive(Debug)]
pub struct Every {
    period: Duration,
    last: Option<Duration>,
}

impl Every {
    pub fn new(period: Duration) -> Self {
        Self { period, last: None }
    }

    #[cfg(test)]
    pub fn never() -> Self {
        Self { period: Duration::MAX, last: Some(Duration::ZERO) }
    }

    /// A timer can come a little early.
    pub fn is_due(&mut self, now: Duration) -> bool {
        const MARGIN: Duration = Duration::from_millis(200);
        let is_due = self.last.is_none_or(|last| now.saturating_sub(last) + MARGIN >= self.period);
        if is_due {
            self.last = Some(now);
        }
        is_due
    }
}

/// When to ask an outside service again.
#[derive(Debug, Default)]
pub struct Question {
    last: Option<Duration>,
    failures: usize,
    /// The network is another one, or the window opened.
    has_changed: bool,
}

/// However often the network changes.
const SOON: Duration = Duration::from_secs(60);
const LATER: Duration = Duration::from_secs(30 * 60);
const AFTER_FAILURE: [Duration; 3] = [SOON, Duration::from_secs(5 * 60), Duration::from_secs(15 * 60)];

impl Question {
    pub fn change(&mut self) {
        self.has_changed = true;
        self.failures = 0;
    }

    pub fn is_due(&self, now: Duration) -> bool {
        let Some(last) = self.last else { return true };
        let wait = match self.failures {
            _ if self.has_changed => SOON,
            0 => LATER,
            failures => AFTER_FAILURE.get(failures - 1).copied().unwrap_or(LATER),
        };
        now.saturating_sub(last) >= wait
    }

    pub fn asked(&mut self, now: Duration) {
        self.last = Some(now);
        self.has_changed = false;
    }

    pub fn answered(&mut self, is_good: bool) {
        self.failures = if is_good { 0 } else { self.failures + 1 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: f64) -> Duration {
        Duration::from_secs_f64(minutes * 60.0)
    }

    /// Minutes in which it asks, looking every two seconds.
    fn asks(question: &mut Question, until: f64, is_good: bool, change: impl Fn(u64) -> bool) -> Vec<f64> {
        let mut out = Vec::new();
        for second in (0..=(until * 60.0) as u64).step_by(2) {
            if change(second) {
                question.change();
            }
            let now = Duration::from_secs(second);
            if question.is_due(now) {
                question.asked(now);
                question.answered(is_good);
                out.push(second as f64 / 60.0);
            }
        }
        out
    }

    #[test]
    fn reads_once_in_each_period() {
        let mut every = Every::new(Duration::from_secs(2));
        let due: Vec<bool> = [0, 1000, 1990, 3000, 3985, 9000, 9100].map(|time| every.is_due(Duration::from_millis(time))).into();
        assert_eq!(due, [true, false, true, false, true, true, false]);
    }

    #[test]
    fn asks_every_half_hour() {
        assert_eq!(asks(&mut Question::default(), 95.0, true, |_| false), [0.0, 30.0, 60.0, 90.0]);
    }

    #[test]
    fn asks_less_and_less_when_it_fails() {
        assert_eq!(asks(&mut Question::default(), 85.0, false, |_| false), [0.0, 1.0, 6.0, 21.0, 51.0, 81.0]);
    }

    #[test]
    fn asks_when_the_network_changes_but_not_all_the_time() {
        assert_eq!(asks(&mut Question::default(), 45.0, true, |second| second == 600), [0.0, 10.0, 40.0]);
        // One that comes and goes without end.
        assert_eq!(asks(&mut Question::default(), 3.0, true, |_| true), [0.0, 1.0, 2.0, 3.0]);
        // After a failure, another network is worth trying soon.
        let mut question = Question::default();
        question.asked(at(0.0));
        for _ in 0..5 {
            question.answered(false);
        }
        assert!(!question.is_due(at(20.0)));
        question.change();
        assert!(question.is_due(at(20.0)));
    }
}
