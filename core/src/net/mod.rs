//! Work with the network. Nothing here knows about the screen: a tool starts a
//! [`Task`], looks at its state while it draws, and stops it by dropping it.

pub mod address;
pub mod dns;
pub mod http;
pub mod ping;
pub mod ports;
pub mod scan;
pub mod send;
pub mod wake;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub(crate) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells a task to end. Clones share the same state.
#[derive(Clone, Default)]
pub struct Stop(Arc<StopState>);

#[derive(Default)]
struct StopState {
    is_set: AtomicBool,
    actions: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl Stop {
    pub fn is_set(&self) -> bool {
        self.0.is_set.load(Ordering::SeqCst)
    }

    pub fn set(&self) {
        let actions = {
            let mut actions = lock(&self.0.actions);
            self.0.is_set.store(true, Ordering::SeqCst);
            std::mem::take(&mut *actions)
        };
        for action in actions {
            action();
        }
    }

    /// Runs `action` when it is set, or now if it already is. It is for closing
    /// what the task is waiting for.
    pub fn on_set(&self, action: impl FnOnce() + Send + 'static) {
        {
            let mut actions = lock(&self.0.actions);
            if !self.is_set() {
                return actions.push(Box::new(action));
            }
        }
        action();
    }

    /// Waits, less if it is set. Returns whether it was not.
    pub fn sleep(&self, time: Duration) -> bool {
        let end = Instant::now() + time;
        while !self.is_set() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
        false
    }
}

/// Tasks that have not ended, for the end of the application.
static RUNNING: Mutex<usize> = Mutex::new(0);
static ENDED: Condvar = Condvar::new();

/// Waits for the tasks of the tools that were closed, which delete what they left half done.
pub fn shut_down(timeout: Duration) {
    drop(ENDED.wait_timeout_while(lock(&RUNNING), timeout, |running| *running > 0));
}

struct Shared<S> {
    state: Mutex<S>,
    stop: Stop,
    is_done: AtomicBool,
}

/// Work in its own thread, whose state a screen can look at. Dropping it stops it.
pub struct Task<S>(Arc<Shared<S>>);

/// The same work, as the thread that does it sees it.
pub struct Handle<S>(Arc<Shared<S>>);

impl<S: Send + 'static> Task<S> {
    pub fn start(name: &str, state: S, work: impl FnOnce(&Handle<S>) + Send + 'static) -> Self {
        let shared = Arc::new(Shared { state: Mutex::new(state), stop: Stop::default(), is_done: AtomicBool::new(false) });
        let handle = Handle(shared.clone());
        *lock(&RUNNING) += 1;
        let run = move || {
            work(&handle);
            handle.0.is_done.store(true, Ordering::SeqCst);
            *lock(&RUNNING) -= 1;
            ENDED.notify_all();
        };
        if let Err(error) = std::thread::Builder::new().name(name.into()).spawn(run) {
            // Only without memory or threads.
            eprintln!("tools-slint: {name}: {error}");
            shared.is_done.store(true, Ordering::SeqCst);
            *lock(&RUNNING) -= 1;
        }
        Self(shared)
    }

    pub fn look<R>(&self, action: impl FnOnce(&mut S) -> R) -> R {
        action(&mut lock(&self.0.state))
    }

    pub fn is_done(&self) -> bool {
        self.0.is_done.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.0.stop.set();
    }

    pub fn stopper(&self) -> Stop {
        self.0.stop.clone()
    }
}

impl<S> Drop for Task<S> {
    fn drop(&mut self) {
        self.0.stop.set();
    }
}

impl<S> Handle<S> {
    pub fn update<R>(&self, action: impl FnOnce(&mut S) -> R) -> R {
        action(&mut lock(&self.0.state))
    }

    pub fn stop(&self) -> &Stop {
        &self.0.stop
    }
}

/// Runs `work` for each item in a few threads, until it ends or stops.
pub(crate) fn in_parallel<T: Sync>(items: &[T], threads: usize, stop: &Stop, work: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(items.len()) {
            scope.spawn(|| {
                while !stop.is_set()
                    && let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    work(item);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_stops_when_dropped() {
        let (send, receive) = std::sync::mpsc::channel();
        let task = Task::start("test", 0, move |handle| {
            handle.update(|state| *state = 5);
            assert!(!handle.stop().sleep(Duration::from_secs(20)));
            send.send(()).unwrap();
        });
        while task.look(|state| *state) != 5 {
            std::thread::yield_now();
        }
        assert!(!task.is_done());
        drop(task);
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn stopping_runs_its_actions_once() {
        let count = Arc::new(Mutex::new(0));
        let add = |count: &Arc<Mutex<i32>>| {
            let count = count.clone();
            move || *lock(&count) += 1
        };
        let stop = Stop::default();
        stop.on_set(add(&count));
        assert_eq!(*lock(&count), 0);
        stop.set();
        stop.set();
        stop.on_set(add(&count));
        assert_eq!(*lock(&count), 2);
    }

    #[test]
    fn works_in_parallel_on_every_item() {
        let sum = Mutex::new(0);
        in_parallel(&(1..=100).collect::<Vec<_>>(), 7, &Stop::default(), |item| *lock(&sum) += item);
        assert_eq!(sum.into_inner().unwrap(), 5050);
    }
}
