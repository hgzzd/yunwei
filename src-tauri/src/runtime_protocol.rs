use crate::model::{
    sample_motion_position, BehaviorState, BubbleAnchor, BubbleCategory, BubbleReplacePolicy,
    Facing, Footing, HomeAnchor, MotionArc, MotionKind, MotionPlan, PhaseSlice, WorldPoint,
};
use serde::{Deserialize, Serialize};

pub(crate) const RUNTIME_PROTOCOL_VERSION: u8 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MotionPlanV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) id: u64,
    pub(crate) kind: MotionKind,
    pub(crate) duration_ms: u64,
    pub(crate) elapsed_at_dispatch_ms: u64,
    pub(crate) from: WorldPoint,
    pub(crate) to: WorldPoint,
    pub(crate) arc: Option<MotionArc>,
    pub(crate) facing: Facing,
    pub(crate) phase_schedule: Vec<PhaseSlice>,
}

impl MotionPlanV3 {
    pub(crate) fn from_authoritative(plan: &MotionPlan, now_ms: u64) -> Self {
        Self {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            sequence: plan.sequence,
            id: plan.id,
            kind: plan.kind,
            duration_ms: plan.duration_ms,
            elapsed_at_dispatch_ms: now_ms
                .saturating_sub(plan.started_at_ms)
                .min(plan.duration_ms),
            from: plan.from.clone(),
            to: plan.to.clone(),
            arc: plan.arc.clone(),
            facing: plan.facing,
            phase_schedule: plan.phase_schedule.clone(),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != RUNTIME_PROTOCOL_VERSION
            || self.sequence == 0
            || self.id == 0
            || self.duration_ms == 0
            || self.elapsed_at_dispatch_ms > self.duration_ms
        {
            return Err("version, id, or relative duration is invalid");
        }
        if !self.from.is_valid()
            || !self.to.is_valid()
            || self.from.monitor_id != self.to.monitor_id
        {
            return Err("points are invalid");
        }
        let mut expected_start = 0;
        for slice in &self.phase_schedule {
            if slice.duration_ms == 0 || slice.start_offset_ms != expected_start {
                return Err("phase schedule is not contiguous");
            }
            expected_start = expected_start.saturating_add(slice.duration_ms);
        }
        if self.phase_schedule.is_empty() || expected_start != self.duration_ms {
            return Err("phase schedule does not cover duration");
        }
        if let Some(arc) = &self.arc {
            if !arc.apex.is_valid()
                || arc.apex.monitor_id != self.from.monitor_id
                || arc.start_offset_ms >= arc.end_offset_ms
                || arc.end_offset_ms > self.duration_ms
            {
                return Err("arc is invalid");
            }
        }
        Ok(())
    }

    pub(crate) fn position_after_dispatch(&self, local_elapsed_ms: u64) -> WorldPoint {
        let elapsed = self
            .elapsed_at_dispatch_ms
            .saturating_add(local_elapsed_ms)
            .min(self.duration_ms);
        sample_motion_position(
            &self.from,
            &self.to,
            self.arc.as_ref(),
            self.duration_ms,
            elapsed,
        )
    }
}

pub(crate) trait ValidV3 {
    fn validate(&self) -> Result<(), &'static str>;
}

impl ValidV3 for MotionPlanV3 {
    fn validate(&self) -> Result<(), &'static str> {
        MotionPlanV3::validate(self)
    }
}

fn validate_header(protocol_version: u8, sequence: u64) -> Result<(), &'static str> {
    if protocol_version == RUNTIME_PROTOCOL_VERSION && sequence > 0 {
        Ok(())
    } else {
        Err("runtime header is invalid")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointerSessionOpenV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) pointer_id: i64,
    pub(crate) client_occurred_at_ms: u64,
}

impl ValidV3 for PointerSessionOpenV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.session_id == 0 || self.pointer_id < 0 {
            return Err("pointer open identity is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PointerSessionOutcomeV3 {
    Accepted,
    Rejected,
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointerSessionAckV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) accepted: bool,
    pub(crate) session_epoch: Option<u64>,
    pub(crate) drag_threshold_x_logical: Option<f64>,
    pub(crate) drag_threshold_y_logical: Option<f64>,
    pub(crate) outcome: PointerSessionOutcomeV3,
}

impl ValidV3 for PointerSessionAckV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.session_id == 0 {
            return Err("pointer acknowledgement identity is invalid");
        }
        if self.accepted {
            if !matches!(self.outcome, PointerSessionOutcomeV3::Accepted)
                || self.session_epoch.unwrap_or(0) == 0
                || !self
                    .drag_threshold_x_logical
                    .is_some_and(|value| value.is_finite() && value > 0.0)
                || !self
                    .drag_threshold_y_logical
                    .is_some_and(|value| value.is_finite() && value > 0.0)
            {
                return Err("accepted pointer acknowledgement is incomplete");
            }
        } else if matches!(self.outcome, PointerSessionOutcomeV3::Accepted)
            || self.session_epoch.is_some()
            || self.drag_threshold_x_logical.is_some()
            || self.drag_threshold_y_logical.is_some()
        {
            return Err("rejected pointer acknowledgement has accepted fields");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InputObservationKindV3 {
    SingleClick,
    RepeatedClick,
    Hover,
    Petting,
    DragStarted,
    DragEnded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InputObservationMetricsV3 {
    click_count: Option<u8>,
    duration_ms: Option<u64>,
    path_length_logical: Option<f64>,
    cancelled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InputObservationV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) kind: InputObservationKindV3,
    pub(crate) session_id: Option<u64>,
    pub(crate) pointer_id: Option<i64>,
    pub(crate) session_sequence: Option<u64>,
    pub(crate) metrics: Option<InputObservationMetricsV3>,
}

impl ValidV3 for InputObservationV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        let session_is_absent = self.session_id.is_none()
            && self.pointer_id.is_none()
            && self.session_sequence.is_none();
        let session_is_complete = self.session_id.is_some_and(|id| id > 0)
            && self.pointer_id.is_some_and(|pointer_id| pointer_id >= 0)
            && self.session_sequence.is_some_and(|sequence| sequence > 0);
        if !session_is_absent && !session_is_complete {
            return Err("input observation session is invalid");
        }
        if matches!(
            self.kind,
            InputObservationKindV3::DragStarted | InputObservationKindV3::DragEnded
        ) && !session_is_complete
        {
            return Err("drag observation requires a pointer session");
        }
        if let Some(metrics) = &self.metrics {
            if metrics
                .path_length_logical
                .is_some_and(|value| !value.is_finite() || value < 0.0)
            {
                return Err("input observation metrics are invalid");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PointerSessionCloseReasonV3 {
    Released,
    Cancelled,
    Timeout,
    LostCapture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointerSessionCloseV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) pointer_id: i64,
    pub(crate) reason: PointerSessionCloseReasonV3,
}

impl ValidV3 for PointerSessionCloseV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.session_id == 0 || self.pointer_id < 0 {
            return Err("pointer close identity is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PointerSessionEndOutcomeV3 {
    Released,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointerSessionEndedV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) session_id: u64,
    pub(crate) pointer_id: i64,
    pub(crate) session_epoch: u64,
    pub(crate) outcome: PointerSessionEndOutcomeV3,
}

impl ValidV3 for PointerSessionEndedV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.session_id == 0 || self.pointer_id < 0 || self.session_epoch == 0 {
            return Err("pointer end identity is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InPlaceActionV3 {
    Blink,
    Breath,
    EarFlick,
    TailFlick,
    HeadTilt,
    EarsBack,
    Relax,
    Held,
    Stretch,
    Sit,
    ShortSleep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InPlaceActionSourceV3 {
    Liveness,
    Interaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InPlacePlaybackV3 {
    OneShot,
    Held,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InPlaceActionDirectiveV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) id: u64,
    pub(crate) visible_session_epoch: u64,
    pub(crate) action: InPlaceActionV3,
    pub(crate) source: InPlaceActionSourceV3,
    pub(crate) playback: InPlacePlaybackV3,
    pub(crate) max_duration_ms: u64,
}

impl ValidV3 for InPlaceActionDirectiveV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.id == 0
            || self.visible_session_epoch == 0
            || !(100..=120_000).contains(&self.max_duration_ms)
            || matches!(self.playback, InPlacePlaybackV3::Held)
                != matches!(self.action, InPlaceActionV3::Held)
        {
            return Err("in-place action directive is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InPlaceActionResultV3 {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InPlaceActionObservationV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) directive_id: u64,
    pub(crate) result: InPlaceActionResultV3,
}

impl ValidV3 for InPlaceActionObservationV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.directive_id == 0 {
            return Err("in-place action observation is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BubbleSourceV3 {
    Tutorial,
    Interaction,
    Ambient,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubbleDirectiveV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) id: u64,
    pub(crate) visible_session_epoch: u64,
    pub(crate) source: BubbleSourceV3,
    pub(crate) priority: u8,
    pub(crate) category: BubbleCategory,
    pub(crate) text: String,
    pub(crate) anchor: BubbleAnchor,
    pub(crate) delivery_timeout_ms: u64,
    pub(crate) duration_ms: u64,
    pub(crate) replacement: BubbleReplacePolicy,
}

impl ValidV3 for BubbleDirectiveV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        let text_length = self.text.trim().chars().count();
        if self.id == 0
            || self.visible_session_epoch == 0
            || !(1..=3).contains(&self.priority)
            || !(1..=120).contains(&text_length)
            || !(100..=5_000).contains(&self.delivery_timeout_ms)
            || !(1_000..=10_000).contains(&self.duration_ms)
        {
            return Err("bubble directive is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BubbleWindowKindV3 {
    Bubble,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubbleRendererReadyV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) renderer_epoch: u64,
    pub(crate) window_kind: BubbleWindowKindV3,
}

impl ValidV3 for BubbleRendererReadyV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.renderer_epoch == 0 {
            return Err("bubble renderer epoch is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BubbleReadyOutcomeV3 {
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubbleRendererReadyAckV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) renderer_epoch: u64,
    pub(crate) accepted: bool,
    pub(crate) outcome: BubbleReadyOutcomeV3,
}

impl ValidV3 for BubbleRendererReadyAckV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.renderer_epoch == 0
            || self.accepted != matches!(self.outcome, BubbleReadyOutcomeV3::Accepted)
        {
            return Err("bubble ready acknowledgement is invalid");
        }
        Ok(())
    }
}

macro_rules! bubble_epoch_message {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub(crate) struct $name {
            pub(crate) protocol_version: u8,
            pub(crate) sequence: u64,
            pub(crate) id: u64,
            pub(crate) renderer_epoch: u64,
        }

        impl ValidV3 for $name {
            fn validate(&self) -> Result<(), &'static str> {
                validate_header(self.protocol_version, self.sequence)?;
                if self.id == 0 || self.renderer_epoch == 0 {
                    return Err("bubble message identity is invalid");
                }
                Ok(())
            }
        }
    };
}

bubble_epoch_message!(BubblePreparedV3);
bubble_epoch_message!(BubbleCommitV3);
bubble_epoch_message!(BubblePresentedV3);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubblePresentationAcceptedV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) id: u64,
    pub(crate) renderer_epoch: u64,
    pub(crate) duration_ms: u64,
}

impl ValidV3 for BubblePresentationAcceptedV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.id == 0 || self.renderer_epoch == 0 || !(1_000..=10_000).contains(&self.duration_ms)
        {
            return Err("bubble presentation acceptance is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubbleElapsedV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) id: u64,
}

impl ValidV3 for BubbleElapsedV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.id == 0 {
            return Err("bubble elapsed identity is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RuntimeVisibilityV3 {
    Visible,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BubbleStageV3 {
    Vacant,
    Pending,
    Prepared,
    WindowShown,
    Presented,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BubbleRuntimeStateV3 {
    pub(crate) stage: BubbleStageV3,
    pub(crate) directive: Option<BubbleDirectiveV3>,
    pub(crate) renderer_epoch: Option<u64>,
    pub(crate) delivery_remaining_ms: Option<u64>,
    pub(crate) visible_remaining_ms: Option<u64>,
}

impl BubbleRuntimeStateV3 {
    pub(crate) fn vacant() -> Self {
        Self {
            stage: BubbleStageV3::Vacant,
            directive: None,
            renderer_epoch: None,
            delivery_remaining_ms: None,
            visible_remaining_ms: None,
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        if let Some(directive) = &self.directive {
            directive.validate()?;
        }
        if self.renderer_epoch.is_some_and(|epoch| epoch == 0) {
            return Err("bubble runtime renderer epoch is invalid");
        }
        let vacant = self.directive.is_none()
            && self.renderer_epoch.is_none()
            && self.delivery_remaining_ms.is_none()
            && self.visible_remaining_ms.is_none();
        let delivering = self.directive.is_some()
            && self.renderer_epoch.is_some()
            && self.delivery_remaining_ms.is_some()
            && self.visible_remaining_ms.is_none();
        let presented = self.directive.is_some()
            && self.renderer_epoch.is_some()
            && self.delivery_remaining_ms.is_none()
            && self.visible_remaining_ms.is_some();
        let valid_shape = match self.stage {
            BubbleStageV3::Vacant | BubbleStageV3::Closed => vacant,
            BubbleStageV3::Pending | BubbleStageV3::Prepared | BubbleStageV3::WindowShown => {
                delivering
            }
            BubbleStageV3::Presented => presented,
        };
        if !valid_shape {
            return Err("bubble runtime state does not match its stage");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PointerPresentationStageV3 {
    Pending,
    Accepted,
    Dragging,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointerPresentationV3 {
    pub(crate) session_id: u64,
    pub(crate) session_epoch: Option<u64>,
    pub(crate) stage: PointerPresentationStageV3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RuntimeSnapshotV3 {
    pub(crate) protocol_version: u8,
    pub(crate) sequence: u64,
    pub(crate) visible_session_epoch: u64,
    pub(crate) visibility: RuntimeVisibilityV3,
    pub(crate) behavior: BehaviorState,
    pub(crate) applied_position: WorldPoint,
    pub(crate) footing: Footing,
    pub(crate) home_anchor: Option<HomeAnchor>,
    pub(crate) provisional_drop: Option<WorldPoint>,
    pub(crate) active_motion_plan: Option<MotionPlanV3>,
    pub(crate) active_in_place_action: Option<InPlaceActionDirectiveV3>,
    pub(crate) active_in_place_action_remaining_ms: Option<u64>,
    pub(crate) bubble_runtime_state: BubbleRuntimeStateV3,
    pub(crate) pointer_presentation: Option<PointerPresentationV3>,
}

impl ValidV3 for RuntimeSnapshotV3 {
    fn validate(&self) -> Result<(), &'static str> {
        validate_header(self.protocol_version, self.sequence)?;
        if self.visible_session_epoch == 0
            || !self.applied_position.is_valid()
            || !self.footing.is_valid()
            || self.applied_position.monitor_id != self.footing.monitor_id
        {
            return Err("runtime snapshot base state is invalid");
        }
        if self.home_anchor.as_ref().is_some_and(|anchor| {
            anchor.reference != crate::model::AnchorReference::SpriteBottomCenter
                || !anchor.normalized_anchor_x.is_finite()
                || !anchor.normalized_anchor_y.is_finite()
                || !(0.0..=1.0).contains(&anchor.normalized_anchor_x)
                || !(0.0..=1.0).contains(&anchor.normalized_anchor_y)
        }) || self
            .provisional_drop
            .as_ref()
            .is_some_and(|point| !point.is_valid())
        {
            return Err("runtime snapshot optional position is invalid");
        }
        if let Some(plan) = &self.active_motion_plan {
            plan.validate()?;
            if plan.sequence >= self.sequence {
                return Err("runtime snapshot motion sequence is invalid");
            }
        }
        if let Some(action) = &self.active_in_place_action {
            action.validate()?;
            if action.sequence >= self.sequence
                || action.visible_session_epoch != self.visible_session_epoch
                || !self
                    .active_in_place_action_remaining_ms
                    .is_some_and(|remaining| (100..=action.max_duration_ms).contains(&remaining))
            {
                return Err("runtime snapshot action is invalid");
            }
        } else if self.active_in_place_action_remaining_ms.is_some() {
            return Err("runtime snapshot action remaining time is orphaned");
        }
        if self.active_motion_plan.is_some() && self.active_in_place_action.is_some() {
            return Err("runtime snapshot presentations conflict");
        }
        if matches!(self.visibility, RuntimeVisibilityV3::Hidden)
            && (self.active_motion_plan.is_some() || self.active_in_place_action.is_some())
        {
            return Err("hidden runtime cannot carry an active presentation");
        }
        self.bubble_runtime_state.validate()?;
        if let Some(directive) = &self.bubble_runtime_state.directive {
            if directive.sequence >= self.sequence
                || directive.visible_session_epoch != self.visible_session_epoch
            {
                return Err("runtime snapshot bubble identity is invalid");
            }
        }
        if matches!(self.visibility, RuntimeVisibilityV3::Hidden)
            && !matches!(
                self.bubble_runtime_state.stage,
                BubbleStageV3::Vacant | BubbleStageV3::Closed
            )
        {
            return Err("hidden runtime cannot carry a bubble");
        }
        if self.active_motion_plan.is_some()
            && !matches!(
                self.bubble_runtime_state.stage,
                BubbleStageV3::Vacant | BubbleStageV3::Closed
            )
        {
            return Err("bubble presentation pauses autonomous motion");
        }
        if let Some(pointer) = &self.pointer_presentation {
            if pointer.session_id == 0 || pointer.session_epoch.is_some_and(|epoch| epoch == 0) {
                return Err("runtime snapshot pointer presentation is invalid");
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct RuntimeSnapshotCursorV3 {
    last_sequence: u64,
}

impl RuntimeSnapshotCursorV3 {
    pub(crate) fn accept(&mut self, snapshot: RuntimeSnapshotV3) -> bool {
        if snapshot.sequence <= self.last_sequence || snapshot.validate().is_err() {
            return false;
        }
        self.last_sequence = snapshot.sequence;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BubbleCommitV3, BubbleDirectiveV3, BubbleElapsedV3, BubblePreparedV3,
        BubblePresentationAcceptedV3, BubblePresentedV3, BubbleRendererReadyAckV3,
        BubbleRendererReadyV3, InPlaceActionDirectiveV3, InPlaceActionObservationV3,
        InputObservationV3, MotionPlanV3, PointerSessionAckV3, PointerSessionCloseV3,
        PointerSessionEndedV3, PointerSessionOpenV3, RuntimeSnapshotCursorV3, RuntimeSnapshotV3,
        ValidV3, RUNTIME_PROTOCOL_VERSION,
    };
    use crate::model::{
        Facing, MotionKind, MotionPlan, PhaseSlice, PresentationPhase, WorldPoint, PROTOCOL_VERSION,
    };
    use crate::pointer_session::{
        DragThreshold, HitTestExecution, NativeButtonState, PointerSessionCore, PointerSessionOpen,
        SessionDirective,
    };

    #[test]
    fn v3_motion_plan_uses_relative_elapsed_and_rejects_v2_or_absolute_time() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let value = fixture["motion"]["walkingMidpoint"]["plan"].clone();

        let plan: MotionPlanV3 = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(plan.protocol_version, 3);
        assert_eq!(plan.elapsed_at_dispatch_ms, 0);
        assert!(plan.validate().is_ok());

        let mut v2 = value.clone();
        v2["protocolVersion"] = 2.into();
        assert!(serde_json::from_value::<MotionPlanV3>(v2)
            .unwrap()
            .validate()
            .is_err());

        let mut absolute = value;
        absolute
            .as_object_mut()
            .unwrap()
            .insert("startedAtMs".into(), 1_000.into());
        assert!(serde_json::from_value::<MotionPlanV3>(absolute).is_err());
    }

    #[test]
    fn v3_motion_plan_samples_from_relative_dispatch_elapsed() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let case = &fixture["motion"]["walkingMidpoint"];
        let plan: MotionPlanV3 = serde_json::from_value(case["plan"].clone()).unwrap();

        assert_eq!(
            plan.position_after_dispatch(case["atElapsedMs"].as_u64().unwrap()),
            WorldPoint::new("primary", 150.0, 400.0)
        );
    }

    #[test]
    fn authoritative_motion_conversion_uses_dispatch_relative_time() {
        let source = MotionPlan {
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
        };

        let converted = MotionPlanV3::from_authoritative(&source, 1_500);
        assert_eq!(converted.elapsed_at_dispatch_ms, 500);
        assert_eq!(converted.protocol_version, RUNTIME_PROTOCOL_VERSION);
        assert_eq!(converted.position_after_dispatch(0).x_logical, 150.0);
    }

    #[test]
    fn shared_fixture_defines_strict_v3_pointer_action_bubble_and_snapshot_contracts() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();

        assert_valid::<PointerSessionOpenV3>(&fixture["pointerSession"]["open"]);
        assert_valid::<PointerSessionAckV3>(&fixture["pointerSession"]["ack"]);
        assert_valid::<InputObservationV3>(&fixture["pointerSession"]["observation"]);
        let hover_without_session: InputObservationV3 = serde_json::from_value(serde_json::json!({
            "protocolVersion": 3,
            "sequence": 5,
            "kind": "hover",
            "metrics": { "durationMs": 800 }
        }))
        .unwrap();
        assert!(hover_without_session.validate().is_ok());
        assert_valid::<PointerSessionCloseV3>(&fixture["pointerSession"]["close"]);
        assert_valid::<PointerSessionEndedV3>(&fixture["pointerSession"]["ended"]);
        assert_eq!(
            fixture["pointerSession"]["adversarialCases"]
                .as_array()
                .expect("pointer adversarial cases")
                .len(),
            9
        );
        assert_valid::<InPlaceActionDirectiveV3>(&fixture["inPlaceAction"]["directive"]);
        assert_valid::<InPlaceActionObservationV3>(&fixture["inPlaceAction"]["observation"]);
        assert_valid::<BubbleDirectiveV3>(&fixture["bubble"]["directive"]);
        assert_valid::<BubbleRendererReadyV3>(&fixture["bubble"]["rendererReady"]);
        assert_valid::<BubbleRendererReadyAckV3>(&fixture["bubble"]["rendererReadyAck"]);
        assert_valid::<BubblePreparedV3>(&fixture["bubble"]["prepared"]);
        assert_valid::<BubbleCommitV3>(&fixture["bubble"]["commit"]);
        assert_valid::<BubblePresentedV3>(&fixture["bubble"]["presented"]);
        assert_valid::<BubblePresentationAcceptedV3>(&fixture["bubble"]["presentationAccepted"]);
        assert_valid::<BubbleElapsedV3>(&fixture["bubble"]["elapsed"]);
        assert_valid::<RuntimeSnapshotV3>(&fixture["snapshot"]);

        let mut unknown = fixture["snapshot"].clone();
        unknown["frontendBehavior"] = "idle".into();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(unknown).is_err());
        let mut old = fixture["snapshot"].clone();
        old["protocolVersion"] = 2.into();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(old)
            .unwrap()
            .validate()
            .is_err());

        let mut cursor = RuntimeSnapshotCursorV3::default();
        let current: RuntimeSnapshotV3 =
            serde_json::from_value(fixture["snapshot"].clone()).unwrap();
        let mut stale_value = fixture["snapshot"].clone();
        stale_value["sequence"] = 29.into();
        let stale: RuntimeSnapshotV3 = serde_json::from_value(stale_value).unwrap();
        assert!(cursor.accept(current));
        assert!(!cursor.accept(stale));
    }

    #[test]
    fn v3_rejects_conflicting_presentations_and_illegal_action_playback() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();

        let mut conflicting = fixture["snapshot"].clone();
        conflicting["activeMotionPlan"] = fixture["motion"]["walkingMidpoint"]["plan"].clone();
        conflicting["activeInPlaceAction"] = fixture["inPlaceAction"]["directive"].clone();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(conflicting)
            .unwrap()
            .validate()
            .is_err());

        let mut hidden_action = fixture["snapshot"].clone();
        hidden_action["visibility"] = "hidden".into();
        hidden_action["activeInPlaceAction"] = fixture["inPlaceAction"]["directive"].clone();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(hidden_action)
            .unwrap()
            .validate()
            .is_err());

        let mut hidden_motion = fixture["snapshot"].clone();
        hidden_motion["visibility"] = "hidden".into();
        hidden_motion["activeMotionPlan"] = fixture["motion"]["walkingMidpoint"]["plan"].clone();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(hidden_motion)
            .unwrap()
            .validate()
            .is_err());

        let mut illegal_held = fixture["inPlaceAction"]["directive"].clone();
        illegal_held["playback"] = "held".into();
        assert!(
            serde_json::from_value::<InPlaceActionDirectiveV3>(illegal_held)
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn v3_rejects_impossible_bubble_stages_and_cross_session_directives() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        for mutation in [
            serde_json::json!({"stage": "vacant"}),
            serde_json::json!({"stage": "pending", "rendererEpoch": null, "visibleRemainingMs": null}),
            serde_json::json!({"stage": "prepared", "deliveryRemainingMs": null, "visibleRemainingMs": null}),
        ] {
            let mut snapshot = fixture["snapshot"].clone();
            for (key, value) in mutation.as_object().unwrap() {
                snapshot["bubbleRuntimeState"][key] = value.clone();
            }
            assert!(serde_json::from_value::<RuntimeSnapshotV3>(snapshot)
                .unwrap()
                .validate()
                .is_err());
        }

        let mut wrong_epoch = fixture["snapshot"].clone();
        wrong_epoch["bubbleRuntimeState"]["directive"]["visibleSessionEpoch"] = 6.into();
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(wrong_epoch)
            .unwrap()
            .validate()
            .is_err());

        let mut hidden = fixture["snapshot"].clone();
        hidden["visibility"] = "hidden".into();
        hidden["activeMotionPlan"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<RuntimeSnapshotV3>(hidden)
            .unwrap()
            .validate()
            .is_err());
    }

    #[test]
    fn shared_fixture_drives_native_release_and_stale_hit_test_behavior() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let cases = fixture["pointerSession"]["adversarialCases"]
            .as_array()
            .unwrap();
        let release = cases
            .iter()
            .find(|case| case["name"] == "lost-capture-native-release")
            .unwrap();
        let stale = cases
            .iter()
            .find(|case| case["name"] == "stale-hit-test-generation")
            .unwrap();
        let mut core = PointerSessionCore::new();
        core.open(
            PointerSessionOpen {
                sequence: 1,
                session_id: release["sessionId"].as_u64().unwrap(),
                pointer_id: release["pointerId"].as_i64().unwrap(),
                occurred_at_ms: 100,
            },
            100,
            DragThreshold::new(4.0, 4.0),
        );
        assert!(core.start_drag(
            release["sessionId"].as_u64().unwrap(),
            release["pointerId"].as_i64().unwrap(),
            1,
            110,
        ));
        assert_eq!(
            core.native_sample(120, NativeButtonState::Released),
            SessionDirective::FinishDrag
        );

        let mut hit_core = PointerSessionCore::new();
        for _ in 0..stale["activeGeneration"].as_u64().unwrap() {
            hit_core.invalidate_hit_test();
        }
        assert_eq!(
            hit_core.validate_hit_test(
                stale["requestGeneration"].as_u64().unwrap(),
                stale["nativePressed"].as_bool().unwrap(),
                stale["requestedClickThrough"].as_bool().unwrap(),
            ),
            HitTestExecution::Stale
        );
    }

    fn assert_valid<T>(value: &serde_json::Value)
    where
        T: serde::de::DeserializeOwned + ValidV3,
    {
        let parsed: T = serde_json::from_value(value.clone()).unwrap();
        assert!(parsed.validate().is_ok());
    }
}
