//! How a bar that keeps dying is started again.

use crate::bar::{BAR, end_hung_bar};
use crate::quiet;
use crate::shell::find_exe;
use std::time::{Duration, Instant};
use winrust_common::shell_log as log;

/// The starts of a bar that died or hangs, for both watchdogs. They never stop: without the bar there is no desktop, and
/// Explorer is not the shell to fall back on.
pub(crate) struct Restarts {
    /// In a row: a bar that stayed up 2 minutes since its last start begins a new count.
    count: u32,
    last: Instant,
}

impl Restarts {
    pub(crate) fn new() -> Self {
        Self { count: 0, last: Instant::now() }
    }

    fn due(&self, now: Instant) -> bool {
        now.duration_since(self.last) >= winrust_common::arasaka::restart_wait(self.count)
    }

    /// No start since the bar has been up for good.
    pub(crate) fn settled(&self, now: Instant) -> bool {
        self.count == 0 || now.duration_since(self.last) > Duration::from_secs(120)
    }

    fn count(&mut self, now: Instant) {
        if self.settled(now) { self.count = 0; }
        self.count += 1;
        self.last = now;
    }

    /// Starts a new bar in place of a dead or hung one, unless it is too soon: true when it was tried.
    pub(crate) fn retry(&mut self) -> bool {
        let now = Instant::now();
        if !self.due(now) { return false; }
        self.count(now);
        end_hung_bar();
        let started = quiet(find_exe(BAR)).spawn().map(|_| ());
        log(&format!("bar down, start {} in a row -> {started:?}", self.count));
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn a_bar_that_keeps_dying_is_started_again_for_ever() {
        let t0 = std::time::Instant::now();
        let (mut r, mut now) = (super::Restarts { count: 0, last: t0 }, t0);
        let mut waits = vec![];
        for _ in 0..8 {
            let from = now;
            while !r.due(now) { now += Duration::from_secs(1); }
            waits.push((now - from).as_secs());
            r.count(now);
        }
        assert_eq!(waits, [0, 0, 0, 10, 20, 40, 60, 60]);
        // one that stayed up more than 2 minutes begins a new count
        assert!(!r.settled(now + Duration::from_secs(119)));
        r.count(now + Duration::from_secs(121));
        assert_eq!(r.count, 1);
    }
}
