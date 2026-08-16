#[cfg(test)]
mod tests {
    use super::*;

    fn open(sequence: u64, pointer_id: i64, now_ms: u64) -> PointerSessionOpen {
        PointerSessionOpen {
            sequence,
            session_id: sequence,
            pointer_id,
            occurred_at_ms: now_ms,
        }
    }

    #[test]
    fn open_ack_rejects_stale_sequence_and_different_pointer() {
        let mut core = PointerSessionCore::new();

        let accepted = core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 5.0));
        let stale = core.open(open(1, 7, 110), 110, DragThreshold::new(4.0, 5.0));
        let competing = core.open(open(2, 9, 120), 120, DragThreshold::new(4.0, 5.0));

        assert_eq!(accepted.outcome, PointerSessionOutcome::Accepted);
        assert_eq!(accepted.session_epoch, Some(1));
        assert_eq!(accepted.threshold, Some(DragThreshold::new(4.0, 5.0)));
        assert_eq!(stale.outcome, PointerSessionOutcome::RejectedStale);
        assert_eq!(competing.outcome, PointerSessionOutcome::RejectedBusy);
    }

    #[test]
    fn confirmation_after_250_ms_is_rejected_and_clears_the_session() {
        let mut core = PointerSessionCore::new();

        let ack = core.open(open(1, 7, 100), 351, DragThreshold::new(4.0, 4.0));

        assert_eq!(ack.outcome, PointerSessionOutcome::RejectedTimeout);
        assert!(!core.is_active());
    }

    #[test]
    fn generation_invalidates_stale_hit_test_and_pressed_button_forces_interaction() {
        let mut core = PointerSessionCore::new();
        let initial_generation = core.hit_test_generation();
        core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 4.0));

        assert_eq!(
            core.validate_hit_test(initial_generation, false, false),
            HitTestExecution::Stale
        );
        assert_eq!(
            core.validate_hit_test(core.hit_test_generation(), true, false),
            HitTestExecution::ApplyInteractive
        );
        assert_eq!(
            core.validate_hit_test(core.hit_test_generation(), false, true),
            HitTestExecution::ApplyInteractive
        );
        core.client_close(1, 7, 1, ClientCloseReason::Released);
        assert_eq!(
            core.validate_hit_test(core.hit_test_generation(), false, true),
            HitTestExecution::ApplyClickThrough
        );
    }

    #[test]
    fn dragging_ignores_lost_capture_and_ends_on_native_release() {
        let mut core = PointerSessionCore::new();
        core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 4.0));
        assert!(core.start_drag(1, 7, 1, 110));

        assert_eq!(core.lost_capture(1, 120), SessionDirective::None);
        assert_eq!(
            core.native_sample(130, NativeButtonState::Released),
            SessionDirective::FinishDrag
        );
    }

    #[test]
    fn unreadable_button_for_500_ms_and_watchdog_cancel_drag() {
        let mut core = PointerSessionCore::new();
        core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 4.0));
        assert!(core.start_drag(1, 7, 1, 110));

        assert_eq!(
            core.native_sample(200, NativeButtonState::Unreadable),
            SessionDirective::None
        );
        assert_eq!(
            core.native_sample(699, NativeButtonState::Unreadable),
            SessionDirective::None
        );
        assert_eq!(
            core.native_sample(700, NativeButtonState::Unreadable),
            SessionDirective::CancelDrag
        );

        core.open(open(2, 7, 800), 800, DragThreshold::new(4.0, 4.0));
        assert!(core.start_drag(2, 7, 1, 810));
        assert_eq!(core.watchdog(30_811), SessionDirective::CancelDrag);
    }

    #[test]
    fn watchdog_closes_pending_session_with_an_authoritative_end_directive() {
        let mut core = PointerSessionCore::new();
        core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 4.0));

        assert_eq!(core.watchdog(30_101), SessionDirective::EndSession);
        assert!(!core.is_active());
    }

    #[test]
    fn native_drag_threshold_is_converted_to_current_monitor_logical_units() {
        assert_eq!(
            DragThreshold::from_physical(6.0, 9.0, 1.5),
            DragThreshold::new(4.0, 6.0)
        );
    }

    #[test]
    fn stale_or_different_pointer_close_cannot_end_an_active_session() {
        let mut core = PointerSessionCore::new();
        core.open(open(1, 7, 100), 100, DragThreshold::new(4.0, 4.0));
        assert!(core.start_drag(1, 7, 2, 110));

        assert_eq!(
            core.client_close(1, 8, 3, ClientCloseReason::Cancelled),
            SessionDirective::None
        );
        assert!(core.active_drag());
        assert_eq!(
            core.client_close(1, 7, 1, ClientCloseReason::Cancelled),
            SessionDirective::None
        );
        assert!(core.active_drag());
    }
}
const CONFIRMATION_TIMEOUT_MS: u64 = 250;
const BUTTON_UNREADABLE_TIMEOUT_MS: u64 = 500;
const SESSION_WATCHDOG_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PointerSessionOpen {
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) pointer_id: i64,
    pub(crate) occurred_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DragThreshold {
    pub(crate) x_logical: f64,
    pub(crate) y_logical: f64,
}

impl DragThreshold {
    pub(crate) fn new(x_logical: f64, y_logical: f64) -> Self {
        Self {
            x_logical: x_logical.max(1.0),
            y_logical: y_logical.max(1.0),
        }
    }

    pub(crate) fn from_physical(x_physical: f64, y_physical: f64, scale_factor: f64) -> Self {
        let scale = if scale_factor.is_finite() {
            scale_factor.max(0.5)
        } else {
            1.0
        };
        Self::new(x_physical / scale, y_physical / scale)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerSessionOutcome {
    Accepted,
    RejectedStale,
    RejectedBusy,
    RejectedTimeout,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PointerSessionAck {
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) session_epoch: Option<u64>,
    pub(crate) threshold: Option<DragThreshold>,
    pub(crate) outcome: PointerSessionOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitTestExecution {
    Stale,
    ApplyInteractive,
    ApplyClickThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeButtonState {
    Pressed,
    Released,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionDirective {
    None,
    EndSession,
    FinishDrag,
    CancelDrag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientCloseReason {
    Released,
    Cancelled,
    Timeout,
    LostCapture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionStage {
    Pending,
    Dragging,
}

#[derive(Debug, Clone)]
struct ActiveSession {
    session_id: u64,
    pointer_id: i64,
    epoch: u64,
    last_client_sequence: u64,
    opened_at_ms: u64,
    stage: SessionStage,
    unreadable_since_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PointerSessionIdentity {
    pub(crate) session_id: u64,
    pub(crate) pointer_id: i64,
    pub(crate) epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerPresentationStage {
    Accepted,
    Dragging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PointerPresentation {
    pub(crate) session_id: u64,
    pub(crate) session_epoch: Option<u64>,
    pub(crate) stage: PointerPresentationStage,
}

#[derive(Debug, Default)]
pub(crate) struct PointerSessionCore {
    last_sequence: u64,
    next_epoch: u64,
    hit_test_generation: u64,
    active: Option<ActiveSession>,
}

impl PointerSessionCore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn open(
        &mut self,
        open: PointerSessionOpen,
        now_ms: u64,
        threshold: DragThreshold,
    ) -> PointerSessionAck {
        let rejected = |outcome| PointerSessionAck {
            sequence: open.sequence,
            session_id: open.session_id,
            session_epoch: None,
            threshold: None,
            outcome,
        };
        if open.sequence <= self.last_sequence {
            return rejected(PointerSessionOutcome::RejectedStale);
        }
        self.last_sequence = open.sequence;
        if self.active.is_some() {
            return rejected(PointerSessionOutcome::RejectedBusy);
        }
        if now_ms.saturating_sub(open.occurred_at_ms) > CONFIRMATION_TIMEOUT_MS {
            return rejected(PointerSessionOutcome::RejectedTimeout);
        }
        self.next_epoch = self.next_epoch.saturating_add(1).max(1);
        self.hit_test_generation = self.hit_test_generation.saturating_add(1);
        self.active = Some(ActiveSession {
            session_id: open.session_id,
            pointer_id: open.pointer_id,
            epoch: self.next_epoch,
            last_client_sequence: 0,
            opened_at_ms: now_ms,
            stage: SessionStage::Pending,
            unreadable_since_ms: None,
        });
        PointerSessionAck {
            sequence: open.sequence,
            session_id: open.session_id,
            session_epoch: Some(self.next_epoch),
            threshold: Some(threshold),
            outcome: PointerSessionOutcome::Accepted,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn active_identity(&self) -> Option<PointerSessionIdentity> {
        self.active.as_ref().map(|active| PointerSessionIdentity {
            session_id: active.session_id,
            pointer_id: active.pointer_id,
            epoch: active.epoch,
        })
    }

    pub(crate) fn presentation(&self) -> Option<PointerPresentation> {
        self.active.as_ref().map(|active| PointerPresentation {
            session_id: active.session_id,
            session_epoch: Some(active.epoch),
            stage: match active.stage {
                SessionStage::Pending => PointerPresentationStage::Accepted,
                SessionStage::Dragging => PointerPresentationStage::Dragging,
            },
        })
    }

    pub(crate) fn hit_test_generation(&self) -> u64 {
        self.hit_test_generation
    }

    pub(crate) fn invalidate_hit_test(&mut self) {
        self.hit_test_generation = self.hit_test_generation.saturating_add(1);
    }

    pub(crate) fn hit_test_is_current(&self, generation: u64) -> bool {
        generation == self.hit_test_generation
    }

    pub(crate) fn validate_hit_test(
        &mut self,
        generation: u64,
        native_primary_pressed: bool,
        requested_click_through: bool,
    ) -> HitTestExecution {
        if generation != self.hit_test_generation {
            HitTestExecution::Stale
        } else {
            if self.active.is_some() || native_primary_pressed || !requested_click_through {
                HitTestExecution::ApplyInteractive
            } else {
                HitTestExecution::ApplyClickThrough
            }
        }
    }

    pub(crate) fn start_drag(
        &mut self,
        session_id: u64,
        pointer_id: i64,
        session_sequence: u64,
        now_ms: u64,
    ) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.session_id != session_id
            || active.pointer_id != pointer_id
            || session_sequence <= active.last_client_sequence
            || active.stage != SessionStage::Pending
            || now_ms.saturating_sub(active.opened_at_ms) > SESSION_WATCHDOG_MS
        {
            return false;
        }
        active.last_client_sequence = session_sequence;
        active.stage = SessionStage::Dragging;
        true
    }

    pub(crate) fn lost_capture(&self, session_id: u64, _now_ms: u64) -> SessionDirective {
        match &self.active {
            Some(active)
                if active.session_id == session_id && active.stage == SessionStage::Dragging =>
            {
                SessionDirective::None
            }
            _ => SessionDirective::CancelDrag,
        }
    }

    pub(crate) fn client_close(
        &mut self,
        session_id: u64,
        pointer_id: i64,
        session_sequence: u64,
        reason: ClientCloseReason,
    ) -> SessionDirective {
        let Some(active) = self.active.as_ref() else {
            return SessionDirective::None;
        };
        if active.session_id != session_id
            || active.pointer_id != pointer_id
            || session_sequence <= active.last_client_sequence
        {
            return SessionDirective::None;
        }
        if active.stage == SessionStage::Dragging {
            return match reason {
                ClientCloseReason::LostCapture | ClientCloseReason::Released => {
                    SessionDirective::None
                }
                ClientCloseReason::Cancelled | ClientCloseReason::Timeout => {
                    self.close_active();
                    SessionDirective::CancelDrag
                }
            };
        }
        self.close_active();
        SessionDirective::EndSession
    }

    pub(crate) fn active_drag(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.stage == SessionStage::Dragging)
    }

    pub(crate) fn cancel_for_environment(&mut self) -> SessionDirective {
        let dragging = self.active_drag();
        self.close_active();
        if dragging {
            SessionDirective::CancelDrag
        } else {
            SessionDirective::EndSession
        }
    }

    pub(crate) fn native_sample(
        &mut self,
        now_ms: u64,
        button: NativeButtonState,
    ) -> SessionDirective {
        let Some(active) = self.active.as_mut() else {
            return SessionDirective::None;
        };
        if active.stage != SessionStage::Dragging {
            return SessionDirective::None;
        }
        let directive = match button {
            NativeButtonState::Pressed => {
                active.unreadable_since_ms = None;
                SessionDirective::None
            }
            NativeButtonState::Released => SessionDirective::FinishDrag,
            NativeButtonState::Unreadable => {
                let started = *active.unreadable_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(started) >= BUTTON_UNREADABLE_TIMEOUT_MS {
                    SessionDirective::CancelDrag
                } else {
                    SessionDirective::None
                }
            }
        };
        if directive != SessionDirective::None {
            self.close_active();
        }
        directive
    }

    pub(crate) fn watchdog(&mut self, now_ms: u64) -> SessionDirective {
        let expired = self
            .active
            .as_ref()
            .is_some_and(|active| now_ms.saturating_sub(active.opened_at_ms) > SESSION_WATCHDOG_MS);
        if expired {
            let dragging = self
                .active
                .as_ref()
                .is_some_and(|active| active.stage == SessionStage::Dragging);
            self.close_active();
            if dragging {
                SessionDirective::CancelDrag
            } else {
                SessionDirective::EndSession
            }
        } else {
            SessionDirective::None
        }
    }

    fn close_active(&mut self) {
        if self.active.take().is_some() {
            self.invalidate_hit_test();
        }
    }
}
