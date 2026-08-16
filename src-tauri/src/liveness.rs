use crate::{
    behavior::RandomSource,
    model::RhythmPreset,
    runtime_protocol::{
        InPlaceActionDirectiveV3, InPlaceActionObservationV3, InPlaceActionSourceV3,
        InPlaceActionV3, InPlacePlaybackV3, RUNTIME_PROTOCOL_VERSION,
    },
};

const STARTUP_MIN_MS: u64 = 1_000;
const STARTUP_MAX_MS: u64 = 9_000;
const MICRO_ACTION_MAX_DURATION_MS: u64 = 800;
const FULL_ACTION_MIN_INTERVAL_MS: u64 = 20 * 60_000;
const FULL_ACTION_MAX_INTERVAL_MS: u64 = 40 * 60_000;
const MAX_CONTINUOUS_CLOCK_STEP_MS: u64 = 5 * 60_000;

pub(crate) trait LivenessRandom {
    fn range(&mut self, min: u64, max: u64) -> u64;
}

impl<T: RandomSource> LivenessRandom for T {
    fn range(&mut self, min: u64, max: u64) -> u64 {
        RandomSource::range(self, min, max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActionAvailability {
    pub(crate) pointer_active: bool,
    pub(crate) dragging: bool,
    pub(crate) motion_active: bool,
    pub(crate) bubble_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InteractionAction {
    SingleClick,
    RepeatedClick,
    Hover,
    Petting,
}

impl ActionAvailability {
    pub(crate) const fn available() -> Self {
        Self {
            pointer_active: false,
            dragging: false,
            motion_active: false,
            bubble_visible: false,
        }
    }

    fn allows_action(self) -> bool {
        !self.pointer_active && !self.dragging && !self.motion_active
    }
}

pub(crate) struct LivenessScheduler<R> {
    rng: R,
    visible: bool,
    visible_session_epoch: u64,
    next_due_at_ms: Option<u64>,
    next_full_due_at_ms: Option<u64>,
    active: Option<ActiveAction>,
    next_directive_id: u64,
    next_sequence: u64,
    last_observation_sequence: u64,
    rhythm: RhythmPreset,
    revision: u64,
    last_now_ms: Option<u64>,
    disabled_actions: Vec<InPlaceActionV3>,
}

struct ActiveAction {
    directive: InPlaceActionDirectiveV3,
    expires_at_ms: u64,
}

impl<R: LivenessRandom> LivenessScheduler<R> {
    pub(crate) fn new(rng: R) -> Self {
        Self {
            rng,
            visible: false,
            visible_session_epoch: 0,
            next_due_at_ms: None,
            next_full_due_at_ms: None,
            active: None,
            next_directive_id: 1,
            next_sequence: 1,
            last_observation_sequence: 0,
            rhythm: RhythmPreset::Default,
            revision: 0,
            last_now_ms: None,
            disabled_actions: Vec::new(),
        }
    }

    pub(crate) fn sync_visibility(&mut self, visible: bool, now_ms: u64, rhythm: RhythmPreset) {
        self.rhythm = rhythm;
        if self.clock_discontinuity(now_ms) {
            self.last_now_ms = Some(now_ms);
            if self.visible && visible {
                self.start_visible_session(now_ms);
                return;
            }
        } else {
            self.last_now_ms = Some(now_ms);
        }
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        self.active = None;
        self.revision = self.revision.saturating_add(1);
        if visible {
            self.start_visible_session(now_ms);
        } else {
            self.next_due_at_ms = None;
            self.next_full_due_at_ms = None;
        }
    }

    /// Rebuilds the liveness epoch when the runtime's single clock guard has
    /// already classified a suspend/resume discontinuity. Keeping this
    /// explicit prevents the planner, speech, and liveness schedulers from
    /// using different recovery thresholds.
    pub(crate) fn recover_from_clock_discontinuity(&mut self, now_ms: u64) -> bool {
        if self.last_now_ms.is_some_and(|last| now_ms <= last) {
            return false;
        }
        self.last_now_ms = Some(now_ms);
        if !self.visible {
            return false;
        }
        self.start_visible_session(now_ms);
        true
    }

    pub(crate) fn tick(
        &mut self,
        now_ms: u64,
        availability: ActionAvailability,
    ) -> Option<InPlaceActionDirectiveV3> {
        if self.refresh_clock(now_ms) {
            return None;
        }
        if !self.visible {
            return None;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| now_ms >= active.expires_at_ms)
        {
            self.active = None;
            self.schedule_next(now_ms);
            self.revision = self.revision.saturating_add(1);
        }
        if self.active.is_some() || !availability.allows_action() {
            return None;
        }

        let full_due = self.next_full_due_at_ms.is_some_and(|due| now_ms >= due);
        if full_due && !availability.bubble_visible {
            return self.start_full_action(now_ms);
        }
        if self.next_due_at_ms.is_none_or(|due| now_ms < due) {
            return None;
        }
        if self.is_disabled(InPlaceActionV3::Breath) {
            self.schedule_next(now_ms);
            return None;
        }

        let directive = InPlaceActionDirectiveV3 {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            sequence: self.next_sequence,
            id: self.next_directive_id,
            visible_session_epoch: self.visible_session_epoch,
            action: InPlaceActionV3::Breath,
            source: InPlaceActionSourceV3::Liveness,
            playback: InPlacePlaybackV3::OneShot,
            max_duration_ms: MICRO_ACTION_MAX_DURATION_MS,
        };
        self.next_directive_id = self.next_directive_id.saturating_add(1);
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.next_due_at_ms = None;
        self.active = Some(ActiveAction {
            directive: directive.clone(),
            expires_at_ms: now_ms.saturating_add(MICRO_ACTION_MAX_DURATION_MS),
        });
        self.revision = self.revision.saturating_add(1);
        Some(directive)
    }

    pub(crate) fn react(
        &mut self,
        now_ms: u64,
        interaction: InteractionAction,
        availability: ActionAvailability,
    ) -> Option<InPlaceActionDirectiveV3> {
        if self.refresh_clock(now_ms) {
            return None;
        }
        if !self.visible || !availability.allows_action() {
            return None;
        }
        let action = match interaction {
            InteractionAction::SingleClick => InPlaceActionV3::HeadTilt,
            InteractionAction::RepeatedClick => InPlaceActionV3::EarsBack,
            InteractionAction::Hover => InPlaceActionV3::EarFlick,
            InteractionAction::Petting => InPlaceActionV3::Relax,
        };
        if self.is_disabled(action) {
            return None;
        }
        if self.active.as_ref().is_some_and(|active| {
            matches!(active.directive.source, InPlaceActionSourceV3::Interaction)
        }) {
            return None;
        }
        self.active = None;
        let directive = InPlaceActionDirectiveV3 {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            sequence: self.next_sequence,
            id: self.next_directive_id,
            visible_session_epoch: self.visible_session_epoch,
            action,
            source: InPlaceActionSourceV3::Interaction,
            playback: InPlacePlaybackV3::OneShot,
            max_duration_ms: 1_200,
        };
        self.next_directive_id = self.next_directive_id.saturating_add(1);
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.next_due_at_ms = None;
        self.active = Some(ActiveAction {
            directive: directive.clone(),
            expires_at_ms: now_ms.saturating_add(directive.max_duration_ms),
        });
        self.revision = self.revision.saturating_add(1);
        Some(directive)
    }

    pub(crate) fn observe(
        &mut self,
        now_ms: u64,
        observation: &InPlaceActionObservationV3,
    ) -> bool {
        if observation.sequence <= self.last_observation_sequence {
            return false;
        }
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        if observation.directive_id != active.directive.id {
            return false;
        }
        self.last_observation_sequence = observation.sequence;
        let failed_action = matches!(
            observation.result,
            crate::runtime_protocol::InPlaceActionResultV3::Failed
        )
        .then_some(active.directive.action);
        self.active = None;
        if let Some(action) = failed_action {
            self.disable(action);
        }
        self.schedule_next(now_ms);
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub(crate) fn has_active_action(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn cancel_for_priority(&mut self, now_ms: u64) -> bool {
        if self.active.take().is_none() {
            return false;
        }
        self.schedule_next(now_ms);
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub(crate) fn active_action(&self, now_ms: u64) -> Option<InPlaceActionDirectiveV3> {
        self.active.as_ref().and_then(|active| {
            let remaining = active.expires_at_ms.saturating_sub(now_ms);
            (remaining >= 100).then(|| active.directive.clone())
        })
    }

    pub(crate) fn active_action_remaining_ms(&self, now_ms: u64) -> Option<u64> {
        self.active
            .as_ref()
            .map(|active| active.expires_at_ms.saturating_sub(now_ms))
            .filter(|remaining| *remaining >= 100)
    }

    pub(crate) fn visible_session_epoch(&self) -> u64 {
        self.visible_session_epoch
    }

    pub(crate) fn next_deadline_ms(&self) -> Option<u64> {
        [
            self.active.as_ref().map(|active| active.expires_at_ms),
            self.next_due_at_ms,
            self.next_full_due_at_ms,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    #[cfg(test)]
    fn next_full_due_for_test(&self) -> u64 {
        self.next_full_due_at_ms.expect("full action deadline")
    }

    fn schedule_next(&mut self, now_ms: u64) {
        let (min, max) = match self.rhythm {
            RhythmPreset::Calm => (45_000, 90_000),
            RhythmPreset::Default => (25_000, 60_000),
            RhythmPreset::Lively => (15_000, 40_000),
        };
        self.next_due_at_ms = Some(now_ms.saturating_add(self.rng.range(min, max)));
    }

    fn schedule_next_full(&mut self, now_ms: u64) {
        self.next_full_due_at_ms = Some(
            now_ms.saturating_add(
                self.rng
                    .range(FULL_ACTION_MIN_INTERVAL_MS, FULL_ACTION_MAX_INTERVAL_MS),
            ),
        );
    }

    fn start_visible_session(&mut self, now_ms: u64) {
        self.visible_session_epoch = self.visible_session_epoch.saturating_add(1).max(1);
        self.active = None;
        self.next_due_at_ms =
            Some(now_ms.saturating_add(self.rng.range(STARTUP_MIN_MS, STARTUP_MAX_MS)));
        self.schedule_next_full(now_ms);
        self.revision = self.revision.saturating_add(1);
    }

    fn start_full_action(&mut self, now_ms: u64) -> Option<InPlaceActionDirectiveV3> {
        let candidates = [
            InPlaceActionV3::Stretch,
            InPlaceActionV3::Sit,
            InPlaceActionV3::ShortSleep,
        ];
        let available: Vec<_> = candidates
            .into_iter()
            .filter(|action| !self.is_disabled(*action))
            .collect();
        self.schedule_next_full(now_ms);
        if available.is_empty() {
            return None;
        }
        let index = self.rng.range(0, available.len().saturating_sub(1) as u64) as usize;
        let action = available[index.min(available.len() - 1)];
        let max_duration_ms = match action {
            InPlaceActionV3::Stretch => 2_000,
            InPlaceActionV3::Sit => 3_000,
            InPlaceActionV3::ShortSleep => 8_000,
            _ => unreachable!("full action candidates are closed"),
        };
        let directive = InPlaceActionDirectiveV3 {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            sequence: self.next_sequence,
            id: self.next_directive_id,
            visible_session_epoch: self.visible_session_epoch,
            action,
            source: InPlaceActionSourceV3::Liveness,
            playback: InPlacePlaybackV3::OneShot,
            max_duration_ms,
        };
        self.next_directive_id = self.next_directive_id.saturating_add(1);
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.active = Some(ActiveAction {
            directive: directive.clone(),
            expires_at_ms: now_ms.saturating_add(max_duration_ms),
        });
        self.revision = self.revision.saturating_add(1);
        Some(directive)
    }

    fn clock_discontinuity(&self, now_ms: u64) -> bool {
        self.last_now_ms.is_some_and(|last| {
            now_ms < last || now_ms.saturating_sub(last) > MAX_CONTINUOUS_CLOCK_STEP_MS
        })
    }

    fn refresh_clock(&mut self, now_ms: u64) -> bool {
        let discontinuity = self.clock_discontinuity(now_ms);
        self.last_now_ms = Some(now_ms);
        if discontinuity && self.visible {
            self.start_visible_session(now_ms);
            true
        } else {
            false
        }
    }

    fn is_disabled(&self, action: InPlaceActionV3) -> bool {
        self.disabled_actions.contains(&action)
    }

    fn disable(&mut self, action: InPlaceActionV3) {
        if !self.is_disabled(action) {
            self.disabled_actions.push(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionAvailability, LivenessRandom, LivenessScheduler};
    use crate::{
        model::RhythmPreset,
        runtime_protocol::{InPlaceActionObservationV3, InPlaceActionResultV3},
    };

    struct SequenceRng(std::collections::VecDeque<u64>);

    impl SequenceRng {
        fn new(values: impl IntoIterator<Item = u64>) -> Self {
            Self(values.into_iter().collect())
        }
    }

    impl LivenessRandom for SequenceRng {
        fn range(&mut self, min: u64, max: u64) -> u64 {
            self.0.pop_front().unwrap_or(min).clamp(min, max)
        }
    }

    fn completed(sequence: u64, directive_id: u64) -> InPlaceActionObservationV3 {
        InPlaceActionObservationV3 {
            protocol_version: 3,
            sequence,
            directive_id,
            result: InPlaceActionResultV3::Completed,
        }
    }

    #[test]
    fn visible_session_emits_a_life_sign_within_ten_seconds() {
        let mut scheduler = LivenessScheduler::new(SequenceRng::new([9_000]));
        scheduler.sync_visibility(true, 1_000, RhythmPreset::Default);

        assert!(scheduler
            .tick(9_999, ActionAvailability::available())
            .is_none());
        let directive = scheduler
            .tick(10_000, ActionAvailability::available())
            .expect("startup life sign");

        assert_eq!(directive.visible_session_epoch, 1);
        assert_eq!(directive.max_duration_ms, 800);
    }

    #[test]
    fn hidden_resume_starts_a_new_epoch_and_rejects_old_completion() {
        let mut scheduler = LivenessScheduler::new(SequenceRng::new([1_000, 1_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let old = scheduler
            .tick(1_000, ActionAvailability::available())
            .expect("first session action");
        scheduler.sync_visibility(false, 1_100, RhythmPreset::Default);
        scheduler.sync_visibility(true, 2_000, RhythmPreset::Default);
        let current = scheduler
            .tick(3_000, ActionAvailability::available())
            .expect("resumed action");

        assert_eq!(current.visible_session_epoch, old.visible_session_epoch + 1);
        assert!(!scheduler.observe(3_100, &completed(1, old.id)));
        assert!(scheduler.has_active_action());
    }

    #[test]
    fn pointer_drag_and_motion_each_suppress_a_due_action() {
        let blocked = [
            ActionAvailability {
                pointer_active: true,
                ..ActionAvailability::available()
            },
            ActionAvailability {
                dragging: true,
                ..ActionAvailability::available()
            },
            ActionAvailability {
                motion_active: true,
                ..ActionAvailability::available()
            },
        ];
        for availability in blocked {
            let mut scheduler = LivenessScheduler::new(SequenceRng::new([1_000]));
            scheduler.sync_visibility(true, 0, RhythmPreset::Default);
            assert!(scheduler.tick(1_000, availability).is_none());
            assert!(scheduler
                .tick(1_001, ActionAvailability::available())
                .is_some());
        }
    }

    #[test]
    fn rhythm_controls_the_next_micro_action_interval() {
        for (rhythm, expected_delay) in [
            (RhythmPreset::Calm, 45_000),
            (RhythmPreset::Default, 25_000),
            (RhythmPreset::Lively, 15_000),
        ] {
            let mut scheduler = LivenessScheduler::new(SequenceRng::new([1_000, expected_delay]));
            scheduler.sync_visibility(true, 0, rhythm);
            let first = scheduler
                .tick(1_000, ActionAvailability::available())
                .unwrap();
            assert!(scheduler.observe(1_100, &completed(1, first.id)));
            assert!(scheduler
                .tick(1_100 + expected_delay - 1, ActionAvailability::available())
                .is_none());
            assert!(scheduler
                .tick(1_100 + expected_delay, ActionAvailability::available())
                .is_some());
        }
    }

    #[test]
    fn interaction_actions_are_selected_independently_from_speech_cooldown() {
        use super::InteractionAction;
        use crate::runtime_protocol::InPlaceActionV3;

        let cases = [
            (InteractionAction::SingleClick, InPlaceActionV3::HeadTilt),
            (InteractionAction::RepeatedClick, InPlaceActionV3::EarsBack),
            (InteractionAction::Hover, InPlaceActionV3::EarFlick),
            (InteractionAction::Petting, InPlaceActionV3::Relax),
        ];
        for (interaction, expected) in cases {
            let mut scheduler = LivenessScheduler::new(SequenceRng::new([9_000]));
            scheduler.sync_visibility(true, 0, RhythmPreset::Default);
            assert_eq!(
                scheduler
                    .react(100, interaction, ActionAvailability::available())
                    .map(|directive| directive.action),
                Some(expected)
            );
        }
    }

    #[test]
    fn full_actions_are_limited_to_twenty_to_forty_minutes_and_bubble_blocks_them() {
        use crate::runtime_protocol::InPlaceActionV3;

        let mut scheduler =
            LivenessScheduler::new(SequenceRng::new([1_000, 1_200_000, 25_000, 25_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let startup = scheduler
            .tick(1_000, ActionAvailability::available())
            .unwrap();
        assert!(scheduler.observe(1_100, &completed(1, startup.id)));

        for now_ms in [300_000, 600_000, 900_000] {
            assert!(scheduler
                .tick(
                    now_ms,
                    ActionAvailability {
                        pointer_active: true,
                        ..ActionAvailability::available()
                    },
                )
                .is_none());
        }

        let mild = scheduler
            .tick(
                1_200_000,
                ActionAvailability {
                    bubble_visible: true,
                    ..ActionAvailability::available()
                },
            )
            .expect("a bubble may coexist with a mild action");
        assert_eq!(mild.action, InPlaceActionV3::Breath);
        assert!(scheduler.observe(1_200_100, &completed(2, mild.id)));

        let full = scheduler
            .tick(1_200_101, ActionAvailability::available())
            .expect("the overdue full action may start after the bubble releases");
        assert!(matches!(
            full.action,
            InPlaceActionV3::Stretch | InPlaceActionV3::Sit | InPlaceActionV3::ShortSleep
        ));
        assert!((2_400_101..=3_600_101).contains(&scheduler.next_full_due_for_test()));
    }

    #[test]
    fn a_large_clock_jump_starts_a_fresh_visible_session_without_bursting() {
        let mut scheduler =
            LivenessScheduler::new(SequenceRng::new([1_000, 1_200_000, 1_000, 1_200_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let old = scheduler
            .tick(1_000, ActionAvailability::available())
            .unwrap();

        assert!(scheduler
            .tick(601_001, ActionAvailability::available())
            .is_none());
        assert_eq!(
            scheduler.visible_session_epoch(),
            old.visible_session_epoch + 1
        );
        assert!(scheduler
            .tick(602_001, ActionAvailability::available())
            .is_some());
        assert!(!scheduler.observe(602_100, &completed(1, old.id)));
    }

    #[test]
    fn runtime_detected_three_minute_resume_explicitly_starts_one_new_visible_epoch() {
        let mut scheduler =
            LivenessScheduler::new(SequenceRng::new([1_000, 1_200_000, 2_000, 1_200_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let previous_epoch = scheduler.visible_session_epoch();

        assert!(scheduler.recover_from_clock_discontinuity(180_001));
        assert_eq!(scheduler.visible_session_epoch(), previous_epoch + 1);
        assert_eq!(scheduler.next_deadline_ms(), Some(182_001));

        assert!(
            !scheduler.recover_from_clock_discontinuity(180_001),
            "the same runtime recovery observation must be idempotent"
        );
        assert_eq!(scheduler.visible_session_epoch(), previous_epoch + 1);
    }

    #[test]
    fn interaction_interrupts_a_lower_priority_liveness_action() {
        use super::InteractionAction;
        use crate::runtime_protocol::InPlaceActionV3;

        let mut scheduler = LivenessScheduler::new(SequenceRng::new([1_000, 1_200_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let old = scheduler
            .tick(1_000, ActionAvailability::available())
            .unwrap();
        let interaction = scheduler
            .react(
                1_100,
                InteractionAction::SingleClick,
                ActionAvailability::available(),
            )
            .expect("interaction must replace liveness");

        assert_eq!(interaction.action, InPlaceActionV3::HeadTilt);
        assert_ne!(interaction.id, old.id);
        assert!(!scheduler.observe(1_200, &completed(1, old.id)));
        assert!(scheduler.has_active_action());
    }

    #[test]
    fn reconnect_keeps_the_directive_immutable_and_reports_remaining_separately() {
        let mut scheduler = LivenessScheduler::new(SequenceRng::new([1_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let started = scheduler
            .tick(1_000, ActionAvailability::available())
            .expect("startup action");

        assert_eq!(scheduler.active_action(1_300), Some(started.clone()));
        assert_eq!(scheduler.active_action_remaining_ms(1_300), Some(500));
        assert_eq!(started.max_duration_ms, 800);
    }

    #[test]
    fn failed_resources_are_removed_and_do_not_create_a_busy_retry_loop() {
        use crate::runtime_protocol::InPlaceActionResultV3;

        let mut scheduler =
            LivenessScheduler::new(SequenceRng::new([1_000, 1_200_000, 25_000, 25_000]));
        scheduler.sync_visibility(true, 0, RhythmPreset::Default);
        let failed = scheduler
            .tick(1_000, ActionAvailability::available())
            .unwrap();
        let failure = InPlaceActionObservationV3 {
            protocol_version: 3,
            sequence: 1,
            directive_id: failed.id,
            result: InPlaceActionResultV3::Failed,
        };
        assert!(scheduler.observe(1_100, &failure));

        assert!(scheduler
            .tick(26_100, ActionAvailability::available())
            .is_none());
        assert!(scheduler.next_deadline_ms().is_some_and(|due| due > 26_100));
    }
}
