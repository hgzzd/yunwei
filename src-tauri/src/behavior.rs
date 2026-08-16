use crate::model::{
    BehaviorState, Facing, Footing, MotionArc, MotionKind, MotionPlan, PhaseSlice,
    PresentationPhase, RuntimeSnapshot, WorldPoint,
};

pub trait RandomSource {
    fn range(&mut self, min: u64, max: u64) -> u64;
}

#[derive(Debug, Clone)]
pub struct PlannerConfig {
    pub first_action_min_ms: u64,
    pub first_action_max_ms: u64,
    pub action_min_ms: u64,
    pub action_max_ms: u64,
    pub walk_probability_percent: u64,
    pub walk_min_ms: u64,
    pub walk_max_ms: u64,
    pub walk_speed_logical_per_second: f64,
    pub jump_cooldown_ms: u64,
    pub jump_distance_logical: f64,
    pub jump_height_logical: f64,
}

impl Default for PlannerConfig {
    fn default() -> Self {
        Self {
            first_action_min_ms: 30_000,
            first_action_max_ms: 90_000,
            action_min_ms: ACTION_MIN_MS,
            action_max_ms: ACTION_MAX_MS,
            // Companion mode never jumps by itself. The historic jump plans
            // are kept for protocol compatibility and explicit planner tests.
            walk_probability_percent: 100,
            walk_min_ms: 700,
            walk_max_ms: 1_400,
            walk_speed_logical_per_second: 45.0,
            jump_cooldown_ms: 60_000,
            jump_distance_logical: 96.0,
            jump_height_logical: 72.0,
        }
    }
}

impl PlannerConfig {
    pub fn for_rhythm(preset: crate::model::RhythmPreset) -> Self {
        let mut config = Self::default();
        (
            config.first_action_min_ms,
            config.first_action_max_ms,
            config.action_min_ms,
            config.action_max_ms,
        ) = match preset {
            crate::model::RhythmPreset::Calm => (90_000, 180_000, 300_000, 600_000),
            crate::model::RhythmPreset::Default => (30_000, 90_000, 120_000, 300_000),
            crate::model::RhythmPreset::Lively => (15_000, 45_000, 60_000, 180_000),
        };
        config
    }
}

pub struct BehaviorPlanner<R> {
    config: PlannerConfig,
    rng: R,
    footing: Footing,
    position: WorldPoint,
    behavior: BehaviorState,
    facing: Facing,
    active_plan: MotionPlan,
    last_jump_completed_at_ms: Option<u64>,
    previous_action_was_jump: bool,
    next_plan_id: u64,
    next_sequence: u64,
    next_action_due_at_ms: u64,
    dragging: bool,
    restart_cadence_after_arrival: bool,
}

impl<R: RandomSource> BehaviorPlanner<R> {
    pub fn new(
        config: PlannerConfig,
        mut rng: R,
        position: WorldPoint,
        footing: Footing,
        now_ms: u64,
    ) -> Self {
        let first_delay = rng.range(config.first_action_min_ms, config.first_action_max_ms);
        let mut planner = Self {
            config,
            rng,
            footing,
            position: position.clone(),
            behavior: BehaviorState::Idle,
            facing: Facing::Right,
            active_plan: MotionPlan {
                protocol_version: crate::model::PROTOCOL_VERSION,
                sequence: 0,
                id: 0,
                kind: MotionKind::Idle,
                started_at_ms: now_ms,
                duration_ms: 1,
                from: position.clone(),
                to: position,
                arc: None,
                facing: Facing::Right,
                phase_schedule: vec![PhaseSlice::new(PresentationPhase::IdleLoop, 0, 1)],
            },
            last_jump_completed_at_ms: None,
            previous_action_was_jump: false,
            next_plan_id: 1,
            next_sequence: 1,
            next_action_due_at_ms: now_ms.saturating_add(first_delay),
            dragging: false,
            restart_cadence_after_arrival: false,
        };
        planner.active_plan = planner.idle_plan(now_ms, first_delay);
        planner
    }

    pub fn tick(&mut self, now_ms: u64) -> Option<MotionPlan> {
        if self.dragging {
            return None;
        }
        if self.behavior == BehaviorState::Jumping
            && now_ms.saturating_sub(self.active_plan.started_at_ms) >= 940
        {
            self.behavior = BehaviorState::Landing;
        }
        if now_ms < self.next_action_due_at_ms {
            return None;
        }

        self.position = self.active_plan.to.clone();
        if matches!(self.active_plan.kind, MotionKind::Jump) {
            self.last_jump_completed_at_ms = Some(self.next_action_due_at_ms);
            self.previous_action_was_jump = true;
        } else if matches!(self.active_plan.kind, MotionKind::Walk) {
            self.previous_action_was_jump = false;
        }

        let plan = if matches!(self.active_plan.kind, MotionKind::Idle) {
            self.choose_action(now_ms)
        } else {
            self.behavior = BehaviorState::Idle;
            let mut delay = if std::mem::take(&mut self.restart_cadence_after_arrival) {
                self.rng.range(
                    self.config.first_action_min_ms,
                    self.config.first_action_max_ms,
                )
            } else {
                self.rng
                    .range(self.config.action_min_ms, self.config.action_max_ms)
            };
            if let Some(last_jump) = self.last_jump_completed_at_ms {
                delay = delay.max(
                    last_jump
                        .saturating_add(self.config.jump_cooldown_ms)
                        .saturating_sub(now_ms),
                );
            }
            self.previous_action_was_jump = matches!(self.active_plan.kind, MotionKind::Jump);
            self.idle_plan(now_ms, delay)
        };
        self.next_action_due_at_ms = now_ms.saturating_add(plan.duration_ms);
        self.active_plan = plan.clone();
        Some(plan)
    }

    pub fn active_plan(&self) -> &MotionPlan {
        &self.active_plan
    }
    pub fn behavior(&self) -> BehaviorState {
        self.behavior
    }
    pub fn position(&self) -> &WorldPoint {
        &self.position
    }
    pub fn footing(&self) -> &Footing {
        &self.footing
    }
    pub fn next_action_due_at_ms(&self) -> u64 {
        self.next_action_due_at_ms
    }

    pub fn interrupt_to_idle(&mut self, now_ms: u64) -> MotionPlan {
        self.position = self.position_at(now_ms);
        self.dragging = false;
        self.behavior = BehaviorState::Idle;
        let delay = self
            .rng
            .range(self.config.action_min_ms, self.config.action_max_ms);
        let plan = self.idle_plan(now_ms, delay);
        self.next_action_due_at_ms = now_ms.saturating_add(delay);
        self.active_plan = plan.clone();
        plan
    }

    /// Starts a fresh visible scheduling epoch after suspend/resume or a
    /// discontinuous runtime clock. The last position confirmed by the native
    /// window is the only safe restart point; an expired pre-suspend plan must
    /// never be replayed or fast-forwarded on wake.
    pub fn recover_visible_session(
        &mut self,
        now_ms: u64,
        confirmed_position: WorldPoint,
    ) -> MotionPlan {
        let position = if confirmed_position.is_valid() {
            self.footing.clamp(&confirmed_position)
        } else {
            self.footing.clamp(&self.position)
        };
        self.position = position;
        self.dragging = false;
        self.behavior = BehaviorState::Idle;
        self.last_jump_completed_at_ms = None;
        self.previous_action_was_jump = false;
        self.restart_cadence_after_arrival = false;
        let delay = self.rng.range(
            self.config.first_action_min_ms,
            self.config.first_action_max_ms,
        );
        let plan = self.idle_plan(now_ms, delay);
        self.next_action_due_at_ms = now_ms.saturating_add(delay);
        self.active_plan = plan.clone();
        plan
    }

    pub fn set_rhythm(
        &mut self,
        preset: crate::model::RhythmPreset,
        now_ms: u64,
    ) -> Option<MotionPlan> {
        self.config = PlannerConfig::for_rhythm(preset);
        if self.dragging || self.behavior != BehaviorState::Idle {
            return None;
        }
        let delay = self
            .rng
            .range(self.config.action_min_ms, self.config.action_max_ms);
        let plan = self.idle_plan(now_ms, delay);
        self.next_action_due_at_ms = now_ms.saturating_add(delay);
        self.active_plan = plan.clone();
        Some(plan)
    }

    pub fn begin_drag(&mut self, now_ms: u64) -> MotionPlan {
        self.dragging = true;
        self.behavior = BehaviorState::Dragged;
        self.position = self.position_at(now_ms);
        self.drag_plan(now_ms)
    }

    pub fn drag_to(&mut self, now_ms: u64, point: WorldPoint) -> MotionPlan {
        if point.is_valid() && point.monitor_id == self.footing.monitor_id {
            self.position = point;
        }
        self.drag_plan(now_ms)
    }

    pub fn drag_to_on_footing(
        &mut self,
        now_ms: u64,
        footing: Footing,
        point: WorldPoint,
    ) -> MotionPlan {
        if self.dragging
            && footing.is_valid()
            && point.is_valid()
            && point.monitor_id == footing.monitor_id
        {
            self.footing = footing;
            self.position = point;
        }
        self.drag_plan(now_ms)
    }

    pub fn land_after_drag(&mut self, now_ms: u64) -> MotionPlan {
        self.dragging = false;
        self.behavior = BehaviorState::Landing;
        self.restart_cadence_after_arrival = true;
        let from = self.position.clone();
        let to = self.footing.clamp(&from);
        let plan = self.plan(
            MotionKind::Landing,
            now_ms,
            560,
            from,
            to,
            None,
            vec![
                PhaseSlice::new(PresentationPhase::LandCompress, 0, 240),
                PhaseSlice::new(PresentationPhase::LandRecover, 240, 320),
            ],
        );
        self.next_action_due_at_ms = now_ms.saturating_add(plan.duration_ms);
        self.active_plan = plan.clone();
        plan
    }

    pub fn runtime_snapshot(&mut self, now_ms: u64) -> RuntimeSnapshot {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        RuntimeSnapshot {
            protocol_version: crate::model::PROTOCOL_VERSION,
            sequence,
            behavior: self.behavior,
            position: self.position_at(now_ms),
            footing: self.footing.clone(),
            active_plan: (self.active_plan.id > 0).then(|| self.active_plan.clone()),
            display_mode: crate::environment::DisplayMode::AboveNormalWindows,
            manually_hidden: false,
            visibility_reason: None,
        }
    }

    /// Re-anchor the authoritative world when Windows changes the available
    /// footing. The browser receives the resulting landing plan; it never
    /// derives a replacement position itself.
    pub fn reanchor(&mut self, now_ms: u64, footing: Footing, position: WorldPoint) -> MotionPlan {
        self.dragging = false;
        self.behavior = BehaviorState::Landing;
        self.restart_cadence_after_arrival = true;
        self.footing = footing;
        let from = position;
        let to = self.footing.clamp(&from);
        self.position = from.clone();
        let plan = self.plan(
            MotionKind::Landing,
            now_ms,
            560,
            from,
            to,
            None,
            vec![
                PhaseSlice::new(PresentationPhase::LandCompress, 0, 240),
                PhaseSlice::new(PresentationPhase::LandRecover, 240, 320),
            ],
        );
        self.next_action_due_at_ms = now_ms.saturating_add(plan.duration_ms);
        self.active_plan = plan.clone();
        plan
    }

    pub fn position_at(&self, now_ms: u64) -> WorldPoint {
        if self.dragging {
            return self.position.clone();
        }
        self.active_plan.position_at(now_ms)
    }

    fn choose_action(&mut self, now_ms: u64) -> MotionPlan {
        let roll = self.rng.range(0, 99);
        let jump_allowed = !self.previous_action_was_jump
            && self
                .last_jump_completed_at_ms
                .is_none_or(|last| now_ms.saturating_sub(last) >= self.config.jump_cooldown_ms);
        if roll >= self.config.walk_probability_percent && jump_allowed {
            self.behavior = BehaviorState::Jumping;
            self.jump_plan(now_ms)
        } else {
            self.behavior = BehaviorState::Walking;
            self.walk_plan(now_ms)
        }
    }

    fn idle_plan(&mut self, now_ms: u64, duration_ms: u64) -> MotionPlan {
        self.plan(
            MotionKind::Idle,
            now_ms,
            duration_ms,
            self.position.clone(),
            self.position.clone(),
            None,
            vec![PhaseSlice::new(PresentationPhase::IdleLoop, 0, duration_ms)],
        )
    }

    fn walk_plan(&mut self, now_ms: u64) -> MotionPlan {
        let duration_ms = self
            .rng
            .range(self.config.walk_min_ms, self.config.walk_max_ms);
        let distance = self.config.walk_speed_logical_per_second * duration_ms as f64 / 1_000.0;
        let direction = if self.rng.range(0, 1) == 0 { 1.0 } else { -1.0 };
        let requested = WorldPoint::new(
            self.footing.monitor_id.clone(),
            self.position.x_logical + direction * distance,
            self.footing.top_y_logical,
        );
        let to = self.footing.clamp(&requested);
        self.facing = if to.x_logical >= self.position.x_logical {
            Facing::Right
        } else {
            Facing::Left
        };
        self.plan(
            MotionKind::Walk,
            now_ms,
            duration_ms,
            self.position.clone(),
            to,
            None,
            vec![PhaseSlice::new(
                PresentationPhase::WalkCycle,
                0,
                duration_ms,
            )],
        )
    }

    fn jump_plan(&mut self, now_ms: u64) -> MotionPlan {
        let direction = if self.facing == Facing::Right {
            1.0
        } else {
            -1.0
        };
        let requested = WorldPoint::new(
            self.footing.monitor_id.clone(),
            self.position.x_logical + direction * self.config.jump_distance_logical,
            self.footing.top_y_logical,
        );
        let mut to = self.footing.clamp(&requested);
        if (to.x_logical - self.position.x_logical).abs() < f64::EPSILON {
            to = self.footing.clamp(&WorldPoint::new(
                self.footing.monitor_id.clone(),
                self.position.x_logical - direction * self.config.jump_distance_logical,
                self.footing.top_y_logical,
            ));
            self.facing.reverse();
        }
        let apex = WorldPoint::new(
            self.footing.monitor_id.clone(),
            (self.position.x_logical + to.x_logical) / 2.0,
            self.footing.top_y_logical - self.config.jump_height_logical,
        );
        self.plan(
            MotionKind::Jump,
            now_ms,
            1_500,
            self.position.clone(),
            to,
            Some(MotionArc {
                apex,
                start_offset_ms: 220,
                end_offset_ms: 940,
            }),
            vec![
                PhaseSlice::new(PresentationPhase::JumpPrepare, 0, 220),
                PhaseSlice::new(PresentationPhase::JumpAscend, 220, 180),
                PhaseSlice::new(PresentationPhase::JumpApex, 400, 220),
                PhaseSlice::new(PresentationPhase::JumpDescend, 620, 320),
                PhaseSlice::new(PresentationPhase::LandCompress, 940, 240),
                PhaseSlice::new(PresentationPhase::LandRecover, 1_180, 320),
            ],
        )
    }

    fn drag_plan(&mut self, now_ms: u64) -> MotionPlan {
        let point = self.position.clone();
        let plan = self.plan(
            MotionKind::Drag,
            now_ms,
            DRAG_PLAN_DURATION_MS,
            point.clone(),
            point,
            None,
            vec![PhaseSlice::new(
                PresentationPhase::DragVisual,
                0,
                DRAG_PLAN_DURATION_MS,
            )],
        );
        self.next_action_due_at_ms = u64::MAX;
        self.active_plan = plan.clone();
        plan
    }

    fn plan(
        &mut self,
        kind: MotionKind,
        started_at_ms: u64,
        duration_ms: u64,
        from: WorldPoint,
        to: WorldPoint,
        arc: Option<MotionArc>,
        phase_schedule: Vec<PhaseSlice>,
    ) -> MotionPlan {
        let plan = MotionPlan {
            protocol_version: crate::model::PROTOCOL_VERSION,
            sequence: self.next_sequence,
            id: self.next_plan_id,
            kind,
            started_at_ms,
            duration_ms,
            from,
            to,
            arc,
            facing: self.facing,
            phase_schedule,
        };
        self.next_plan_id = self.next_plan_id.saturating_add(1);
        self.next_sequence = self.next_sequence.saturating_add(1);
        debug_assert!(plan.validate().is_ok());
        plan
    }
}

const ACTION_MIN_MS: u64 = 120_000;
const ACTION_MAX_MS: u64 = 300_000;
const DRAG_PLAN_DURATION_MS: u64 = 60_000;

#[derive(Debug)]
pub(crate) struct Lcg(u64);

impl Lcg {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn range(&mut self, min: u64, max: u64) -> u64 {
        debug_assert!(min <= max);
        min + self.next() % (max - min + 1)
    }
}

impl RandomSource for Lcg {
    fn range(&mut self, min: u64, max: u64) -> u64 {
        self.range(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RhythmPreset;

    #[test]
    fn m4_rhythm_presets_have_the_authoritative_bounded_cadence() {
        let calm = PlannerConfig::for_rhythm(RhythmPreset::Calm);
        assert_eq!(
            (calm.first_action_min_ms, calm.first_action_max_ms),
            (90_000, 180_000)
        );
        assert_eq!((calm.action_min_ms, calm.action_max_ms), (300_000, 600_000));

        let normal = PlannerConfig::for_rhythm(RhythmPreset::Default);
        assert_eq!(
            (normal.first_action_min_ms, normal.first_action_max_ms),
            (30_000, 90_000)
        );
        assert_eq!(
            (normal.action_min_ms, normal.action_max_ms),
            (120_000, 300_000)
        );

        let lively = PlannerConfig::for_rhythm(RhythmPreset::Lively);
        assert_eq!(
            (lively.first_action_min_ms, lively.first_action_max_ms),
            (15_000, 45_000)
        );
        assert_eq!(
            (lively.action_min_ms, lively.action_max_ms),
            (60_000, 180_000)
        );
        assert_eq!(normal.walk_probability_percent, 100);
        assert_eq!((normal.walk_min_ms, normal.walk_max_ms), (700, 1_400));
    }
    use crate::model::{Footing, FootingSource, MotionKind, WorldPoint};

    struct ScriptedRng {
        values: std::collections::VecDeque<u64>,
    }

    impl ScriptedRng {
        fn new(values: Vec<u64>) -> Self {
            Self {
                values: values.into(),
            }
        }
    }

    impl RandomSource for ScriptedRng {
        fn range(&mut self, min: u64, max: u64) -> u64 {
            self.values.pop_front().unwrap_or(min).clamp(min, max)
        }
    }

    #[test]
    fn m1_planner_prevents_consecutive_jumps_and_applies_jump_cooldown() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut config = PlannerConfig::default();
        // Jumping remains covered as an explicit legacy-plan constraint, but
        // it is not part of the companion's default autonomous behaviour.
        config.walk_probability_percent = 75;
        config.first_action_min_ms = 8_000;
        config.first_action_max_ms = 8_000;
        let mut planner = BehaviorPlanner::new(
            config,
            ScriptedRng::new(vec![8_000, 99, 2_400, 0]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing,
            0,
        );

        let jump = planner.tick(8_000).expect("first plan");
        assert_eq!(jump.kind, MotionKind::Jump);
        let after_jump = planner.tick(9_500).expect("idle after jump");
        assert_eq!(after_jump.kind, MotionKind::Idle);
        assert!(planner.next_action_due_at_ms() >= 69_500);
    }

    #[test]
    fn drag_start_replaces_the_active_plan_with_a_new_drag_visual_plan() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut planner = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![8_000]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing,
            0,
        );
        let before = planner.active_plan().clone();

        let drag = planner.begin_drag(100);

        assert!(drag.id > before.id);
        assert!(drag.sequence > before.sequence);
        assert_eq!(drag.kind, MotionKind::Drag);
        assert_eq!(drag.phase_schedule.len(), 1);
        assert_eq!(drag.phase_schedule[0].phase, PresentationPhase::DragVisual);
        assert_eq!(drag.from, planner.position_at(100));
        assert_eq!(drag.to, drag.from);
        assert_eq!(planner.behavior(), BehaviorState::Dragged);
    }

    #[test]
    fn startup_snapshot_contains_only_a_valid_versioned_plan() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut planner = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![8_000]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing,
            0,
        );
        let snapshot = planner.runtime_snapshot(0);
        assert!(snapshot
            .active_plan
            .as_ref()
            .is_some_and(|plan| plan.sequence > 0 && plan.id > 0));
        assert!(snapshot.validate().is_ok());
    }

    #[test]
    fn drag_end_uses_the_planner_position_and_snapshots_sample_live_position() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut planner = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![8_000]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing.clone(),
            0,
        );
        planner.begin_drag(100);
        planner.drag_to(110, WorldPoint::new("primary", 640.0, 200.0));
        let landing = planner.land_after_drag(120);
        let snapshot = planner.runtime_snapshot(240);

        assert_eq!(landing.from, WorldPoint::new("primary", 640.0, 200.0));
        assert_eq!(landing.to, footing.clamp(&landing.from));
        assert!(landing.sequence < snapshot.sequence);
        assert_eq!(snapshot.position, planner.position_at(240));
        assert!(snapshot.validate().is_ok());
    }

    #[test]
    fn drag_can_transfer_the_activity_footing_to_the_monitor_under_the_pointer() {
        let left = Footing {
            id: "left:desktop".into(),
            monitor_id: "left".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let primary = Footing {
            id: "primary:desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 620.0,
            min_x_logical: 0.0,
            max_x_logical: 900.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut planner = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![8_000]),
            WorldPoint::new("left", 100.0, 420.0),
            left,
            0,
        );
        planner.begin_drag(100);

        let plan = planner.drag_to_on_footing(
            110,
            primary.clone(),
            WorldPoint::new("primary", 300.0, 220.0),
        );

        assert_eq!(planner.footing(), &primary);
        assert_eq!(plan.to, WorldPoint::new("primary", 300.0, 220.0));
        assert_eq!(plan.kind, MotionKind::Drag);
    }

    #[test]
    fn higher_priority_presentation_interrupts_motion_at_the_sampled_position() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut config = PlannerConfig::default();
        config.first_action_min_ms = 1;
        config.first_action_max_ms = 1;
        let mut planner = BehaviorPlanner::new(
            config,
            ScriptedRng::new(vec![1, 1_000, 1_000]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing,
            0,
        );
        planner.tick(1).expect("walking plan");
        let expected = planner.position_at(101);

        let idle = planner.interrupt_to_idle(101);

        assert_eq!(planner.behavior(), BehaviorState::Idle);
        assert_eq!(idle.from, expected);
        assert_eq!(idle.to, expected);
        assert_eq!(planner.active_plan(), &idle);
    }

    #[test]
    fn drag_drop_and_reanchor_restart_the_default_first_walk_deadline() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let position = WorldPoint::new("primary", 100.0, 420.0);

        let mut dropped = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![90_000, 300_000, 0, 700, 0]),
            position.clone(),
            footing.clone(),
            0,
        );
        dropped.begin_drag(100);
        let landing = dropped.land_after_drag(100);
        let landing_end = landing.started_at_ms + landing.duration_ms;
        assert_eq!(
            dropped.tick(landing_end).expect("idle after drop").kind,
            MotionKind::Idle
        );
        assert!(dropped.next_action_due_at_ms() <= landing_end + 90_000);
        assert_eq!(
            dropped
                .tick(dropped.next_action_due_at_ms())
                .expect("walk after drop")
                .kind,
            MotionKind::Walk
        );

        let mut reanchored = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![90_000, 300_000, 0, 700, 0]),
            position.clone(),
            footing.clone(),
            0,
        );
        let landing = reanchored.reanchor(100, footing, position);
        let landing_end = landing.started_at_ms + landing.duration_ms;
        assert_eq!(
            reanchored
                .tick(landing_end)
                .expect("idle after reanchor")
                .kind,
            MotionKind::Idle
        );
        assert!(reanchored.next_action_due_at_ms() <= landing_end + 90_000);
        assert_eq!(
            reanchored
                .tick(reanchored.next_action_due_at_ms())
                .expect("walk after reanchor")
                .kind,
            MotionKind::Walk
        );
    }

    #[test]
    fn clock_discontinuity_discards_the_old_plan_and_restarts_from_confirmed_position() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut planner = BehaviorPlanner::new(
            PlannerConfig::default(),
            ScriptedRng::new(vec![30_000, 90_000, 0, 700]),
            WorldPoint::new("primary", 100.0, 420.0),
            footing,
            0,
        );
        let confirmed = WorldPoint::new("primary", 118.0, 420.0);

        let idle = planner.recover_visible_session(500_000, confirmed.clone());

        assert_eq!(idle.kind, MotionKind::Idle);
        assert_eq!(idle.from, confirmed);
        assert_eq!(planner.position(), &confirmed);
        assert_eq!(planner.next_action_due_at_ms(), 590_000);
        assert!(planner.tick(589_999).is_none());
        assert_eq!(
            planner.tick(590_000).expect("new epoch first walk").kind,
            MotionKind::Walk
        );
    }
}
