use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex},
};

/// Owns the three independent external-effect lanes. The domain layer can
/// submit owned commands, while adapters are only reachable from dedicated
/// workers through the blocking receive methods.
pub(crate) struct RuntimeEffectDispatcher<W, P, D> {
    window_motion: LatestLane<W>,
    persistence: SerialLane<P>,
    diagnostics: BoundedDiagnosticLane<D>,
}

impl<W, P, D> RuntimeEffectDispatcher<W, P, D> {
    pub(crate) fn new(diagnostic_capacity: usize) -> Self {
        Self {
            window_motion: LatestLane::new(),
            persistence: SerialLane::new(),
            diagnostics: BoundedDiagnosticLane::new(diagnostic_capacity),
        }
    }

    pub(crate) fn submit_motion(&self, effect: W) -> Option<W> {
        self.window_motion.submit(effect)
    }

    pub(crate) fn wait_motion(&self) -> W {
        self.window_motion.wait_take()
    }

    pub(crate) fn discard_pending_motion(&self) -> Option<W> {
        self.window_motion.take()
    }

    pub(crate) fn submit_persistence(&self, effect: P) {
        self.persistence.submit(effect);
    }

    pub(crate) fn wait_persistence(&self) -> P {
        self.persistence.wait_take()
    }

    pub(crate) fn submit_diagnostic(&self, effect: D, priority: DiagnosticPriority) -> bool {
        self.diagnostics.submit(effect, priority)
    }

    pub(crate) fn wait_diagnostic(&self) -> D {
        self.diagnostics.wait_take()
    }
}

pub(crate) struct LatestLane<T> {
    slot: Mutex<Option<T>>,
    ready: Condvar,
}

impl<T> LatestLane<T> {
    pub(crate) fn new() -> Self {
        Self {
            slot: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    pub(crate) fn submit(&self, value: T) -> Option<T> {
        let replaced = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(value);
        self.ready.notify_one();
        replaced
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    pub(crate) fn wait_take(&self) -> T {
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(value) = slot.take() {
                return value;
            }
            slot = self
                .ready
                .wait(slot)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

pub(crate) struct SerialLane<T> {
    queue: Mutex<VecDeque<T>>,
    ready: Condvar,
}

impl<T> SerialLane<T> {
    pub(crate) fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
        }
    }

    pub(crate) fn submit(&self, value: T) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(value);
        self.ready.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn take(&self) -> Option<T> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
    }

    pub(crate) fn wait_take(&self) -> T {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(value) = queue.pop_front() {
                return value;
            }
            queue = self
                .ready
                .wait(queue)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DiagnosticPriority {
    Low,
    Normal,
    High,
}

pub(crate) struct BoundedDiagnosticLane<T> {
    capacity: usize,
    queue: Mutex<VecDeque<(DiagnosticPriority, T)>>,
    ready: Condvar,
}

impl<T> BoundedDiagnosticLane<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            queue: Mutex::new(VecDeque::with_capacity(capacity.max(1))),
            ready: Condvar::new(),
        }
    }

    pub(crate) fn submit(&self, value: T, priority: DiagnosticPriority) -> bool {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if queue.len() == self.capacity {
            let Some(index) = queue
                .iter()
                .position(|(queued_priority, _)| *queued_priority < priority)
            else {
                return false;
            };
            queue.remove(index);
        }
        queue.push_back((priority, value));
        self.ready.notify_one();
        true
    }

    #[cfg(test)]
    pub(crate) fn take(&self) -> Option<T> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .map(|(_, value)| value)
    }

    pub(crate) fn wait_take(&self) -> T {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some((_, value)) = queue.pop_front() {
                return value;
            }
            queue = self
                .ready
                .wait(queue)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BoundedDiagnosticLane, DiagnosticPriority, LatestLane, RuntimeEffectDispatcher, SerialLane,
    };
    use std::{
        sync::{mpsc, Arc},
        thread,
    };

    #[test]
    fn effect_lanes_keep_latest_motion_fifo_persistence_and_bounded_diagnostics() {
        let motion = LatestLane::new();
        assert_eq!(motion.submit("x=100"), None);
        assert_eq!(motion.submit("x=120"), Some("x=100"));
        assert_eq!(motion.submit("x=140"), Some("x=120"));
        assert_eq!(motion.take(), Some("x=140"));
        assert_eq!(motion.take(), None);

        let persistence = SerialLane::new();
        persistence.submit("settings-1");
        persistence.submit("settings-2");
        assert_eq!(persistence.take(), Some("settings-1"));
        assert_eq!(persistence.take(), Some("settings-2"));

        let diagnostics = BoundedDiagnosticLane::new(2);
        assert!(diagnostics.submit("trace-1", DiagnosticPriority::Low));
        assert!(diagnostics.submit("trace-2", DiagnosticPriority::Low));
        assert!(diagnostics.submit("window-failed", DiagnosticPriority::High));
        assert_eq!(diagnostics.take(), Some("trace-2"));
        assert_eq!(diagnostics.take(), Some("window-failed"));
        assert_eq!(diagnostics.len(), 0);
    }

    #[test]
    fn slow_motion_execution_keeps_only_one_latest_pending_target() {
        let motion = Arc::new(LatestLane::new());
        let worker_lane = Arc::clone(&motion);
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let first = worker_lane.wait_take();
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            let second = worker_lane.wait_take();
            vec![first, second]
        });

        motion.submit("x=100");
        started_rx.recv().unwrap();
        motion.submit("x=120");
        motion.submit("x=140");
        release_tx.send(()).unwrap();

        assert_eq!(worker.join().unwrap(), vec!["x=100", "x=140"]);
    }

    #[test]
    fn serial_worker_wakes_and_preserves_submission_order() {
        let persistence = Arc::new(SerialLane::new());
        let worker_lane = Arc::clone(&persistence);
        let worker = thread::spawn(move || vec![worker_lane.wait_take(), worker_lane.wait_take()]);

        persistence.submit("settings-1");
        persistence.submit("settings-2");

        assert_eq!(worker.join().unwrap(), vec!["settings-1", "settings-2"]);
    }

    #[test]
    fn diagnostic_worker_wakes_without_blocking_the_submitter() {
        let diagnostics = Arc::new(BoundedDiagnosticLane::new(2));
        let worker_lane = Arc::clone(&diagnostics);
        let worker = thread::spawn(move || worker_lane.wait_take());

        assert!(diagnostics.submit("window-failed", DiagnosticPriority::High));

        assert_eq!(worker.join().unwrap(), "window-failed");
    }

    #[test]
    fn slow_persistence_worker_does_not_delay_latest_motion_lane() {
        let persistence = Arc::new(SerialLane::new());
        let motion = LatestLane::new();
        let worker_lane = Arc::clone(&persistence);
        let (save_started_tx, save_started_rx) = mpsc::channel();
        let (release_save_tx, release_save_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            assert_eq!(worker_lane.wait_take(), "settings-1");
            save_started_tx.send(()).unwrap();
            release_save_rx.recv().unwrap();
        });

        persistence.submit("settings-1");
        save_started_rx.recv().unwrap();
        motion.submit("x=200");

        assert_eq!(motion.take(), Some("x=200"));
        release_save_tx.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn dispatcher_keeps_effect_classes_on_independent_lanes() {
        let dispatcher = RuntimeEffectDispatcher::new(2);

        dispatcher.submit_persistence("settings-1");
        dispatcher.submit_motion("x=100");
        dispatcher.submit_motion("x=140");
        assert!(dispatcher.submit_diagnostic("trace", DiagnosticPriority::Low));

        assert_eq!(dispatcher.wait_motion(), "x=140");
        assert_eq!(dispatcher.wait_persistence(), "settings-1");
        assert_eq!(dispatcher.wait_diagnostic(), "trace");
    }
}
