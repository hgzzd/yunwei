use crate::environment::{DisplayMode, VisibilityReason};
use serde::{Deserialize, Serialize};

pub const SETTINGS_SCHEMA_VERSION: u32 = 4;
pub const PROTOCOL_VERSION: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RendererReadyObservation {
    pub protocol_version: u8,
    pub renderer_epoch: u64,
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub opaque_pixel_count: u32,
}

impl RendererReadyObservation {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != PROTOCOL_VERSION
            || self.renderer_epoch == 0
            || self.sequence == 0
            || self.width < 32
            || self.height < 32
            || self.width > 2_048
            || self.height > 2_048
            || self.opaque_pixel_count == 0
            || self.opaque_pixel_count > self.width.saturating_mul(self.height)
        {
            return Err("invalid renderer-ready observation");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BehaviorState {
    Idle,
    Walking,
    Jumping,
    Landing,
    Dragged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PresentationPhase {
    IdleLoop,
    WalkCycle,
    JumpPrepare,
    JumpAscend,
    JumpApex,
    JumpDescend,
    LandCompress,
    LandRecover,
    DragVisual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorldPoint {
    pub monitor_id: String,
    pub x_logical: f64,
    pub y_logical: f64,
}

impl WorldPoint {
    pub fn new(monitor_id: impl Into<String>, x_logical: f64, y_logical: f64) -> Self {
        Self {
            monitor_id: monitor_id.into(),
            x_logical,
            y_logical,
        }
    }

    pub fn is_valid(&self) -> bool {
        !self.monitor_id.trim().is_empty()
            && self.x_logical.is_finite()
            && self.y_logical.is_finite()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FootingSource {
    DesktopWorkArea,
    ForegroundWindowTop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Footing {
    pub id: String,
    pub monitor_id: String,
    pub top_y_logical: f64,
    pub min_x_logical: f64,
    pub max_x_logical: f64,
    pub source: FootingSource,
}

impl Footing {
    pub fn clamp(&self, point: &WorldPoint) -> WorldPoint {
        WorldPoint::new(
            self.monitor_id.clone(),
            point
                .x_logical
                .clamp(self.min_x_logical, self.max_x_logical),
            self.top_y_logical,
        )
    }

    pub fn contains(&self, point: &WorldPoint) -> bool {
        point.monitor_id == self.monitor_id
            && (self.min_x_logical..=self.max_x_logical).contains(&point.x_logical)
            && (point.y_logical - self.top_y_logical).abs() < f64::EPSILON
    }

    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.monitor_id.trim().is_empty()
            && self.top_y_logical.is_finite()
            && self.min_x_logical.is_finite()
            && self.max_x_logical.is_finite()
            && self.min_x_logical <= self.max_x_logical
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionKind {
    Idle,
    Walk,
    Jump,
    Landing,
    Drag,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MotionArc {
    pub apex: WorldPoint,
    pub start_offset_ms: u64,
    pub end_offset_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhaseSlice {
    pub phase: PresentationPhase,
    pub start_offset_ms: u64,
    pub duration_ms: u64,
}

impl PhaseSlice {
    pub fn new(phase: PresentationPhase, start_offset_ms: u64, duration_ms: u64) -> Self {
        Self {
            phase,
            start_offset_ms,
            duration_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MotionPlan {
    pub protocol_version: u8,
    pub sequence: u64,
    pub id: u64,
    pub kind: MotionKind,
    pub started_at_ms: u64,
    pub duration_ms: u64,
    pub from: WorldPoint,
    pub to: WorldPoint,
    pub arc: Option<MotionArc>,
    pub facing: Facing,
    pub phase_schedule: Vec<PhaseSlice>,
}

impl MotionPlan {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != PROTOCOL_VERSION
            || self.sequence == 0
            || self.id == 0
            || self.duration_ms == 0
        {
            return Err("version, id, or duration is invalid");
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

    pub fn position_at(&self, now_ms: u64) -> WorldPoint {
        let elapsed = now_ms
            .saturating_sub(self.started_at_ms)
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

pub(crate) fn sample_motion_position(
    from: &WorldPoint,
    to: &WorldPoint,
    arc: Option<&MotionArc>,
    duration_ms: u64,
    elapsed_ms: u64,
) -> WorldPoint {
    let elapsed = elapsed_ms.min(duration_ms);
    if let Some(arc) = arc {
        if elapsed <= arc.start_offset_ms {
            return from.clone();
        }
        if elapsed >= arc.end_offset_ms {
            return to.clone();
        }
        let t = (elapsed - arc.start_offset_ms) as f64
            / (arc.end_offset_ms - arc.start_offset_ms) as f64;
        let inverse = 1.0 - t;
        return WorldPoint::new(
            from.monitor_id.clone(),
            inverse * inverse * from.x_logical
                + 2.0 * inverse * t * arc.apex.x_logical
                + t * t * to.x_logical,
            inverse * inverse * from.y_logical
                + 2.0 * inverse * t * arc.apex.y_logical
                + t * t * to.y_logical,
        );
    }
    let progress = elapsed as f64 / duration_ms as f64;
    WorldPoint::new(
        from.monitor_id.clone(),
        from.x_logical + (to.x_logical - from.x_logical) * progress,
        from.y_logical + (to.y_logical - from.y_logical) * progress,
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeSnapshot {
    pub protocol_version: u8,
    pub sequence: u64,
    pub behavior: BehaviorState,
    pub position: WorldPoint,
    pub footing: Footing,
    pub active_plan: Option<MotionPlan>,
    pub display_mode: DisplayMode,
    pub manually_hidden: bool,
    pub visibility_reason: Option<VisibilityReason>,
}

impl RuntimeSnapshot {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != PROTOCOL_VERSION || self.sequence == 0 {
            return Err("snapshot version or sequence is invalid");
        }
        if !self.position.is_valid()
            || !self.footing.is_valid()
            || self.position.monitor_id != self.footing.monitor_id
        {
            return Err("snapshot position or footing is invalid");
        }
        if let Some(plan) = &self.active_plan {
            plan.validate()?;
            if plan.sequence >= self.sequence
                || plan.from.monitor_id != self.position.monitor_id
                || plan.to.monitor_id != self.position.monitor_id
            {
                return Err("snapshot plan is invalid");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind",
    deny_unknown_fields
)]
pub enum InputObservation {
    SingleClick {
        occurred_at_ms: u64,
    },
    RepeatedClick {
        occurred_at_ms: u64,
        count: u8,
        duration_ms: u64,
    },
    Hover {
        occurred_at_ms: u64,
        duration_ms: u64,
    },
    Petting {
        occurred_at_ms: u64,
        duration_ms: u64,
        path_length: f64,
    },
}

impl InputObservation {
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::SingleClick { .. } => Ok(()),
            Self::RepeatedClick {
                count, duration_ms, ..
            } if (2..=8).contains(count) && *duration_ms > 0 => Ok(()),
            Self::Hover { duration_ms, .. } if *duration_ms > 0 => Ok(()),
            Self::Petting {
                duration_ms,
                path_length,
                ..
            } if *duration_ms > 0 && path_length.is_finite() && *path_length > 0.0 => Ok(()),
            _ => Err("input observation fields are invalid"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationObservation {
    pub protocol_version: u8,
    pub plan_id: u64,
    pub phase: PresentationPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PetScale {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum HitTestMode {
    #[default]
    Smart,
    ClickThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PositionMode {
    #[default]
    Fixed,
    FollowFooting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RhythmPreset {
    Calm,
    #[default]
    Default,
    Lively,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SpeechFrequency {
    Quiet,
    Reduced,
    #[default]
    Default,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HomeAnchor {
    pub monitor_id: Option<String>,
    pub normalized_anchor_x: f64,
    pub normalized_anchor_y: f64,
    pub reference: AnchorReference,
    pub footing_preference: FootingSource,
    pub last_known_good_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AnchorReference {
    #[default]
    SpriteBottomCenter,
}

impl Default for HomeAnchor {
    fn default() -> Self {
        Self {
            monitor_id: None,
            normalized_anchor_x: 0.86,
            normalized_anchor_y: 1.0,
            reference: AnchorReference::SpriteBottomCenter,
            footing_preference: FootingSource::DesktopWorkArea,
            last_known_good_at_ms: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyWindowPosition {
    pub monitor_id: Option<String>,
    pub normalized_x: f64,
    pub normalized_y: f64,
}

impl PetScale {
    pub fn logical_pixels(self) -> u32 {
        match self {
            Self::Small => 120,
            Self::Medium => 180,
            Self::Large => 260,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PetSettings {
    pub schema_version: u32,
    pub scale: PetScale,
    pub sound_enabled: bool,
    pub autostart_enabled: bool,
    pub hit_test_mode: HitTestMode,
    pub position_mode: PositionMode,
    pub home_anchor: HomeAnchor,
    #[serde(skip)]
    pub(crate) legacy_window_position: Option<LegacyWindowPosition>,
    #[serde(skip)]
    pub(crate) future_schema_version: Option<u32>,
    pub rhythm_preset: RhythmPreset,
    pub speech_frequency: SpeechFrequency,
    pub display_mode: DisplayMode,
    pub hide_rules: Vec<crate::environment::HideRule>,
    pub tutorial_step: u8,
}

impl Default for PetSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            scale: PetScale::Medium,
            sound_enabled: false,
            autostart_enabled: false,
            hit_test_mode: HitTestMode::Smart,
            position_mode: PositionMode::Fixed,
            home_anchor: HomeAnchor::default(),
            legacy_window_position: None,
            future_schema_version: None,
            rhythm_preset: RhythmPreset::Default,
            speech_frequency: SpeechFrequency::Default,
            display_mode: DisplayMode::AboveNormalWindows,
            hide_rules: Vec::new(),
            tutorial_step: 0,
        }
    }
}

impl PetSettings {
    pub fn normalize(&mut self) {
        self.schema_version = SETTINGS_SCHEMA_VERSION;
        if !self.home_anchor.normalized_anchor_x.is_finite() {
            self.home_anchor.normalized_anchor_x = HomeAnchor::default().normalized_anchor_x;
        }
        self.home_anchor.normalized_anchor_x = self.home_anchor.normalized_anchor_x.clamp(0.0, 1.0);
        if !self.home_anchor.normalized_anchor_y.is_finite() {
            self.home_anchor.normalized_anchor_y = HomeAnchor::default().normalized_anchor_y;
        }
        self.home_anchor.normalized_anchor_y = self.home_anchor.normalized_anchor_y.clamp(0.0, 1.0);
        self.tutorial_step = self.tutorial_step.min(3);
        self.home_anchor.monitor_id = self.home_anchor.monitor_id.take().and_then(|id| {
            let trimmed = id.trim();
            (!trimmed.is_empty() && trimmed.len() <= 256).then(|| trimmed.to_owned())
        });
        let mut seen = std::collections::HashSet::new();
        for rule in &mut self.hide_rules {
            rule.app_id = rule.app_id.trim().to_owned();
        }
        self.hide_rules.retain(|rule| {
            !rule.app_id.trim().is_empty()
                && rule.app_id.len() <= 256
                && seen.insert(rule.app_id.clone())
                && seen.len() <= 32
        });
    }

    pub(crate) fn from_persisted_value(value: serde_json::Value) -> (Self, bool, bool) {
        let defaults = Self::default();
        let Some(object) = value.as_object() else {
            return (defaults, true, false);
        };
        let schema_version = object
            .get("schemaVersion")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or_default();
        let migrated_legacy = schema_version < SETTINGS_SCHEMA_VERSION;
        let future_schema_version =
            (schema_version > SETTINGS_SCHEMA_VERSION).then_some(schema_version);
        let mut invalid = object
            .get("schemaVersion")
            .is_some_and(|_| schema_version != SETTINGS_SCHEMA_VERSION);

        fn parsed<T: for<'de> Deserialize<'de> + Clone>(
            object: &serde_json::Map<String, serde_json::Value>,
            key: &str,
            fallback: T,
            invalid: &mut bool,
        ) -> T {
            match object.get(key) {
                None => fallback,
                Some(value) => match serde_json::from_value(value.clone()) {
                    Ok(value) => value,
                    Err(_) => {
                        *invalid = true;
                        fallback
                    }
                },
            }
        }

        let legacy_window_position = if schema_version < 4 {
            let (monitor_id, normalized_x, normalized_y) = if schema_version < 2 {
                (
                    parsed(object, "monitorId", None, &mut invalid),
                    parsed(
                        object,
                        "normalizedX",
                        defaults.home_anchor.normalized_anchor_x,
                        &mut invalid,
                    ),
                    1.0,
                )
            } else {
                let legacy: serde_json::Value =
                    parsed(object, "safePosition", serde_json::json!({}), &mut invalid);
                (
                    legacy
                        .get("monitorId")
                        .and_then(|value| serde_json::from_value(value.clone()).ok())
                        .flatten(),
                    legacy
                        .get("normalizedX")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(defaults.home_anchor.normalized_anchor_x),
                    legacy
                        .get("normalizedY")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(1.0),
                )
            };
            Some(LegacyWindowPosition {
                monitor_id,
                normalized_x,
                normalized_y,
            })
        } else {
            None
        };
        let home_anchor = parsed(
            object,
            "homeAnchor",
            defaults.home_anchor.clone(),
            &mut invalid,
        );

        let mut settings = Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            scale: parsed(object, "scale", defaults.scale, &mut invalid),
            sound_enabled: parsed(object, "soundEnabled", defaults.sound_enabled, &mut invalid),
            autostart_enabled: parsed(
                object,
                "autostartEnabled",
                defaults.autostart_enabled,
                &mut invalid,
            ),
            hit_test_mode: parsed(object, "hitTestMode", defaults.hit_test_mode, &mut invalid),
            position_mode: parsed(object, "positionMode", defaults.position_mode, &mut invalid),
            home_anchor,
            legacy_window_position,
            future_schema_version,
            rhythm_preset: parsed(object, "rhythmPreset", defaults.rhythm_preset, &mut invalid),
            speech_frequency: parsed(
                object,
                "speechFrequency",
                defaults.speech_frequency,
                &mut invalid,
            ),
            display_mode: parsed(object, "displayMode", defaults.display_mode, &mut invalid),
            hide_rules: parsed(object, "hideRules", defaults.hide_rules, &mut invalid),
            tutorial_step: parsed(object, "tutorialStep", defaults.tutorial_step, &mut invalid),
        };
        if schema_version < SETTINGS_SCHEMA_VERSION {
            settings.position_mode = PositionMode::Fixed;
        }
        let before_normalize = settings.clone();
        settings.normalize();
        invalid |= settings != before_normalize;
        (settings, invalid, migrated_legacy)
    }
}

impl<'de> Deserialize<'de> for PetSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::from_persisted_value(value).0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    pub scale: Option<PetScale>,
    pub sound_enabled: Option<bool>,
    pub autostart_enabled: Option<bool>,
    pub hit_test_mode: Option<HitTestMode>,
    pub position_mode: Option<PositionMode>,
    pub rhythm_preset: Option<RhythmPreset>,
    pub speech_frequency: Option<SpeechFrequency>,
    pub display_mode: Option<DisplayMode>,
    pub hide_rules: Option<Vec<crate::environment::HideRule>>,
    pub monitor_id: Option<Option<String>>,
    pub normalized_anchor_x: Option<f64>,
}

impl SettingsPatch {
    pub fn apply(self, settings: &mut PetSettings) {
        if let Some(value) = self.scale {
            settings.scale = value;
        }
        if let Some(value) = self.sound_enabled {
            settings.sound_enabled = value;
        }
        if let Some(value) = self.autostart_enabled {
            settings.autostart_enabled = value;
        }
        if let Some(value) = self.hit_test_mode {
            settings.hit_test_mode = value;
        }
        if let Some(value) = self.position_mode {
            settings.position_mode = value;
        }
        if let Some(value) = self.rhythm_preset {
            settings.rhythm_preset = value;
        }
        if let Some(value) = self.speech_frequency {
            settings.speech_frequency = value;
        }
        if let Some(value) = self.display_mode {
            settings.display_mode = value;
        }
        if let Some(value) = self.hide_rules {
            settings.hide_rules = value;
        }
        if let Some(value) = self.monitor_id {
            settings.home_anchor.monitor_id = value;
        }
        if let Some(value) = self.normalized_anchor_x {
            settings.home_anchor.normalized_anchor_x = value;
        }
        settings.normalize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Facing {
    Left,
    Right,
}

impl Facing {
    pub fn reverse(&mut self) {
        *self = match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BubbleCategory {
    Greeting,
    Click,
    Petting,
    Drag,
    Ambient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BubbleAnchor {
    AbovePet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BubbleReplacePolicy {
    ReplaceCurrent,
    OnlyIfVacant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BubbleDirective {
    pub protocol_version: u8,
    pub sequence: u64,
    pub id: u64,
    pub category: BubbleCategory,
    pub text: String,
    pub anchor: BubbleAnchor,
    pub issued_at_ms: u64,
    pub duration_ms: u64,
    pub replace_policy: BubbleReplacePolicy,
}

impl BubbleDirective {
    pub fn validate(&self) -> Result<(), &'static str> {
        let text_length = self.text.trim().chars().count();
        if self.protocol_version != PROTOCOL_VERSION || self.sequence == 0 || self.id == 0 {
            return Err("bubble directive version, id, or sequence is invalid");
        }
        if !(1..=120).contains(&text_length) || !(1_000..=10_000).contains(&self.duration_ms) {
            return Err("bubble directive text or duration is invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BubbleExpiredKind {
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BubbleExpiredObservation {
    pub protocol_version: u8,
    pub sequence: u64,
    pub id: u64,
    pub kind: BubbleExpiredKind,
}

impl BubbleExpiredObservation {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version == PROTOCOL_VERSION && self.sequence > 0 && self.id > 0 {
            Ok(())
        } else {
            Err("bubble expiry version, id, or sequence is invalid")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TutorialBubbleDirective {
    pub protocol_version: u8,
    pub sequence: u64,
    pub id: u64,
    pub visible: bool,
    pub text: Option<String>,
}

impl TutorialBubbleDirective {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != PROTOCOL_VERSION || self.sequence == 0 || self.id == 0 {
            return Err("tutorial directive version, id, or sequence is invalid");
        }
        match (self.visible, self.text.as_deref()) {
            (true, Some(text)) if !text.trim().is_empty() => Ok(()),
            (false, None) => Ok(()),
            _ => Err("tutorial directive visibility and text are inconsistent"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisibilityPayload {
    pub visible: bool,
    pub manually_hidden: bool,
    pub fullscreen_hidden: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m3_input_observations_are_strict_timestamped_facts() {
        let repeated: InputObservation = serde_json::from_value(serde_json::json!({
            "kind": "repeatedClick", "occurredAtMs": 500, "count": 3, "durationMs": 240
        }))
        .expect("repeated click parses");
        assert_eq!(
            repeated,
            InputObservation::RepeatedClick {
                occurred_at_ms: 500,
                count: 3,
                duration_ms: 240,
            }
        );
        assert!(
            serde_json::from_value::<InputObservation>(serde_json::json!({
                "kind": "singleClick"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<InputObservation>(serde_json::json!({
                "kind": "dragEnded", "occurredAtMs": 9, "pointerXPhysical": 10.0,
                "pointerYPhysical": 20.0
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<InputObservation>(serde_json::json!({
                "kind": "hover", "occurredAtMs": 20, "durationMs": 1200, "text": "local"
            }))
            .is_err()
        );
    }

    #[test]
    fn m3_bubble_directive_has_strict_bounded_protocol_fields() {
        let directive = BubbleDirective {
            protocol_version: PROTOCOL_VERSION,
            sequence: 2,
            id: 4,
            category: BubbleCategory::Click,
            text: "轻点，我又不是刷新按钮。".into(),
            anchor: BubbleAnchor::AbovePet,
            issued_at_ms: 1_000,
            duration_ms: 2_800,
            replace_policy: BubbleReplacePolicy::ReplaceCurrent,
        };
        assert!(directive.validate().is_ok());
        assert!(BubbleDirective {
            duration_ms: 999,
            ..directive.clone()
        }
        .validate()
        .is_err());
        assert!(BubbleDirective {
            text: " ".into(),
            ..directive.clone()
        }
        .validate()
        .is_err());
        assert!(BubbleDirective {
            protocol_version: 1,
            ..directive
        }
        .validate()
        .is_err());

        let expired: BubbleExpiredObservation = serde_json::from_value(serde_json::json!({
            "protocolVersion": 2, "sequence": 2, "id": 4, "kind": "expired"
        }))
        .expect("expiry parses");
        assert!(expired.validate().is_ok());
    }

    #[test]
    fn m3_shared_protocol_fixture_is_consumed_by_rust() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m3-personality-interaction.json"
        ))
        .expect("M3 fixture parses");
        assert_eq!(fixture["protocolVersion"], PROTOCOL_VERSION);
        for case in fixture["inputCases"].as_array().expect("input cases") {
            let observation: InputObservation = serde_json::from_value(case["observation"].clone())
                .expect("fixture input observation");
            assert!(observation.validate().is_ok());
        }
        for case in fixture["bubbleCases"].as_array().expect("bubble cases") {
            let directive: BubbleDirective = serde_json::from_value(case["directive"].clone())
                .expect("fixture bubble directive");
            assert!(directive.validate().is_ok());
        }
        for case in fixture["expiryCases"].as_array().expect("expiry cases") {
            let observation: BubbleExpiredObservation =
                serde_json::from_value(case["observation"].clone())
                    .expect("fixture expiry observation");
            assert!(observation.validate().is_ok());
        }
        assert!(serde_json::from_value::<BubbleDirective>(
            fixture["staleAndInvalid"][0]["directive"].clone()
        )
        .expect("unknown version is structurally parseable")
        .validate()
        .is_err());
    }

    #[test]
    fn m1_motion_plan_requires_a_contiguous_phase_schedule() {
        let plan = MotionPlan {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
            id: 3,
            kind: MotionKind::Jump,
            started_at_ms: 1_000,
            duration_ms: 1_500,
            from: WorldPoint::new("primary", 100.0, 420.0),
            to: WorldPoint::new("primary", 196.0, 420.0),
            arc: Some(MotionArc {
                apex: WorldPoint::new("primary", 148.0, 348.0),
                start_offset_ms: 220,
                end_offset_ms: 940,
            }),
            facing: Facing::Right,
            phase_schedule: vec![
                PhaseSlice::new(PresentationPhase::JumpPrepare, 0, 220),
                PhaseSlice::new(PresentationPhase::JumpAscend, 220, 180),
                PhaseSlice::new(PresentationPhase::JumpApex, 400, 220),
                PhaseSlice::new(PresentationPhase::JumpDescend, 620, 320),
                PhaseSlice::new(PresentationPhase::LandCompress, 940, 240),
                PhaseSlice::new(PresentationPhase::LandRecover, 1_180, 320),
            ],
        };

        assert!(plan.validate().is_ok());
    }

    #[test]
    fn m1_shared_jump_fixture_is_valid_for_rust_producer_and_consumer() {
        let plan: MotionPlan =
            serde_json::from_str(include_str!("../../tests/fixtures/protocol/m1-jump.json"))
                .expect("shared jump fixture parses");
        assert!(plan.validate().is_ok());
        assert_eq!(
            serde_json::to_value(plan).unwrap()["protocolVersion"],
            PROTOCOL_VERSION
        );
    }

    #[test]
    fn m1_shared_startup_snapshot_fixture_is_valid() {
        let snapshot: RuntimeSnapshot = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m1-startup-snapshot.json"
        ))
        .expect("shared startup snapshot parses");
        assert!(snapshot.validate().is_ok());
    }

    #[test]
    fn m2_runtime_snapshot_requires_explicit_environment_fields() {
        let snapshot: RuntimeSnapshot = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m1-startup-snapshot.json"
        ))
        .expect("v2 snapshot parses");
        assert_eq!(
            snapshot.display_mode,
            crate::environment::DisplayMode::AboveNormalWindows
        );
    }

    #[test]
    fn m2_shared_dual_monitor_fixture_deserializes() {
        let fixture = include_str!("../../tests/fixtures/protocol/m2-dual-monitor-150.json");
        let snapshot: RuntimeSnapshot = serde_json::from_str(fixture).expect("M2 fixture");
        assert_eq!(snapshot.footing.source, FootingSource::ForegroundWindowTop);
        assert!(snapshot.validate().is_ok());
    }

    #[test]
    fn m1_rejects_unknown_versions_and_invalid_coordinates() {
        let mut plan: MotionPlan =
            serde_json::from_str(include_str!("../../tests/fixtures/protocol/m1-jump.json"))
                .unwrap();
        plan.protocol_version = 3;
        assert!(plan.validate().is_err());
        plan.protocol_version = PROTOCOL_VERSION;
        plan.to.x_logical = f64::NAN;
        assert!(plan.validate().is_err());
    }

    #[test]
    fn settings_are_normalized_after_a_patch() {
        let mut settings = PetSettings::default();
        SettingsPatch {
            normalized_anchor_x: Some(9.0),
            monitor_id: Some(Some("  ".into())),
            ..Default::default()
        }
        .apply(&mut settings);

        assert_eq!(settings.home_anchor.normalized_anchor_x, 1.0);
        assert_eq!(settings.tutorial_step, 0);
        assert_eq!(settings.home_anchor.monitor_id, None);
    }

    #[test]
    fn settings_v4_defaults_have_one_bottom_center_home_anchor() {
        let settings = PetSettings::default();
        let value = serde_json::to_value(&settings).unwrap();

        assert_eq!(settings.schema_version, 4);
        assert_eq!(settings.hit_test_mode, HitTestMode::Smart);
        assert_eq!(settings.position_mode, PositionMode::Fixed);
        assert_eq!(settings.rhythm_preset, RhythmPreset::Default);
        assert_eq!(settings.speech_frequency, SpeechFrequency::Default);
        assert_eq!(settings.home_anchor.normalized_anchor_x, 0.86);
        assert_eq!(settings.home_anchor.normalized_anchor_y, 1.0);
        assert_eq!(
            settings.home_anchor.reference,
            AnchorReference::SpriteBottomCenter
        );
        assert!(value.get("homeAnchor").is_some());
        assert!(value.get("safePosition").is_none());
        assert!(value.get("monitorId").is_none());
        assert!(value.get("normalizedX").is_none());
    }

    #[test]
    fn m4_patch_updates_and_normalizes_the_canonical_safe_position() {
        let mut settings = PetSettings::default();
        SettingsPatch {
            hit_test_mode: Some(HitTestMode::ClickThrough),
            position_mode: Some(PositionMode::Fixed),
            rhythm_preset: Some(RhythmPreset::Calm),
            speech_frequency: Some(SpeechFrequency::Quiet),
            monitor_id: Some(Some("  ".into())),
            normalized_anchor_x: Some(9.0),
            ..Default::default()
        }
        .apply(&mut settings);

        assert_eq!(settings.hit_test_mode, HitTestMode::ClickThrough);
        assert_eq!(settings.position_mode, PositionMode::Fixed);
        assert_eq!(settings.rhythm_preset, RhythmPreset::Calm);
        assert_eq!(settings.speech_frequency, SpeechFrequency::Quiet);
        assert_eq!(settings.home_anchor.monitor_id, None);
        assert_eq!(settings.home_anchor.normalized_anchor_x, 1.0);
    }

    #[test]
    fn tutorial_bubble_directive_requires_a_v2_id_sequence_and_consistent_visibility() {
        let visible = TutorialBubbleDirective {
            protocol_version: PROTOCOL_VERSION,
            sequence: 1,
            id: 1,
            visible: true,
            text: Some("点我一下？".into()),
        };
        assert!(visible.validate().is_ok());

        assert!(TutorialBubbleDirective {
            protocol_version: 1,
            ..visible.clone()
        }
        .validate()
        .is_err());
        assert!(TutorialBubbleDirective {
            visible: false,
            ..visible
        }
        .validate()
        .is_err());
    }
}
