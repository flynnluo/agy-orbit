//! Bounded, zero-polling-wakeup ring-buffer event log shared across MCP App backends.

use crate::transport::CancelToken;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

struct RingInner<T> {
    seq: u64,
    entries: VecDeque<(u64, T)>,
}

pub struct RingEventLog<T> {
    inner: Mutex<RingInner<T>>,
    cv: Arc<Condvar>,
    limit: usize,
}

impl<T: Clone> RingEventLog<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            inner: Mutex::new(RingInner {
                seq: 0,
                entries: VecDeque::new(),
            }),
            cv: Arc::new(Condvar::new()),
            limit: limit.max(1),
        }
    }

    pub fn push_with<F: FnOnce(u64) -> T>(&self, build: F) -> u64 {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let seq = g.seq;
        let item = build(seq);
        g.entries.push_back((seq, item));
        while g.entries.len() > self.limit {
            g.entries.pop_front();
        }
        drop(g);
        self.cv.notify_all();
        seq
    }

    pub fn snapshot_since<P: Fn(&T) -> bool>(&self, cursor: u64, pred: P) -> (u64, bool, Vec<T>) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let oldest = g.entries.front().map_or(g.seq + 1, |(s, _)| *s);
        let reset = cursor > 0 && (cursor > g.seq || cursor + 1 < oldest);
        if reset {
            return (g.seq, true, Vec::new());
        }
        let items = g
            .entries
            .iter()
            .filter(|(s, item)| *s > cursor && pred(item))
            .map(|(_, item)| item.clone())
            .collect();
        (g.seq, false, items)
    }

    /// Blocks until `seq > cursor`, `cancel` fires, `stop` becomes true, or `timeout` elapses.
    /// Zero periodic wakeups when idle.
    pub fn wait_for_change(
        &self,
        cursor: u64,
        timeout: Duration,
        cancel: Option<&CancelToken>,
        stop: Option<&AtomicBool>,
    ) {
        if timeout.is_zero() {
            return;
        }
        let _guard = cancel.map(|c| c.register_condvar(&self.cv));
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.seq > cursor
            || cancel.is_some_and(CancelToken::is_cancelled)
            || stop.is_some_and(|s| s.load(Ordering::SeqCst))
        {
            return;
        }
        let _ = self.cv.wait_timeout(g, timeout);
    }

    pub fn wake_all(&self) {
        self.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn ring_evicts_oldest_and_signals_reset() {
        let log: RingEventLog<u64> = RingEventLog::new(3);
        for i in 1..=5 {
            log.push_with(|_| i);
        }
        let (seq, reset, items) = log.snapshot_since(2, |_| true);
        assert_eq!(seq, 5);
        assert!(!reset);
        assert_eq!(items, vec![3, 4, 5]);

        let (seq_old, reset_old, items_old) = log.snapshot_since(1, |_| true);
        assert_eq!(seq_old, 5);
        assert!(reset_old);
        assert!(items_old.is_empty());

        let (_, reset_future, _) = log.snapshot_since(99, |_| true);
        assert!(reset_future);
    }

    #[test]
    fn wait_for_change_wakes_immediately_on_cancel() {
        let log = Arc::new(RingEventLog::<u64>::new(8));
        let cancel = CancelToken::default();
        let c_bg = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            c_bg.cancel();
        });
        let t0 = Instant::now();
        log.wait_for_change(0, Duration::from_secs(10), Some(&cancel), None);
        assert!(
            t0.elapsed() < Duration::from_millis(250),
            "expected instant wakeup on cancel, took {:?}",
            t0.elapsed()
        );
    }
}
