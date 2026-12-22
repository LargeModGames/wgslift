//! Runs a function over many items on worker threads. A panic or a function that
//! never returns costs only its own item.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The parsers recurse, so deep shaders need a big stack.
const STACK: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<R> {
    Done(R),
    Panic(String),
    Timeout,
}

struct Shared<T, F> {
    items: Vec<T>,
    next: AtomicUsize,
    run: F,
}

/// The item that a worker has now, and when it started.
type Slot = Arc<Mutex<Option<(usize, Instant)>>>;

thread_local! {
    static PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Keeps the message of a caught panic instead of printing it.
pub fn catch_quietly() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() != Some("worker") {
            return default(info);
        }
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("no message");
        let at = info.location().map_or(String::new(), |l| {
            format!("{}:{}: ", l.file().replace('\\', "/"), l.line())
        });
        PANIC.with(|p| *p.borrow_mut() = format!("{at}{message}"));
    }));
}

/// Applies `run` to every item. The results are in the order of the items.
pub fn map<T, R, F>(items: Vec<T>, jobs: usize, limit: Duration, run: F) -> Vec<Outcome<R>>
where
    T: Send + Sync + 'static,
    R: Send + 'static,
    F: Fn(&T) -> R + Send + Sync + 'static,
{
    let count = items.len();
    let shared = Arc::new(Shared {
        items,
        next: AtomicUsize::new(0),
        run,
    });
    let (sender, receiver) = channel();
    let mut slots: Vec<Slot> = (0..jobs.clamp(1, count.max(1)))
        .map(|_| start(&shared, &sender))
        .collect();
    let mut results: Vec<Option<Outcome<R>>> = (0..count).map(|_| None).collect();
    let mut open = count;
    while open > 0 {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok((index, outcome)) => {
                let result: &mut Option<Outcome<R>> = &mut results[index];
                if result.is_none() {
                    *result = Some(outcome);
                    open -= 1;
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => unreachable!("this function has a sender"),
        }
        for slot in &mut slots {
            let late = slot
                .lock()
                .expect("no panic while locked")
                .filter(|(index, since)| since.elapsed() > limit && results[*index].is_none());
            if let Some((index, _)) = late {
                // A thread cannot be stopped: leave it and start another one.
                results[index] = Some(Outcome::Timeout);
                open -= 1;
                *slot = start(&shared, &sender);
            }
        }
    }
    results
        .into_iter()
        .map(|r| r.expect("every item has a result"))
        .collect()
}

fn start<T, R, F>(shared: &Arc<Shared<T, F>>, sender: &Sender<(usize, Outcome<R>)>) -> Slot
where
    T: Send + Sync + 'static,
    R: Send + 'static,
    F: Fn(&T) -> R + Send + Sync + 'static,
{
    let slot = Slot::default();
    let (shared, sender, own) = (shared.clone(), sender.clone(), slot.clone());
    std::thread::Builder::new()
        .name("worker".to_string())
        .stack_size(STACK)
        .spawn(move || {
            loop {
                let index = shared.next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = shared.items.get(index) else {
                    return;
                };
                *own.lock().expect("no panic while locked") = Some((index, Instant::now()));
                let outcome = match catch_unwind(AssertUnwindSafe(|| (shared.run)(item))) {
                    Ok(result) => Outcome::Done(result),
                    Err(_) => Outcome::Panic(PANIC.with(|p| p.take())),
                };
                *own.lock().expect("no panic while locked") = None;
                // `map` dropped the slot: this item was late and another thread runs.
                let replaced = Arc::strong_count(&own) == 1;
                if sender.send((index, outcome)).is_err() || replaced {
                    return;
                }
            }
        })
        .expect("start a worker thread");
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_and_a_hang_cost_one_item_each() {
        catch_quietly();
        let results = map(
            (0..20).collect(),
            2,
            Duration::from_millis(200),
            |n: &i32| match n {
                3 => panic!("three"),
                5..=7 => loop {
                    std::thread::sleep(Duration::from_secs(1));
                },
                n => n * 2,
            },
        );
        assert_eq!(results[4], Outcome::Done(8));
        assert!(matches!(&results[3], Outcome::Panic(m) if m.ends_with("three")));
        assert_eq!(results[6], Outcome::Timeout);
        assert_eq!(results[19], Outcome::Done(38));
        assert_eq!(results.len(), 20);
    }

    #[test]
    fn no_items() {
        assert!(map(Vec::<u8>::new(), 4, Duration::ZERO, |_| ()).is_empty());
    }
}
