const ACTIVE_FRAME_MS: u64 = 34;
const ENVIRONMENT_POLL_MS: u64 = 1_000;
const CLOCK_DISCONTINUITY_MS: u64 = 120_000;
const RECOVERY_SNAPSHOT_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RuntimeDeadlines {
    pub(crate) planner_in_ms: Option<u64>,
    pub(crate) liveness_in_ms: Option<u64>,
    pub(crate) speech_in_ms: Option<u64>,
    pub(crate) bubble_in_ms: Option<u64>,
    pub(crate) snapshot_in_ms: Option<u64>,
    pub(crate) environment_in_ms: Option<u64>,
    pub(crate) hit_test_in_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeWork {
    pub(crate) wait_ms: u64,
    pub(crate) domain_due: bool,
    pub(crate) environment_due: bool,
    pub(crate) hit_test_due: bool,
}

impl RuntimeDeadlines {
    pub(crate) fn wait_ms(self, active_visual: bool, pointer_active: bool) -> u64 {
        if active_visual || pointer_active {
            return ACTIVE_FRAME_MS;
        }
        [
            self.planner_in_ms,
            self.liveness_in_ms,
            self.speech_in_ms,
            self.bubble_in_ms,
            self.snapshot_in_ms,
            self.environment_in_ms,
            self.hit_test_in_ms,
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(ENVIRONMENT_POLL_MS)
        .clamp(1, ENVIRONMENT_POLL_MS)
    }

    pub(crate) fn work_after_wait(self, active_visual: bool, pointer_active: bool) -> RuntimeWork {
        let wait_ms = self.wait_ms(active_visual, pointer_active);
        let deadline_due = |deadline: Option<u64>| deadline.is_some_and(|due| due <= wait_ms);
        RuntimeWork {
            wait_ms,
            domain_due: active_visual
                || [
                    self.planner_in_ms,
                    self.liveness_in_ms,
                    self.speech_in_ms,
                    self.bubble_in_ms,
                    self.snapshot_in_ms,
                ]
                .into_iter()
                .any(deadline_due),
            environment_due: deadline_due(self.environment_in_ms),
            hit_test_due: pointer_active || deadline_due(self.hit_test_in_ms),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct RuntimeClockGuard {
    previous_monotonic_ms: Option<u64>,
}

impl RuntimeClockGuard {
    pub(crate) fn observe(&mut self, monotonic_ms: u64) -> bool {
        let discontinuity = self
            .previous_monotonic_ms
            .is_some_and(|previous| monotonic_ms.saturating_sub(previous) > CLOCK_DISCONTINUITY_MS);
        self.previous_monotonic_ms = Some(monotonic_ms);
        discontinuity
    }
}

#[derive(Debug, Default)]
pub(crate) struct SnapshotEmissionGate {
    last_key: Option<String>,
    last_emitted_at_ms: Option<u64>,
}

impl SnapshotEmissionGate {
    pub(crate) fn should_emit(&mut self, key: String, now_ms: u64) -> bool {
        let changed = self.last_key.as_ref() != Some(&key);
        let recovery_due = self
            .last_emitted_at_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= RECOVERY_SNAPSHOT_MS);
        if !changed && !recovery_due {
            return false;
        }
        self.last_key = Some(key);
        self.last_emitted_at_ms = Some(now_ms);
        true
    }

    pub(crate) fn next_recovery_in_ms(&self, now_ms: u64) -> u64 {
        self.last_emitted_at_ms
            .map(|last| {
                last.saturating_add(RECOVERY_SNAPSHOT_MS)
                    .saturating_sub(now_ms)
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_wait_is_deadline_driven_and_never_runs_the_old_four_hz_loop() {
        assert_eq!(RuntimeDeadlines::default().wait_ms(false, false), 1_000);
        assert_eq!(
            RuntimeDeadlines {
                planner_in_ms: Some(280),
                ..Default::default()
            }
            .wait_ms(false, false),
            280
        );
        assert_eq!(
            RuntimeDeadlines {
                speech_in_ms: Some(0),
                ..Default::default()
            }
            .wait_ms(false, false),
            1
        );
        assert_eq!(RuntimeDeadlines::default().wait_ms(true, false), 34);
        assert_eq!(RuntimeDeadlines::default().wait_ms(false, true), 34);
    }

    #[test]
    fn frequent_hit_testing_does_not_run_domain_or_environment_work() {
        let work = RuntimeDeadlines {
            planner_in_ms: Some(500),
            environment_in_ms: Some(1_000),
            hit_test_in_ms: Some(50),
            ..Default::default()
        }
        .work_after_wait(false, false);

        assert_eq!(work.wait_ms, 50);
        assert!(work.hit_test_due);
        assert!(!work.domain_due);
        assert!(!work.environment_due);
    }

    #[test]
    fn a_large_resume_gap_starts_one_new_runtime_epoch() {
        let mut guard = RuntimeClockGuard::default();
        assert!(!guard.observe(1_000));
        assert!(!guard.observe(120_000));
        assert!(guard.observe(300_001));
        assert!(!guard.observe(300_035));
    }

    #[test]
    fn unchanged_snapshots_are_suppressed_but_periodic_recovery_remains() {
        let mut gate = SnapshotEmissionGate::default();
        assert!(gate.should_emit("idle".to_owned(), 1_000));
        assert!(!gate.should_emit("idle".to_owned(), 1_250));
        assert!(!gate.should_emit("idle".to_owned(), 29_999));
        assert!(gate.should_emit("idle".to_owned(), 31_000));
        assert!(gate.should_emit("walk:2".to_owned(), 31_001));
    }
}
