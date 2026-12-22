//! How long the title's storage reads wait for a worker, in every build: one
//! line at most every five seconds, written by a worker between two reads.
//! `stats` splits the time further in diagnostics builds.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(5);
/// A read that waited this long is late for a title at 30 to 60 frames a second.
const LATE: Duration = Duration::from_millis(50);

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Window {
    reads: u64,
    bytes: u64,
    late: u64,
    max_wait: Duration,
    max_run: Duration,
    max_waiting: usize,
}

impl Window {
    fn add(&mut self, bytes: u64, waited: Duration, ran: Duration, waiting: usize) {
        self.reads += 1;
        self.bytes += bytes;
        self.late += u64::from(waited >= LATE);
        self.max_wait = self.max_wait.max(waited);
        self.max_run = self.max_run.max(ran);
        self.max_waiting = self.max_waiting.max(waiting);
    }
}

static WINDOW: Mutex<(Option<Instant>, Window)> = Mutex::new((None, Window {
    reads: 0, bytes: 0, late: 0, max_wait: Duration::ZERO, max_run: Duration::ZERO, max_waiting: 0,
}));

/// A read that ran for `ran` after waiting for `waited`, with `waiting` reads
/// queued when it was taken. Called without the scheduler's lock.
pub(super) fn ran(bytes: u64, waited: Duration, ran: Duration, waiting: usize) {
    let (span, window) = {
        let mut held = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let (since, window) = &mut *held;
        window.add(bytes, waited, ran, waiting);
        let span = since.get_or_insert_with(Instant::now).elapsed();
        if span < EVERY {
            return;
        }
        *since = Some(Instant::now());
        (span, std::mem::take(window))
    };
    tracing::info!(
        window_ms = span.as_millis() as u64,
        reads = window.reads,
        mb = window.bytes >> 20,
        waited_ge_50ms = window.late,
        max_wait_ms = window.max_wait.as_millis() as u64,
        max_run_ms = window.max_run.as_millis() as u64,
        max_waiting = window.max_waiting,
        "dstorage: reads since last report"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_counts_late_reads_and_keeps_the_worst() {
        let ms = Duration::from_millis;
        let mut window = Window::default();
        window.add(1000, ms(49), ms(7), 3);
        window.add(500, ms(50), ms(2), 9);
        assert_eq!(window, Window {
            reads: 2, bytes: 1500, late: 1, max_wait: ms(50), max_run: ms(7), max_waiting: 9,
        });
    }
}
