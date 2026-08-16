use crate::model::{MotionKind, MotionPlan, WorldPoint};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RuntimeEffect {
    ApplyWindowPosition {
        operation_id: u64,
        plan_id: u64,
        plan_sequence: u64,
        motion_kind: MotionKind,
        terminal: bool,
        position: WorldPoint,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RuntimeEvent {
    MotionDeadline {
        now_ms: u64,
    },
    DragTarget {
        position: WorldPoint,
    },
    WindowPositionApplied {
        operation_id: u64,
        plan_sequence: u64,
        position: WorldPoint,
    },
    WindowPositionFailed {
        operation_id: u64,
        plan_sequence: u64,
    },
}

pub(crate) struct RuntimeCore {
    applied_position: WorldPoint,
    active_motion: Option<MotionPlan>,
    last_completed_motion_sequence: Option<u64>,
    next_operation_id: u64,
    pending_motion: Option<PendingMotion>,
}

struct PendingMotion {
    operation_id: u64,
    plan_sequence: u64,
    completes_plan: bool,
}

impl RuntimeCore {
    pub(crate) fn new(applied_position: WorldPoint) -> Self {
        Self {
            applied_position,
            active_motion: None,
            last_completed_motion_sequence: None,
            next_operation_id: 1,
            pending_motion: None,
        }
    }

    pub(crate) fn replace_motion_plan(&mut self, plan: MotionPlan) {
        if self
            .last_completed_motion_sequence
            .is_some_and(|sequence| plan.sequence <= sequence)
        {
            return;
        }
        let preserves_terminal_confirmation = self.pending_motion.as_ref().is_some_and(|pending| {
            pending.completes_plan
                && pending.plan_sequence != plan.sequence
                && plan.kind == MotionKind::Idle
        });
        if self.pending_motion.as_ref().is_some_and(|pending| {
            pending.plan_sequence != plan.sequence && !preserves_terminal_confirmation
        }) {
            self.pending_motion = None;
        }
        self.active_motion = Some(plan);
    }

    pub(crate) fn applied_position(&self) -> &WorldPoint {
        &self.applied_position
    }

    pub(crate) fn confirm_external_position(&mut self, position: WorldPoint) {
        if position.is_valid() {
            self.applied_position = position;
            self.pending_motion = None;
        }
    }

    pub(crate) fn discard_pending_window_operation(&mut self) {
        self.pending_motion = None;
    }

    pub(crate) fn is_pending_window_operation(
        &self,
        operation_id: u64,
        plan_sequence: u64,
    ) -> bool {
        self.pending_matches(operation_id, plan_sequence)
    }

    pub(crate) fn transition(&mut self, event: RuntimeEvent) -> Vec<RuntimeEffect> {
        match event {
            RuntimeEvent::MotionDeadline { now_ms } => {
                let Some(plan) = &self.active_motion else {
                    return Vec::new();
                };
                if plan.kind == MotionKind::Idle || plan.from == plan.to {
                    return Vec::new();
                }
                let operation_id = self.next_operation_id;
                self.next_operation_id = self.next_operation_id.saturating_add(1);
                self.pending_motion = Some(PendingMotion {
                    operation_id,
                    plan_sequence: plan.sequence,
                    completes_plan: now_ms.saturating_sub(plan.started_at_ms) >= plan.duration_ms,
                });
                vec![RuntimeEffect::ApplyWindowPosition {
                    operation_id,
                    plan_id: plan.id,
                    plan_sequence: plan.sequence,
                    motion_kind: plan.kind,
                    terminal: now_ms.saturating_sub(plan.started_at_ms) >= plan.duration_ms,
                    position: plan.position_at(now_ms),
                }]
            }
            RuntimeEvent::DragTarget { position } => {
                let Some((plan_sequence, plan_id)) = self
                    .active_motion
                    .as_ref()
                    .filter(|plan| plan.kind == MotionKind::Drag)
                    .map(|plan| (plan.sequence, plan.id))
                else {
                    return Vec::new();
                };
                if !position.is_valid() {
                    return Vec::new();
                }
                let operation_id = self.next_operation_id;
                self.next_operation_id = self.next_operation_id.saturating_add(1);
                self.pending_motion = Some(PendingMotion {
                    operation_id,
                    plan_sequence,
                    completes_plan: false,
                });
                vec![RuntimeEffect::ApplyWindowPosition {
                    operation_id,
                    plan_id,
                    plan_sequence,
                    motion_kind: MotionKind::Drag,
                    terminal: false,
                    position,
                }]
            }
            RuntimeEvent::WindowPositionApplied {
                operation_id,
                plan_sequence,
                position,
            } => {
                if self.pending_matches(operation_id, plan_sequence) && position.is_valid() {
                    let completes_plan = self
                        .pending_motion
                        .as_ref()
                        .is_some_and(|pending| pending.completes_plan);
                    self.applied_position = position;
                    self.pending_motion = None;
                    if completes_plan {
                        self.last_completed_motion_sequence = Some(plan_sequence);
                        if self
                            .active_motion
                            .as_ref()
                            .is_some_and(|plan| plan.sequence == plan_sequence)
                        {
                            self.active_motion = None;
                        }
                    }
                }
                Vec::new()
            }
            RuntimeEvent::WindowPositionFailed {
                operation_id,
                plan_sequence,
            } => {
                if self.pending_matches(operation_id, plan_sequence) {
                    self.pending_motion = None;
                }
                Vec::new()
            }
        }
    }

    fn pending_matches(&self, operation_id: u64, plan_sequence: u64) -> bool {
        self.pending_motion.as_ref().is_some_and(|pending| {
            pending.operation_id == operation_id && pending.plan_sequence == plan_sequence
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{RuntimeCore, RuntimeEffect, RuntimeEvent};
    use crate::model::{
        Facing, MotionKind, MotionPlan, PhaseSlice, PresentationPhase, WorldPoint, PROTOCOL_VERSION,
    };

    fn walking_plan() -> MotionPlan {
        MotionPlan {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
            id: 4,
            kind: MotionKind::Walk,
            started_at_ms: 1_000,
            duration_ms: 1_000,
            from: WorldPoint::new("primary", 100.0, 400.0),
            to: WorldPoint::new("primary", 200.0, 400.0),
            arc: None,
            facing: Facing::Right,
            phase_schedule: vec![PhaseSlice::new(PresentationPhase::WalkCycle, 0, 1_000)],
        }
    }

    #[test]
    fn walk_plan_midpoint_requests_a_non_endpoint_native_position() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let mut core = RuntimeCore::new(initial.clone());
        core.replace_motion_plan(walking_plan());

        let effects = core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 });

        assert_eq!(effects.len(), 1);
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            motion_kind,
            terminal,
            position,
            ..
        } = &effects[0];
        assert_eq!(*operation_id, 1);
        assert_eq!(*plan_sequence, 7);
        assert_eq!(*motion_kind, MotionKind::Walk);
        assert!(!terminal);
        assert_eq!(position, &WorldPoint::new("primary", 150.0, 400.0));
        assert_ne!(position, &walking_plan().from);
        assert_ne!(position, &walking_plan().to);
        assert_eq!(core.applied_position(), &initial);
    }

    #[test]
    fn confirmed_endpoint_completes_the_plan_without_repeating_the_endpoint() {
        let mut core = RuntimeCore::new(WorldPoint::new("primary", 100.0, 400.0));
        core.replace_motion_plan(walking_plan());

        let start = core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_000 });
        let midpoint = core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 });
        let endpoint = core.transition(RuntimeEvent::MotionDeadline { now_ms: 2_000 });

        assert_eq!(
            effect_position(&start),
            WorldPoint::new("primary", 100.0, 400.0)
        );
        assert_eq!(
            effect_position(&midpoint),
            WorldPoint::new("primary", 150.0, 400.0)
        );
        assert_eq!(
            effect_position(&endpoint),
            WorldPoint::new("primary", 200.0, 400.0)
        );

        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: 3,
            plan_sequence: 7,
            position: WorldPoint::new("primary", 200.0, 400.0),
        });

        assert!(core
            .transition(RuntimeEvent::MotionDeadline { now_ms: 2_034 })
            .is_empty());

        core.replace_motion_plan(walking_plan());
        assert!(core
            .transition(RuntimeEvent::MotionDeadline { now_ms: 2_068 })
            .is_empty());
    }

    #[test]
    fn endpoint_confirmation_survives_the_planner_switching_to_idle() {
        let mut core = RuntimeCore::new(WorldPoint::new("primary", 100.0, 400.0));
        core.replace_motion_plan(walking_plan());
        let endpoint = core.transition(RuntimeEvent::MotionDeadline { now_ms: 2_000 });
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            position,
            ..
        } = endpoint[0].clone();

        let mut idle = walking_plan();
        idle.sequence = 8;
        idle.id = 5;
        idle.kind = MotionKind::Idle;
        idle.from = position.clone();
        idle.to = position.clone();
        core.replace_motion_plan(idle);
        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id,
            plan_sequence,
            position: position.clone(),
        });

        assert_eq!(core.applied_position(), &position);
    }

    #[test]
    fn only_matching_window_success_advances_the_applied_position() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let midpoint = WorldPoint::new("primary", 150.0, 400.0);
        let mut core = RuntimeCore::new(initial.clone());
        core.replace_motion_plan(walking_plan());
        core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 });

        core.transition(RuntimeEvent::WindowPositionFailed {
            operation_id: 1,
            plan_sequence: 7,
        });
        assert_eq!(core.applied_position(), &initial);

        core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 });
        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: 1,
            plan_sequence: 7,
            position: midpoint.clone(),
        });
        assert_eq!(core.applied_position(), &initial);

        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: 2,
            plan_sequence: 7,
            position: midpoint.clone(),
        });
        assert_eq!(core.applied_position(), &midpoint);
    }

    #[test]
    fn direct_pointer_target_uses_the_same_correlated_window_effect_path() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let target = WorldPoint::new("primary", 160.0, 410.0);
        let mut core = RuntimeCore::new(initial.clone());
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        drag_plan.sequence = 23;
        drag_plan.from = initial.clone();
        drag_plan.to = initial.clone();
        core.replace_motion_plan(drag_plan);

        let effects = core.transition(RuntimeEvent::DragTarget {
            position: target.clone(),
        });

        assert_eq!(effects.len(), 1);
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            position,
            ..
        } = &effects[0];
        assert_eq!(*operation_id, 1);
        assert_eq!(*plan_sequence, 23);
        assert_eq!(position, &target);
        assert_eq!(core.applied_position(), &initial);

        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: *operation_id,
            plan_sequence: *plan_sequence,
            position: target.clone(),
        });
        assert_eq!(core.applied_position(), &target);
    }

    #[test]
    fn only_the_latest_drag_target_ack_can_advance_applied_position() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let case = fixture["pointerSession"]["adversarialCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "latest-drag-target")
            .unwrap();
        let targets = case["targets"].as_array().unwrap();
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let first = WorldPoint::new("primary", targets[0].as_f64().unwrap(), 405.0);
        let latest_index = case["expectedAppliedIndex"].as_u64().unwrap() as usize;
        let latest = WorldPoint::new("primary", targets[latest_index].as_f64().unwrap(), 410.0);
        let mut core = RuntimeCore::new(initial.clone());
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        drag_plan.from = initial.clone();
        drag_plan.to = initial.clone();
        core.replace_motion_plan(drag_plan);

        let first_effect = core.transition(RuntimeEvent::DragTarget {
            position: first.clone(),
        });
        let latest_effect = core.transition(RuntimeEvent::DragTarget {
            position: latest.clone(),
        });
        let RuntimeEffect::ApplyWindowPosition {
            operation_id: first_id,
            plan_sequence,
            ..
        } = first_effect[0];
        let RuntimeEffect::ApplyWindowPosition {
            operation_id: latest_id,
            ..
        } = latest_effect[0];

        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: first_id,
            plan_sequence,
            position: first,
        });
        assert_eq!(core.applied_position(), &initial);
        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: latest_id,
            plan_sequence,
            position: latest.clone(),
        });
        assert_eq!(core.applied_position(), &latest);
    }

    #[test]
    fn confirmed_terminal_position_clears_an_in_flight_drag_target() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let terminal = WorldPoint::new("primary", 180.0, 410.0);
        let mut core = RuntimeCore::new(initial.clone());
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        core.replace_motion_plan(drag_plan);
        core.transition(RuntimeEvent::DragTarget {
            position: WorldPoint::new("primary", 150.0, 405.0),
        });

        core.confirm_external_position(terminal.clone());
        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: 1,
            plan_sequence: 7,
            position: WorldPoint::new("primary", 150.0, 405.0),
        });

        assert_eq!(core.applied_position(), &terminal);
    }

    #[test]
    fn terminal_confirmation_fences_an_effect_already_taken_by_the_worker() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let terminal = WorldPoint::new("primary", 180.0, 410.0);
        let mut core = RuntimeCore::new(initial);
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        core.replace_motion_plan(drag_plan);
        let effects = core.transition(RuntimeEvent::DragTarget {
            position: WorldPoint::new("primary", 150.0, 405.0),
        });
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            ..
        } = effects[0];
        assert!(core.is_pending_window_operation(operation_id, plan_sequence));

        core.confirm_external_position(terminal);

        assert!(!core.is_pending_window_operation(operation_id, plan_sequence));
    }

    #[test]
    fn terminal_hide_fences_an_effect_without_claiming_a_position() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let mut core = RuntimeCore::new(initial.clone());
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        core.replace_motion_plan(drag_plan);
        let effects = core.transition(RuntimeEvent::DragTarget {
            position: WorldPoint::new("primary", 150.0, 405.0),
        });
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            ..
        } = effects[0];

        core.discard_pending_window_operation();

        assert!(!core.is_pending_window_operation(operation_id, plan_sequence));
        assert_eq!(core.applied_position(), &initial);
    }

    #[test]
    fn shared_terminal_window_failure_keeps_the_last_applied_position() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let case = fixture["pointerSession"]["adversarialCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "terminal-window-failure")
            .unwrap();
        assert_eq!(case["targetResult"], "failed");
        assert_eq!(case["expectedPersist"], false);

        let old = case["oldPosition"].as_array().unwrap();
        let provisional = case["provisionalPosition"].as_array().unwrap();
        let expected = case["expectedPosition"].as_array().unwrap();
        let initial = WorldPoint::new(
            "primary",
            old[0].as_f64().unwrap(),
            old[1].as_f64().unwrap(),
        );
        let target = WorldPoint::new(
            "primary",
            provisional[0].as_f64().unwrap(),
            provisional[1].as_f64().unwrap(),
        );
        let mut core = RuntimeCore::new(initial);
        let mut drag_plan = walking_plan();
        drag_plan.kind = MotionKind::Drag;
        core.replace_motion_plan(drag_plan);

        let effect = core.transition(RuntimeEvent::DragTarget { position: target });
        let RuntimeEffect::ApplyWindowPosition {
            operation_id,
            plan_sequence,
            ..
        } = effect[0];
        core.transition(RuntimeEvent::WindowPositionFailed {
            operation_id,
            plan_sequence,
        });

        assert_eq!(
            core.applied_position(),
            &WorldPoint::new(
                "primary",
                expected[0].as_f64().unwrap(),
                expected[1].as_f64().unwrap(),
            )
        );
    }

    #[test]
    fn replacing_a_plan_invalidates_the_previous_plans_pending_result() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let old_midpoint = WorldPoint::new("primary", 150.0, 400.0);
        let mut core = RuntimeCore::new(initial.clone());
        core.replace_motion_plan(walking_plan());
        core.transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 });

        let mut replacement = walking_plan();
        replacement.sequence = 8;
        replacement.id = 5;
        replacement.from = WorldPoint::new("primary", 200.0, 400.0);
        replacement.to = WorldPoint::new("primary", 300.0, 400.0);
        core.replace_motion_plan(replacement);
        core.transition(RuntimeEvent::WindowPositionApplied {
            operation_id: 1,
            plan_sequence: 7,
            position: old_midpoint,
        });

        assert_eq!(core.applied_position(), &initial);
    }

    #[test]
    fn idle_plan_does_not_request_redundant_native_window_positions() {
        let initial = WorldPoint::new("primary", 100.0, 400.0);
        let mut idle = walking_plan();
        idle.kind = MotionKind::Idle;
        idle.from = initial.clone();
        idle.to = initial.clone();
        idle.phase_schedule = vec![PhaseSlice::new(PresentationPhase::IdleLoop, 0, 1_000)];
        let mut core = RuntimeCore::new(initial);
        core.replace_motion_plan(idle);

        assert!(core
            .transition(RuntimeEvent::MotionDeadline { now_ms: 1_500 })
            .is_empty());
    }

    fn effect_position(effects: &[RuntimeEffect]) -> WorldPoint {
        let RuntimeEffect::ApplyWindowPosition { position, .. } = &effects[0];
        position.clone()
    }
}
