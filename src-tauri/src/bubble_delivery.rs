use crate::runtime_protocol::{
    BubbleDirectiveV3, BubbleElapsedV3, BubblePreparedV3, BubblePresentedV3, BubbleRendererReadyV3,
    BubbleRuntimeStateV3, BubbleSourceV3, BubbleStageV3, ValidV3,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BubbleEffect {
    Prepare(BubbleDirectiveV3),
    ShowWindow {
        id: u64,
        renderer_epoch: u64,
    },
    Commit {
        id: u64,
        renderer_epoch: u64,
    },
    Accept {
        id: u64,
        renderer_epoch: u64,
        source: BubbleSourceV3,
        duration_ms: u64,
        delivery_elapsed_ms: u64,
    },
    HideWindow {
        id: u64,
        source: BubbleSourceV3,
        reason: BubbleCloseReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BubbleCloseReason {
    Replaced,
    Completed,
    DeliveryTimedOut,
    PortFailed,
    Cancelled,
}

pub(crate) struct BubbleDeliveryCore {
    state: BubbleRuntimeStateV3,
    renderer_epoch: Option<u64>,
    delivery_deadline_ms: Option<u64>,
    close_at_ms: Option<u64>,
    last_observation_sequence: u64,
}

impl BubbleDeliveryCore {
    pub(crate) fn new() -> Self {
        Self {
            state: BubbleRuntimeStateV3::vacant(),
            renderer_epoch: None,
            delivery_deadline_ms: None,
            close_at_ms: None,
            last_observation_sequence: 0,
        }
    }

    pub(crate) fn renderer_ready(&mut self, message: BubbleRendererReadyV3) -> bool {
        if message.validate().is_err() {
            return false;
        }
        if self.renderer_epoch != Some(message.renderer_epoch) {
            self.release();
            self.last_observation_sequence = 0;
        }
        if message.sequence <= self.last_observation_sequence {
            return false;
        }
        self.last_observation_sequence = message.sequence;
        self.renderer_epoch = Some(message.renderer_epoch);
        true
    }
    pub(crate) fn offer(
        &mut self,
        mut directive: BubbleDirectiveV3,
        now_ms: u64,
    ) -> Vec<BubbleEffect> {
        let Some(renderer_epoch) = self.renderer_epoch else {
            return Vec::new();
        };
        if matches!(directive.source, BubbleSourceV3::Tutorial) {
            directive.duration_ms = directive.duration_ms.min(6_000);
        }
        if directive.validate().is_err() {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if let Some(active) = &self.state.directive {
            if directive.priority <= active.priority {
                return effects;
            }
            effects.push(BubbleEffect::HideWindow {
                id: active.id,
                source: active.source,
                reason: BubbleCloseReason::Replaced,
            });
        }
        self.delivery_deadline_ms = Some(now_ms.saturating_add(directive.delivery_timeout_ms));
        self.close_at_ms = None;
        self.state = BubbleRuntimeStateV3 {
            stage: BubbleStageV3::Pending,
            directive: Some(directive.clone()),
            renderer_epoch: Some(renderer_epoch),
            delivery_remaining_ms: Some(directive.delivery_timeout_ms),
            visible_remaining_ms: None,
        };
        effects.push(BubbleEffect::Prepare(directive));
        effects
    }
    pub(crate) fn prepared(&mut self, message: BubblePreparedV3, now_ms: u64) -> Vec<BubbleEffect> {
        if !self.accept_message(message.sequence, message.id, message.renderer_epoch)
            || self.state.stage != BubbleStageV3::Pending
            || self.delivery_expired(now_ms)
        {
            return self.expire_if_needed(now_ms);
        }
        self.state.stage = BubbleStageV3::Prepared;
        vec![BubbleEffect::ShowWindow {
            id: message.id,
            renderer_epoch: message.renderer_epoch,
        }]
    }
    pub(crate) fn window_shown(
        &mut self,
        id: u64,
        renderer_epoch: u64,
        success: bool,
        now_ms: u64,
    ) -> Vec<BubbleEffect> {
        if !self.matches(id, renderer_epoch) || self.state.stage != BubbleStageV3::Prepared {
            return Vec::new();
        }
        if !success || self.delivery_expired(now_ms) {
            return self.abort_active(BubbleCloseReason::PortFailed);
        }
        self.state.stage = BubbleStageV3::WindowShown;
        vec![BubbleEffect::Commit { id, renderer_epoch }]
    }
    pub(crate) fn presented(
        &mut self,
        message: BubblePresentedV3,
        now_ms: u64,
    ) -> Vec<BubbleEffect> {
        if !self.accept_message(message.sequence, message.id, message.renderer_epoch)
            || self.state.stage != BubbleStageV3::WindowShown
            || self.delivery_expired(now_ms)
        {
            return self.expire_if_needed(now_ms);
        }
        let directive = self.state.directive.as_ref().unwrap();
        let source = directive.source;
        let duration_ms = directive.duration_ms;
        let delivery_elapsed_ms = self
            .delivery_deadline_ms
            .map(|deadline| deadline.saturating_sub(directive.delivery_timeout_ms))
            .map(|started| now_ms.saturating_sub(started))
            .unwrap_or_default();
        self.delivery_deadline_ms = None;
        self.close_at_ms = Some(now_ms.saturating_add(duration_ms));
        self.state.stage = BubbleStageV3::Presented;
        self.state.delivery_remaining_ms = None;
        self.state.visible_remaining_ms = Some(duration_ms);
        vec![BubbleEffect::Accept {
            id: message.id,
            renderer_epoch: message.renderer_epoch,
            source,
            duration_ms,
            delivery_elapsed_ms,
        }]
    }
    pub(crate) fn elapsed(&mut self, message: BubbleElapsedV3) -> Vec<BubbleEffect> {
        if message.validate().is_err()
            || message.sequence <= self.last_observation_sequence
            || self.state.stage != BubbleStageV3::Presented
            || self.state.directive.as_ref().map(|directive| directive.id) != Some(message.id)
        {
            return Vec::new();
        }
        self.last_observation_sequence = message.sequence;
        self.abort_active(BubbleCloseReason::Completed)
    }
    pub(crate) fn tick(&mut self, now_ms: u64) -> Vec<BubbleEffect> {
        if self.delivery_expired(now_ms) {
            return self.abort_active(BubbleCloseReason::DeliveryTimedOut);
        }
        if self.close_at_ms.is_some_and(|deadline| now_ms >= deadline) {
            return self.abort_active(BubbleCloseReason::Completed);
        }
        Vec::new()
    }
    pub(crate) fn cancel(&mut self) -> Vec<BubbleEffect> {
        self.abort_active(BubbleCloseReason::Cancelled)
    }
    pub(crate) fn snapshot(&self, now_ms: u64) -> BubbleRuntimeStateV3 {
        let mut snapshot = self.state.clone();
        snapshot.delivery_remaining_ms = self
            .delivery_deadline_ms
            .map(|deadline| deadline.saturating_sub(now_ms));
        snapshot.visible_remaining_ms = self
            .close_at_ms
            .map(|deadline| deadline.saturating_sub(now_ms));
        snapshot
    }

    pub(crate) fn window_should_be_visible(&self) -> bool {
        matches!(
            self.state.stage,
            BubbleStageV3::WindowShown | BubbleStageV3::Presented
        )
    }

    pub(crate) fn next_deadline_ms(&self) -> Option<u64> {
        [self.delivery_deadline_ms, self.close_at_ms]
            .into_iter()
            .flatten()
            .min()
    }

    fn accept_message(&mut self, sequence: u64, id: u64, renderer_epoch: u64) -> bool {
        if sequence <= self.last_observation_sequence || !self.matches(id, renderer_epoch) {
            return false;
        }
        self.last_observation_sequence = sequence;
        true
    }

    fn matches(&self, id: u64, renderer_epoch: u64) -> bool {
        self.state.directive.as_ref().map(|directive| directive.id) == Some(id)
            && self.state.renderer_epoch == Some(renderer_epoch)
    }

    fn delivery_expired(&self, now_ms: u64) -> bool {
        self.delivery_deadline_ms
            .is_some_and(|deadline| now_ms >= deadline)
    }

    fn expire_if_needed(&mut self, now_ms: u64) -> Vec<BubbleEffect> {
        if self.delivery_expired(now_ms) {
            self.abort_active(BubbleCloseReason::DeliveryTimedOut)
        } else {
            Vec::new()
        }
    }

    fn abort_active(&mut self, reason: BubbleCloseReason) -> Vec<BubbleEffect> {
        let Some((id, source)) = self
            .state
            .directive
            .as_ref()
            .map(|directive| (directive.id, directive.source))
        else {
            return Vec::new();
        };
        self.release();
        vec![BubbleEffect::HideWindow { id, source, reason }]
    }

    fn release(&mut self) {
        self.state = BubbleRuntimeStateV3::vacant();
        self.delivery_deadline_ms = None;
        self.close_at_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BubbleAnchor, BubbleCategory, BubbleReplacePolicy};
    use crate::runtime_protocol::{BubbleSourceV3, BubbleWindowKindV3};

    fn directive(
        id: u64,
        source: BubbleSourceV3,
        priority: u8,
        duration_ms: u64,
    ) -> BubbleDirectiveV3 {
        BubbleDirectiveV3 {
            protocol_version: 3,
            sequence: 10 + id,
            id,
            visible_session_epoch: 2,
            source,
            priority,
            category: BubbleCategory::Click,
            text: format!("line-{id}"),
            anchor: BubbleAnchor::AbovePet,
            delivery_timeout_ms: 500,
            duration_ms,
            replacement: BubbleReplacePolicy::ReplaceCurrent,
        }
    }

    fn ready(sequence: u64, epoch: u64) -> BubbleRendererReadyV3 {
        BubbleRendererReadyV3 {
            protocol_version: 3,
            sequence,
            renderer_epoch: epoch,
            window_kind: BubbleWindowKindV3::Bubble,
        }
    }

    #[test]
    fn requires_ready_and_confirms_every_delivery_stage_before_visible_time_starts() {
        let mut core = BubbleDeliveryCore::new();
        assert!(core
            .offer(directive(1, BubbleSourceV3::Interaction, 2, 3_200), 100)
            .is_empty());
        assert!(core.renderer_ready(ready(1, 7)));
        assert!(matches!(
            core.offer(directive(1, BubbleSourceV3::Interaction, 2, 3_200), 100)
                .as_slice(),
            [BubbleEffect::Prepare(_)]
        ));
        assert_eq!(core.snapshot(200).stage, BubbleStageV3::Pending);

        let prepared = BubblePreparedV3 {
            protocol_version: 3,
            sequence: 2,
            id: 1,
            renderer_epoch: 7,
        };
        assert_eq!(
            core.prepared(prepared, 200),
            vec![BubbleEffect::ShowWindow {
                id: 1,
                renderer_epoch: 7
            }]
        );
        assert_eq!(core.snapshot(200).stage, BubbleStageV3::Prepared);
        assert_eq!(
            core.window_shown(1, 7, true, 250),
            vec![BubbleEffect::Commit {
                id: 1,
                renderer_epoch: 7
            }]
        );
        assert_eq!(core.snapshot(250).stage, BubbleStageV3::WindowShown);
        assert!(
            core.tick(299).is_empty(),
            "visible lifetime cannot start before Presented"
        );

        let presented = BubblePresentedV3 {
            protocol_version: 3,
            sequence: 3,
            id: 1,
            renderer_epoch: 7,
        };
        assert_eq!(
            core.presented(presented, 300),
            vec![BubbleEffect::Accept {
                id: 1,
                renderer_epoch: 7,
                source: BubbleSourceV3::Interaction,
                duration_ms: 3_200,
                delivery_elapsed_ms: 200
            }]
        );
        assert_eq!(core.snapshot(300).visible_remaining_ms, Some(3_200));
        assert!(core.tick(3_499).is_empty());
        assert_eq!(
            core.tick(3_500),
            vec![BubbleEffect::HideWindow {
                id: 1,
                source: BubbleSourceV3::Interaction,
                reason: BubbleCloseReason::Completed
            }]
        );
        assert_eq!(core.snapshot(3_500).stage, BubbleStageV3::Vacant);
    }

    #[test]
    fn failures_timeouts_and_cancellation_release_the_window_without_stale_side_effects() {
        let mut core = BubbleDeliveryCore::new();
        assert!(core.renderer_ready(ready(1, 4)));
        core.offer(directive(1, BubbleSourceV3::Interaction, 2, 3_000), 10);
        assert!(core.tick(509).is_empty());
        assert_eq!(
            core.tick(510),
            vec![BubbleEffect::HideWindow {
                id: 1,
                source: BubbleSourceV3::Interaction,
                reason: BubbleCloseReason::DeliveryTimedOut
            }]
        );
        assert_eq!(core.snapshot(510).stage, BubbleStageV3::Vacant);

        core.offer(directive(2, BubbleSourceV3::Interaction, 2, 3_000), 600);
        let prepared = BubblePreparedV3 {
            protocol_version: 3,
            sequence: 2,
            id: 2,
            renderer_epoch: 4,
        };
        core.prepared(prepared, 650);
        assert_eq!(
            core.window_shown(2, 4, false, 680),
            vec![BubbleEffect::HideWindow {
                id: 2,
                source: BubbleSourceV3::Interaction,
                reason: BubbleCloseReason::PortFailed
            }]
        );
        assert!(core.cancel().is_empty());
    }

    #[test]
    fn priority_is_non_queued_and_old_messages_never_affect_the_replacement() {
        let mut core = BubbleDeliveryCore::new();
        assert!(core.renderer_ready(ready(1, 4)));
        core.offer(directive(1, BubbleSourceV3::Ambient, 1, 3_000), 10);
        assert!(core
            .offer(directive(2, BubbleSourceV3::Ambient, 1, 3_000), 20)
            .is_empty());
        let effects = core.offer(directive(3, BubbleSourceV3::Tutorial, 3, 20_000), 30);
        assert!(matches!(
            effects.as_slice(),
            [
                BubbleEffect::HideWindow {
                    id: 1,
                    source: BubbleSourceV3::Ambient,
                    reason: BubbleCloseReason::Replaced
                },
                BubbleEffect::Prepare(_)
            ]
        ));
        assert_eq!(
            core.snapshot(30).directive.as_ref().unwrap().duration_ms,
            6_000
        );

        let old_prepared = BubblePreparedV3 {
            protocol_version: 3,
            sequence: 2,
            id: 1,
            renderer_epoch: 4,
        };
        assert!(core.prepared(old_prepared, 40).is_empty());
        let old_elapsed = BubbleElapsedV3 {
            protocol_version: 3,
            sequence: 3,
            id: 1,
        };
        assert!(core.elapsed(old_elapsed).is_empty());
        assert_eq!(core.snapshot(40).directive.as_ref().unwrap().id, 3);
    }

    #[test]
    fn a_new_renderer_epoch_resets_its_observation_sequence_and_releases_old_delivery() {
        let mut core = BubbleDeliveryCore::new();
        assert!(core.renderer_ready(ready(7, 4)));
        core.offer(directive(1, BubbleSourceV3::Interaction, 2, 3_000), 10);
        assert!(core.renderer_ready(ready(1, 5)));
        assert_eq!(core.snapshot(20).stage, BubbleStageV3::Vacant);
        assert!(matches!(
            core.offer(directive(2, BubbleSourceV3::Interaction, 2, 3_000), 20)
                .as_slice(),
            [BubbleEffect::Prepare(_)]
        ));
    }
}
