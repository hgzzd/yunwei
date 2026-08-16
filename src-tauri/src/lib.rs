mod behavior;
mod bubble_delivery;
mod diagnostics;
mod drop_transaction;
mod effect_dispatcher;
mod environment;
mod follow_position;
mod home_anchor;
mod lifecycle;
mod liveness;
mod model;
mod platform;
mod pointer_native;
mod pointer_session;
mod product_settings;
mod renderer_bootstrap;
mod runtime_core;
mod runtime_driver;
mod runtime_protocol;
mod settings;
mod speech;
#[cfg(test)]
mod terminal_position;
mod window_motion;
mod window_policy;

use behavior::{BehaviorPlanner, Lcg, PlannerConfig};
use bubble_delivery::{BubbleCloseReason, BubbleDeliveryCore, BubbleEffect};
use diagnostics::{
    DiagnosticComponent, DiagnosticErrorCode, DiagnosticEvent, DiagnosticLevel,
    DiagnosticOperation, DiagnosticOutcome, DiagnosticRecord, DiagnosticRecorder,
    FileDiagnosticSink, RecordOutcome, RuntimeActionSource, RuntimeBubbleSource,
    RuntimeEnvironmentVisibilityReason, RuntimeLatencyBucket, RuntimeMilestone,
    RuntimeMilestoneEvent, RuntimeMotionKind, RuntimeOutcome, RuntimeResultCode,
    RuntimeSessionReason, RuntimeStage,
};
use drop_transaction::{
    execute_fixed_drop, execute_transient_drop, DropFailure, DropPlacement, DropTransactionOutcome,
    DropTransactionPort,
};
use effect_dispatcher::{DiagnosticPriority, RuntimeEffectDispatcher};
use environment::{EnvironmentPolicy, EnvironmentPort, RecoveryPosition, VisibilityReason};
use follow_position::FollowPositionState;
use home_anchor::{home_window_position, migrate_legacy_window_position, HomeGeometry};
use lifecycle::{ActivationStatus, AutostartPort, InstanceWindowPort, ResourceStatus};
use liveness::{ActionAvailability, InteractionAction, LivenessScheduler};
use model::{
    AnimationObservation, Footing, FootingSource, HitTestMode as SettingsHitTestMode,
    InputObservation, MotionPlan, PetScale, PetSettings, PositionMode, RendererReadyObservation,
    RuntimeSnapshot, SettingsPatch, TutorialBubbleDirective, VisibilityPayload, WorldPoint,
    PROTOCOL_VERSION,
};
use pointer_native::{NativePointerPort, SystemNativePointer};
use pointer_session::{
    ClientCloseReason, DragThreshold, HitTestExecution, NativeButtonState, PointerPresentation,
    PointerPresentationStage, PointerSessionCore, PointerSessionOpen, PointerSessionOutcome,
    SessionDirective,
};
use product_settings::{
    DiagnosticStatus, RecoveryKind, RecoveryStatus, SettingsError, SettingsFailure,
    SettingsRequest, SettingsSnapshot, SettingsTransactionPort,
};
use renderer_bootstrap::{
    activate_transparent_renderer, commit_renderer_ready, RendererBootstrapPort,
};
use runtime_core::{RuntimeCore, RuntimeEffect, RuntimeEvent};
use runtime_driver::{RuntimeClockGuard, RuntimeDeadlines, SnapshotEmissionGate};
use runtime_protocol::{
    BubbleDirectiveV3, BubbleElapsedV3, BubblePreparedV3, BubblePresentedV3, BubbleReadyOutcomeV3,
    BubbleRendererReadyAckV3, BubbleRendererReadyV3, BubbleRuntimeStateV3, BubbleSourceV3,
    InPlaceActionObservationV3, InPlaceActionResultV3, InputObservationKindV3, InputObservationV3,
    MotionPlanV3, PointerPresentationStageV3, PointerPresentationV3, PointerSessionAckV3,
    PointerSessionCloseReasonV3, PointerSessionCloseV3, PointerSessionEndOutcomeV3,
    PointerSessionEndedV3, PointerSessionOpenV3, PointerSessionOutcomeV3, RuntimeSnapshotV3,
    RuntimeVisibilityV3, ValidV3, RUNTIME_PROTOCOL_VERSION,
};
use settings::{SettingsRecovery, SettingsStore};
use speech::{ActivityState, SpeechContext, SpeechEffect, SpeechEngine, SpeechLcg, SpeechStimulus};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuBuilder},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};
use window_motion::{execute_window_motion, WindowMotionPort};
use window_policy::{
    decide_hit_test, resolve_bubble_placement, HitRegionFacts, HitTestCommand,
    HitTestMode as PolicyHitTestMode, MonitorWorkArea, WindowSize,
};

#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;

const PET_WINDOW: &str = "pet";
const BUBBLE_WINDOW: &str = "bubble";
const SETTINGS_WINDOW: &str = "settings";
const BUBBLE_WIDTH: u32 = 260;
const BUBBLE_HEIGHT: u32 = 96;
const ENVIRONMENT_POLL_MS: u64 = 1_000;
const SMART_HIT_TEST_POLL_MS: u64 = 50;
const POINTER_SESSION_ENDED_EVENT: &str = "runtime://pointer-session-ended";

struct CoreState {
    store: SettingsStore,
    diagnostics: Mutex<DiagnosticRuntime>,
    diagnostic_degraded: AtomicBool,
    logging_degraded: AtomicBool,
    settings_transaction: Mutex<()>,
    window_motion_transaction: Mutex<()>,
    effects: Arc<RuntimeEffectDispatcher<RuntimeEffect, PersistenceEffect, DiagnosticRecord>>,
    pointer_session: Mutex<PointerSessionCore>,
    drag_threshold_physical: (f64, f64),
    pointer_scale_factor_bits: AtomicU64,
    runtime: Mutex<RuntimeData>,
}

struct PersistenceEffect {
    settings: PetSettings,
    result: mpsc::Sender<Result<(), String>>,
}

struct DiagnosticRuntime {
    recorder: DiagnosticRecorder,
    sink: FileDiagnosticSink,
}

struct RuntimeData {
    settings: PetSettings,
    manually_hidden: bool,
    visibility_reason: Option<VisibilityReason>,
    environment_policy: EnvironmentPolicy,
    follow_position: FollowPositionState,
    drag: Option<DragState>,
    planner: BehaviorPlanner<Lcg>,
    liveness: LivenessScheduler<Lcg>,
    next_runtime_snapshot_sequence: u64,
    runtime_core: RuntimeCore,
    pointer_scale_factor: f64,
    speech: SpeechEngine<SpeechLcg>,
    bubble_delivery: BubbleDeliveryCore,
    tutorial_bubble: TutorialBubbleDirective,
    next_tutorial_bubble_id: u64,
    next_tutorial_bubble_sequence: u64,
    next_settings_sequence: u64,
    settings_recovery: RecoveryKind,
    hit_region: Option<HitRegionFacts>,
    last_hit_sequence: u64,
    last_ignore_cursor_events: Option<bool>,
    last_presentation_sequence: u64,
    renderer_epoch: u64,
    presentation_ready: bool,
    bubble_safe: bool,
    position_recovery: PositionRecoveryState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PositionRecoveryState {
    Healthy,
    NeedsRetry,
}

impl PositionRecoveryState {
    fn needs_retry(self) -> bool {
        self == Self::NeedsRetry
    }

    fn confirm_native_recovery(&mut self) {
        *self = Self::Healthy;
    }
}

#[derive(Clone)]
struct DragState {
    offset_x: f64,
    offset_y: f64,
    monitor_areas: Vec<MonitorArea>,
    origin_position: WorldPoint,
    origin_footing: Footing,
}

struct MenuHandles {
    menu: Menu<tauri::Wry>,
    visible: CheckMenuItem<tauri::Wry>,
    sound: CheckMenuItem<tauri::Wry>,
    autostart: CheckMenuItem<tauri::Wry>,
    small: CheckMenuItem<tauri::Wry>,
    medium: CheckMenuItem<tauri::Wry>,
    large: CheckMenuItem<tauri::Wry>,
}

#[derive(Clone)]
struct MonitorArea {
    id: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale_factor: f64,
}

#[derive(Clone)]
struct PlannerPlacement {
    area: MonitorArea,
    pet_size_physical: u32,
    footing: Footing,
    anchor: WorldPoint,
}

impl MonitorArea {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && x < f64::from(self.x) + f64::from(self.width)
            && y >= f64::from(self.y)
            && y < f64::from(self.y) + f64::from(self.height)
    }
}

fn drag_target_monitor<'a>(
    areas: &'a [MonitorArea],
    cursor_x: f64,
    cursor_y: f64,
    fallback_monitor_id: &str,
) -> Option<&'a MonitorArea> {
    areas
        .iter()
        .find(|area| area.contains(cursor_x, cursor_y))
        .or_else(|| areas.iter().find(|area| area.id == fallback_monitor_id))
        .or_else(|| areas.first())
}

fn lock_runtime(state: &CoreState) -> std::sync::MutexGuard<'_, RuntimeData> {
    state
        .runtime
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn effective_visible(data: &RuntimeData) -> bool {
    !data.manually_hidden
        && data.visibility_reason.is_none()
        && data.position_recovery == PositionRecoveryState::Healthy
}

fn window_visible(data: &RuntimeData) -> bool {
    effective_visible(data) && data.presentation_ready
}

#[derive(Clone, Copy)]
struct WindowVisibility {
    pet_visible: bool,
    bubble_visible: bool,
    payload: VisibilityPayload,
}

fn window_visibility(data: &RuntimeData) -> WindowVisibility {
    // A transparent, input-suppressed pet HWND must remain visible while its
    // WebView paints the first validated frame. Hiding it while
    // `presentation_ready` is false suspends WebView2 and makes readiness
    // impossible. Interaction, liveness, and bubble visibility remain gated
    // by `window_visible` below.
    let pet_visible = effective_visible(data);
    let presentation_visible = window_visible(data);
    WindowVisibility {
        pet_visible,
        bubble_visible: presentation_visible
            && data.bubble_safe
            && data.bubble_delivery.window_should_be_visible(),
        payload: visibility_payload(data),
    }
}

fn visibility_payload(data: &RuntimeData) -> VisibilityPayload {
    VisibilityPayload {
        visible: effective_visible(data),
        manually_hidden: data.manually_hidden,
        fullscreen_hidden: data.visibility_reason == Some(VisibilityReason::Fullscreen),
    }
}

fn apply_window_visibility_state<R: Runtime>(app: &AppHandle<R>, visibility: WindowVisibility) {
    if let Some(pet) = app.get_webview_window(PET_WINDOW) {
        if visibility.pet_visible {
            let _ = pet.show();
        } else {
            let _ = pet.hide();
        }
    }
    if let Some(bubble) = app.get_webview_window(BUBBLE_WINDOW) {
        if visibility.bubble_visible {
            let _ = bubble.show();
        } else {
            let _ = bubble.hide();
        }
    }
    let _ = app.emit("pet://visibility", visibility.payload);
}

fn save_settings(state: &CoreState, settings: &PetSettings) -> Result<(), String> {
    let (result_tx, result_rx) = mpsc::channel();
    state.effects.submit_persistence(PersistenceEffect {
        settings: settings.clone(),
        result: result_tx,
    });
    result_rx
        .recv()
        .map_err(|_| "设置持久化工作线程不可用".to_owned())?
}

fn recovery_kind(recovery: SettingsRecovery) -> RecoveryKind {
    match recovery {
        SettingsRecovery::Clean | SettingsRecovery::DefaultedMissing => RecoveryKind::Clean,
        SettingsRecovery::MigratedLegacy => RecoveryKind::Migrated,
        SettingsRecovery::RecoveredCorrupt => RecoveryKind::RecoveredCorrupt,
        SettingsRecovery::NormalizedInvalid | SettingsRecovery::RecoveredUnreadable => {
            RecoveryKind::RecoveredInvalid
        }
    }
}

fn settings_snapshot(state: &CoreState, data: &mut RuntimeData) -> SettingsSnapshot {
    let snapshot = SettingsSnapshot {
        protocol_version: PROTOCOL_VERSION,
        sequence: data.next_settings_sequence,
        settings: data.settings.clone(),
        recovery_status: RecoveryStatus {
            kind: data.settings_recovery,
            message: None,
        },
        diagnostic_status: DiagnosticStatus {
            logging_available: !state.logging_degraded.load(Ordering::Acquire),
            degraded: state.diagnostic_degraded.load(Ordering::Acquire),
            message: None,
        },
    };
    data.next_settings_sequence = data.next_settings_sequence.saturating_add(1);
    snapshot
}

fn runtime_snapshot(data: &mut RuntimeData, now_ms: u64) -> RuntimeSnapshot {
    let mut snapshot = data.planner.runtime_snapshot(now_ms);
    snapshot.display_mode = data.environment_policy.display_mode;
    snapshot.manually_hidden = data.manually_hidden;
    snapshot.visibility_reason = data.visibility_reason;
    snapshot
}

fn sync_liveness_visibility(data: &mut RuntimeData) {
    let visible = window_visible(data);
    let rhythm = data.settings.rhythm_preset;
    let previous_epoch = data.liveness.visible_session_epoch();
    data.liveness
        .sync_visibility(visible, monotonic_ms(), rhythm);
    if visible && data.liveness.visible_session_epoch() != previous_epoch {
        data.speech.begin_visible_session(
            current_ms(),
            tutorial_text(data.settings.tutorial_step).is_some(),
        );
    }
}

fn authoritative_runtime_snapshot_v3(
    data: &mut RuntimeData,
    pointer_presentation: Option<PointerPresentationV3>,
    wall_now_ms: u64,
    liveness_now_ms: u64,
) -> RuntimeSnapshotV3 {
    let visible = window_visible(data);
    let active_action = visible
        .then(|| data.liveness.active_action(liveness_now_ms))
        .flatten();
    let active_action_remaining_ms = active_action
        .as_ref()
        .and_then(|_| data.liveness.active_action_remaining_ms(liveness_now_ms));
    let active_motion_plan = if visible && active_action.is_none() {
        let plan = data.planner.active_plan();
        (!matches!(plan.kind, model::MotionKind::Idle))
            .then(|| MotionPlanV3::from_authoritative(plan, wall_now_ms))
    } else {
        None
    };
    let nested_sequence = active_motion_plan
        .as_ref()
        .map(|plan| plan.sequence)
        .into_iter()
        .chain(active_action.as_ref().map(|action| action.sequence))
        .chain(
            data.bubble_delivery
                .snapshot(liveness_now_ms)
                .directive
                .as_ref()
                .map(|directive| directive.sequence),
        )
        .max()
        .unwrap_or(0);
    let sequence = data
        .next_runtime_snapshot_sequence
        .max(nested_sequence.saturating_add(1));
    data.next_runtime_snapshot_sequence = sequence.saturating_add(1);
    let snapshot = RuntimeSnapshotV3 {
        protocol_version: RUNTIME_PROTOCOL_VERSION,
        sequence,
        visible_session_epoch: data.liveness.visible_session_epoch().max(1),
        visibility: if visible {
            RuntimeVisibilityV3::Visible
        } else {
            RuntimeVisibilityV3::Hidden
        },
        behavior: data.planner.behavior(),
        applied_position: data.runtime_core.applied_position().clone(),
        footing: data.planner.footing().clone(),
        home_anchor: Some(data.settings.home_anchor.clone()),
        provisional_drop: data.drag.as_ref().map(|_| data.planner.position().clone()),
        active_motion_plan,
        active_in_place_action: active_action,
        active_in_place_action_remaining_ms: active_action_remaining_ms,
        bubble_runtime_state: if visible {
            data.bubble_delivery.snapshot(liveness_now_ms)
        } else {
            BubbleRuntimeStateV3::vacant()
        },
        pointer_presentation,
    };
    debug_assert!(snapshot.validate().is_ok());
    snapshot
}

fn runtime_snapshot_emission_key(snapshot: &RuntimeSnapshotV3) -> String {
    let mut stable = snapshot.clone();
    stable.sequence = 1;
    if let Some(plan) = &mut stable.active_motion_plan {
        plan.elapsed_at_dispatch_ms = 0;
        // Native motion owns intermediate window positions. Re-emitting every
        // confirmed frame only wakes the WebView without adding authority.
        stable.applied_position = plan.from.clone();
    }
    if stable.active_in_place_action_remaining_ms.is_some() {
        stable.active_in_place_action_remaining_ms = Some(100);
    }
    if stable.bubble_runtime_state.delivery_remaining_ms.is_some() {
        stable.bubble_runtime_state.delivery_remaining_ms = Some(1);
    }
    if stable.bubble_runtime_state.visible_remaining_ms.is_some() {
        stable.bubble_runtime_state.visible_remaining_ms = Some(1);
    }
    serde_json::to_string(&stable).unwrap_or_else(|_| "runtime-snapshot-invalid".to_owned())
}

fn pointer_presentation_v3(
    presentation: Option<PointerPresentation>,
) -> Option<PointerPresentationV3> {
    presentation.map(|presentation| PointerPresentationV3 {
        session_id: presentation.session_id,
        session_epoch: presentation.session_epoch,
        stage: match presentation.stage {
            PointerPresentationStage::Accepted => PointerPresentationStageV3::Accepted,
            PointerPresentationStage::Dragging => PointerPresentationStageV3::Dragging,
        },
    })
}

fn diagnostic_motion_kind(kind: model::MotionKind) -> Option<RuntimeMotionKind> {
    match kind {
        model::MotionKind::Walk => Some(RuntimeMotionKind::Walk),
        model::MotionKind::Jump => Some(RuntimeMotionKind::Jump),
        model::MotionKind::Landing => Some(RuntimeMotionKind::Landing),
        model::MotionKind::Idle | model::MotionKind::Drag => None,
    }
}

fn diagnostic_action_source(
    source: runtime_protocol::InPlaceActionSourceV3,
) -> RuntimeActionSource {
    match source {
        runtime_protocol::InPlaceActionSourceV3::Liveness => RuntimeActionSource::Liveness,
        runtime_protocol::InPlaceActionSourceV3::Interaction => RuntimeActionSource::Interaction,
    }
}

fn record_diagnostic(state: &CoreState, event: DiagnosticEvent) {
    let priority = match event.level {
        DiagnosticLevel::Info => DiagnosticPriority::Low,
        DiagnosticLevel::Warn => DiagnosticPriority::Normal,
        DiagnosticLevel::Error => DiagnosticPriority::High,
    };
    let _ = state
        .effects
        .submit_diagnostic(DiagnosticRecord::System(event), priority);
}

fn record_runtime_outcome(state: &CoreState, outcome: RuntimeOutcome) {
    let priority = match outcome.result_code {
        RuntimeResultCode::PortFailed | RuntimeResultCode::TimedOut => DiagnosticPriority::High,
        RuntimeResultCode::RejectedStale | RuntimeResultCode::Suppressed => DiagnosticPriority::Low,
        _ => DiagnosticPriority::Normal,
    };
    let _ = state
        .effects
        .submit_diagnostic(DiagnosticRecord::Runtime(outcome), priority);
}

fn record_runtime_milestone(state: &CoreState, milestone: RuntimeMilestone) {
    let _ = state.effects.submit_diagnostic(
        DiagnosticRecord::Milestone(milestone),
        DiagnosticPriority::High,
    );
}

fn write_diagnostic(state: &CoreState, record: DiagnosticRecord) {
    let mut diagnostic = state
        .diagnostics
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let recorder = diagnostic.recorder;
    if matches!(
        recorder.record(&mut diagnostic.sink, &record),
        RecordOutcome::Degraded(_) | RecordOutcome::DroppedOversized
    ) {
        state.diagnostic_degraded.store(true, Ordering::Release);
        state.logging_degraded.store(true, Ordering::Release);
    }
}

fn tutorial_text(step: u8) -> Option<&'static str> {
    ["点我一下？", "还能拖我走！", "右键能管住我。"]
        .get(usize::from(step))
        .copied()
}

fn tutorial_directive(step: u8, id: u64, sequence: u64) -> TutorialBubbleDirective {
    TutorialBubbleDirective {
        protocol_version: PROTOCOL_VERSION,
        sequence,
        id,
        visible: tutorial_text(step).is_some(),
        text: tutorial_text(step).map(str::to_owned),
    }
}

fn replace_tutorial_directive(data: &mut RuntimeData) {
    data.tutorial_bubble = tutorial_directive(
        data.settings.tutorial_step,
        data.next_tutorial_bubble_id,
        data.next_tutorial_bubble_sequence,
    );
    data.next_tutorial_bubble_id = data.next_tutorial_bubble_id.saturating_add(1);
    data.next_tutorial_bubble_sequence = data.next_tutorial_bubble_sequence.saturating_add(1);
}

fn tutorial_presentation(data: &RuntimeData) -> (TutorialBubbleDirective, bool) {
    debug_assert!(data.tutorial_bubble.validate().is_ok());
    (
        data.tutorial_bubble.clone(),
        data.bubble_safe && effective_visible(data) && data.tutorial_bubble.visible,
    )
}

fn apply_tutorial_presentation<R: Runtime>(
    app: &AppHandle<R>,
    directive: TutorialBubbleDirective,
    bubble_visible: bool,
) {
    let state = app.state::<CoreState>();
    let now_ms = monotonic_ms();
    let effects = {
        let mut data = lock_runtime(&state);
        if !bubble_visible {
            data.bubble_delivery.cancel()
        } else if let Some(text) = directive.text {
            let sequence = data.next_runtime_snapshot_sequence;
            data.next_runtime_snapshot_sequence = sequence.saturating_add(1);
            let offer = BubbleDirectiveV3 {
                protocol_version: RUNTIME_PROTOCOL_VERSION,
                sequence,
                id: 1_000_000_u64.saturating_add(directive.id),
                visible_session_epoch: data.liveness.visible_session_epoch().max(1),
                source: BubbleSourceV3::Tutorial,
                priority: 3,
                category: model::BubbleCategory::Greeting,
                text,
                anchor: model::BubbleAnchor::AbovePet,
                delivery_timeout_ms: 500,
                duration_ms: 6_000,
                replacement: model::BubbleReplacePolicy::ReplaceCurrent,
            };
            data.bubble_delivery.offer(offer, now_ms)
        } else {
            data.bubble_delivery.cancel()
        }
    };
    apply_bubble_effects(app, effects, now_ms);
}

fn speech_context(data: &RuntimeData) -> SpeechContext {
    let activity = derive_activity_state(
        data.planner.behavior(),
        data.manually_hidden,
        data.visibility_reason,
    );
    if activity == ActivityState::Hidden {
        return SpeechContext::hidden(activity);
    }
    if activity == ActivityState::EnvironmentSuppressed {
        return SpeechContext::environment_suppressed(activity);
    }
    if data.tutorial_bubble.visible {
        SpeechContext::tutorial(activity)
    } else {
        SpeechContext::available(activity)
    }
}

fn derive_activity_state(
    behavior: model::BehaviorState,
    manually_hidden: bool,
    visibility_reason: Option<VisibilityReason>,
) -> ActivityState {
    if manually_hidden {
        return ActivityState::Hidden;
    }
    if visibility_reason.is_some() {
        return ActivityState::EnvironmentSuppressed;
    }
    match behavior {
        model::BehaviorState::Idle => ActivityState::Idle,
        model::BehaviorState::Walking | model::BehaviorState::Landing => ActivityState::Moving,
        model::BehaviorState::Jumping => ActivityState::Jumping,
        model::BehaviorState::Dragged => ActivityState::Dragged,
    }
}

struct SpeechPresentation {
    effect: SpeechEffect,
}

fn react_to_speech(
    data: &mut RuntimeData,
    now_ms: u64,
    stimulus: SpeechStimulus,
) -> SpeechPresentation {
    let context = speech_context(data);
    let effect = data.speech.react(now_ms, context, stimulus);
    SpeechPresentation { effect }
}

fn apply_speech_presentation<R: Runtime>(app: &AppHandle<R>, presentation: SpeechPresentation) {
    match presentation.effect {
        SpeechEffect::None => {}
        SpeechEffect::Show(directive) => {
            debug_assert!(directive.validate().is_ok());
            let state = app.state::<CoreState>();
            let now_ms = monotonic_ms();
            let effects = {
                let mut data = lock_runtime(&state);
                let source = if directive.category == model::BubbleCategory::Ambient {
                    BubbleSourceV3::Ambient
                } else {
                    BubbleSourceV3::Interaction
                };
                let visible_session_epoch = data.liveness.visible_session_epoch().max(1);
                let offer = BubbleDirectiveV3 {
                    protocol_version: RUNTIME_PROTOCOL_VERSION,
                    sequence: directive.sequence,
                    id: directive.id,
                    visible_session_epoch,
                    source,
                    priority: if matches!(source, BubbleSourceV3::Ambient) {
                        1
                    } else {
                        2
                    },
                    category: directive.category,
                    text: directive.text,
                    anchor: directive.anchor,
                    delivery_timeout_ms: 500,
                    duration_ms: directive.duration_ms,
                    replacement: directive.replace_policy,
                };
                let effects = data.bubble_delivery.offer(offer, now_ms);
                if !effects
                    .iter()
                    .any(|effect| matches!(effect, BubbleEffect::Prepare(_)))
                {
                    data.speech.abort_delivery(directive.id, now_ms);
                }
                effects
            };
            apply_bubble_effects(app, effects, now_ms);
        }
        SpeechEffect::Hide { .. } => {}
    }
}

fn apply_bubble_effects<R: Runtime>(app: &AppHandle<R>, effects: Vec<BubbleEffect>, now_ms: u64) {
    for effect in effects {
        match effect {
            BubbleEffect::Prepare(directive) => {
                let _ = directive;
                {
                    let state = app.state::<CoreState>();
                    let mut data = lock_runtime(&state);
                    let idle = data.planner.interrupt_to_idle(current_ms());
                    data.runtime_core.replace_motion_plan(idle);
                }
                emit_current_runtime_snapshot_v3(app);
            }
            BubbleEffect::ShowWindow { id, renderer_epoch } => {
                let success = place_bubble_at_current_pet(app).is_ok()
                    && app
                        .get_webview_window(BUBBLE_WINDOW)
                        .is_some_and(|window| window.show().is_ok());
                let next = {
                    let state = app.state::<CoreState>();
                    let next = lock_runtime(&state).bubble_delivery.window_shown(
                        id,
                        renderer_epoch,
                        success,
                        now_ms,
                    );
                    next
                };
                apply_bubble_effects(app, next, now_ms);
            }
            BubbleEffect::Commit { id, renderer_epoch } => {
                let sequence = {
                    let state = app.state::<CoreState>();
                    let mut data = lock_runtime(&state);
                    let sequence = data.next_runtime_snapshot_sequence;
                    data.next_runtime_snapshot_sequence = sequence.saturating_add(1);
                    sequence
                };
                let _ = app.emit(
                    "bubble://commit-v3",
                    runtime_protocol::BubbleCommitV3 {
                        protocol_version: RUNTIME_PROTOCOL_VERSION,
                        sequence,
                        id,
                        renderer_epoch,
                    },
                );
            }
            BubbleEffect::Accept {
                id,
                renderer_epoch,
                source,
                duration_ms,
                delivery_elapsed_ms,
            } => {
                let (sequence, visible_session_epoch) = {
                    let state = app.state::<CoreState>();
                    let mut data = lock_runtime(&state);
                    let _ = data.speech.commit_presented(id, now_ms);
                    let sequence = data.next_runtime_snapshot_sequence;
                    data.next_runtime_snapshot_sequence = sequence.saturating_add(1);
                    (sequence, data.liveness.visible_session_epoch().max(1))
                };
                let _ = app.emit(
                    "bubble://accepted-v3",
                    runtime_protocol::BubblePresentationAcceptedV3 {
                        protocol_version: RUNTIME_PROTOCOL_VERSION,
                        sequence,
                        id,
                        renderer_epoch,
                        duration_ms,
                    },
                );
                let state = app.state::<CoreState>();
                record_runtime_outcome(
                    &state,
                    RuntimeOutcome {
                        timestamp_ms: unix_timestamp_ms(),
                        session_id: None,
                        plan_id: None,
                        directive_id: None,
                        bubble_id: Some(id),
                        stage: RuntimeStage::BubbleDelivery,
                        result_code: RuntimeResultCode::Presented,
                        latency_bucket: RuntimeLatencyBucket::from_elapsed_ms(delivery_elapsed_ms),
                    },
                );
                record_runtime_milestone(
                    &state,
                    RuntimeMilestone {
                        timestamp_ms: unix_timestamp_ms(),
                        runtime_elapsed_ms: monotonic_ms(),
                        visible_session_epoch,
                        event: RuntimeMilestoneEvent::BubblePresented {
                            bubble_id: id,
                            source: match source {
                                BubbleSourceV3::Tutorial => RuntimeBubbleSource::Tutorial,
                                BubbleSourceV3::Interaction => RuntimeBubbleSource::Interaction,
                                BubbleSourceV3::Ambient => RuntimeBubbleSource::Ambient,
                            },
                        },
                    },
                );
            }
            BubbleEffect::HideWindow { id, source, reason } => {
                if let Some(window) = app.get_webview_window(BUBBLE_WINDOW) {
                    let _ = window.hide();
                }
                let state = app.state::<CoreState>();
                let mut data = lock_runtime(&state);
                data.speech.abort_delivery(id, now_ms);
                if matches!(source, BubbleSourceV3::Tutorial) {
                    data.speech.release_tutorial_opportunity(current_ms());
                }
                drop(data);
                record_runtime_outcome(
                    &state,
                    RuntimeOutcome {
                        timestamp_ms: unix_timestamp_ms(),
                        session_id: None,
                        plan_id: None,
                        directive_id: None,
                        bubble_id: Some(id),
                        stage: RuntimeStage::BubbleDelivery,
                        result_code: match reason {
                            BubbleCloseReason::Completed => RuntimeResultCode::Completed,
                            BubbleCloseReason::DeliveryTimedOut => RuntimeResultCode::TimedOut,
                            BubbleCloseReason::PortFailed => RuntimeResultCode::PortFailed,
                            BubbleCloseReason::Replaced | BubbleCloseReason::Cancelled => {
                                RuntimeResultCode::Cancelled
                            }
                        },
                        latency_bucket: RuntimeLatencyBucket::Under16Ms,
                    },
                );
            }
        }
    }
}

fn emit_current_runtime_snapshot_v3<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<CoreState>();
    let pointer_presentation = {
        let pointer = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pointer_presentation_v3(pointer.presentation())
    };
    let snapshot = authoritative_runtime_snapshot_v3(
        &mut lock_runtime(&state),
        pointer_presentation,
        current_ms(),
        monotonic_ms(),
    );
    let _ = app.emit("runtime://snapshot-v3", snapshot);
}

fn advance_tutorial_if_expected(
    app: &AppHandle,
    state: &CoreState,
    expected_step: u8,
    next_step: u8,
) -> Result<(), String> {
    let _transaction = state
        .settings_transaction
        .try_lock()
        .map_err(|_| "设置事务繁忙，请稍后重试".to_string())?;
    let settings = {
        let data = lock_runtime(state);
        if data.settings.tutorial_step != expected_step {
            return Ok(());
        }
        let mut settings = data.settings.clone();
        settings.tutorial_step = next_step;
        settings
    };
    save_settings(state, &settings)?;
    let (snapshot, tutorial) = {
        let mut data = lock_runtime(state);
        data.settings = settings;
        replace_tutorial_directive(&mut data);
        let snapshot = settings_snapshot(state, &mut data);
        (snapshot, tutorial_presentation(&data))
    };
    let _ = app.emit("pet://settings", snapshot);
    apply_tutorial_presentation(app, tutorial.0, tutorial.1);
    Ok(())
}

fn apply_speech_stimulus(
    app: &AppHandle,
    state: &CoreState,
    now_ms: u64,
    stimulus: SpeechStimulus,
) {
    let presentation = {
        let mut data = lock_runtime(state);
        react_to_speech(&mut data, now_ms, stimulus)
    };
    apply_speech_presentation(app, presentation);
}

fn apply_interaction_action(
    _app: &AppHandle,
    state: &CoreState,
    _speech_now_ms: u64,
    interaction: InteractionAction,
) {
    let now_ms = monotonic_ms();
    let pointer_active = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .active_identity()
        .is_some();
    let started = {
        let mut data = lock_runtime(state);
        let visible = window_visible(&data);
        let rhythm = data.settings.rhythm_preset;
        data.liveness.sync_visibility(visible, now_ms, rhythm);
        let dragging =
            data.drag.is_some() || data.planner.behavior() == model::BehaviorState::Dragged;
        let motion_active = !matches!(
            data.planner.behavior(),
            model::BehaviorState::Idle | model::BehaviorState::Dragged
        );
        if motion_active && !dragging {
            let idle = data.planner.interrupt_to_idle(current_ms());
            data.runtime_core.replace_motion_plan(idle);
        }
        let bubble_visible = !matches!(
            data.bubble_delivery.snapshot(now_ms).stage,
            runtime_protocol::BubbleStageV3::Vacant | runtime_protocol::BubbleStageV3::Closed
        );
        let directive = data.liveness.react(
            now_ms,
            interaction,
            ActionAvailability {
                pointer_active,
                dragging,
                motion_active: false,
                bubble_visible,
            },
        );
        directive.map(|directive| {
            (
                directive.id,
                diagnostic_action_source(directive.source),
                data.liveness.visible_session_epoch().max(1),
            )
        })
    };
    if let Some((directive_id, source, visible_session_epoch)) = started {
        record_runtime_milestone(
            state,
            RuntimeMilestone {
                timestamp_ms: unix_timestamp_ms(),
                runtime_elapsed_ms: now_ms,
                visible_session_epoch,
                event: RuntimeMilestoneEvent::InPlaceStarted {
                    directive_id,
                    source,
                },
            },
        );
    }
}

fn m1_snapshot(data: &mut RuntimeData, now_ms: u64) -> RuntimeSnapshot {
    let mut snapshot = data.planner.runtime_snapshot(now_ms);
    snapshot.display_mode = data.environment_policy.display_mode;
    snapshot.manually_hidden = data.manually_hidden;
    snapshot.visibility_reason = data.visibility_reason;
    debug_assert!(snapshot.validate().is_ok());
    snapshot
}

fn m1_plan_presentation(data: &mut RuntimeData, now_ms: u64) -> (MotionPlan, RuntimeSnapshot) {
    (
        data.planner.active_plan().clone(),
        m1_snapshot(data, now_ms),
    )
}

fn monitor_areas<R: Runtime>(window: &WebviewWindow<R>) -> Result<Vec<MonitorArea>, String> {
    let monitors = window
        .available_monitors()
        .map_err(|error| error.to_string())?;
    Ok(monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| {
            let work = monitor.work_area();
            MonitorArea {
                id: monitor
                    .name()
                    .cloned()
                    .unwrap_or_else(|| format!("monitor-{index}")),
                x: work.position.x,
                y: work.position.y,
                width: work.size.width,
                height: work.size.height,
                scale_factor: monitor.scale_factor(),
            }
        })
        .collect())
}

fn selected_monitor<R: Runtime>(
    window: &WebviewWindow<R>,
    requested_id: Option<&str>,
) -> Result<MonitorArea, String> {
    let areas = monitor_areas(window)?;
    if let Some(id) = requested_id {
        if let Some(area) = areas.iter().find(|area| area.id == id) {
            return Ok(area.clone());
        }
    }

    if let Some(primary) = window
        .primary_monitor()
        .map_err(|error| error.to_string())?
    {
        let work = primary.work_area();
        let primary_name = primary.name();
        if let Some(area) = areas.iter().find(|area| {
            primary_name.is_some_and(|name| &area.id == name)
                || (area.x == work.position.x && area.y == work.position.y)
        }) {
            return Ok(area.clone());
        }
    }
    areas
        .into_iter()
        .next()
        .ok_or_else(|| "没有检测到可用显示器".to_string())
}

fn physical_pet_size(scale: PetScale, monitor: &MonitorArea) -> u32 {
    (f64::from(scale.logical_pixels()) * monitor.scale_factor)
        .round()
        .max(1.0) as u32
}

fn normalized_anchor_from_x(area: &MonitorArea, pet_width: u32, x: i32) -> f64 {
    if area.width == 0 {
        0.0
    } else {
        ((f64::from(x - area.x) + f64::from(pet_width) / 2.0) / f64::from(area.width))
            .clamp(0.0, 1.0)
    }
}

fn normalized_anchor_from_y(area: &MonitorArea, pet_height: u32, y: i32) -> f64 {
    if area.height == 0 {
        0.0
    } else {
        ((f64::from(y - area.y) + f64::from(pet_height)) / f64::from(area.height)).clamp(0.0, 1.0)
    }
}

fn m1_footing(area: &MonitorArea, pet_size: u32) -> Footing {
    let scale = area.scale_factor.max(1.0);
    Footing {
        id: format!("{}:desktop-work-area", area.id),
        monitor_id: area.id.clone(),
        top_y_logical: (f64::from(area.height.saturating_sub(pet_size))) / scale,
        min_x_logical: 0.0,
        max_x_logical: f64::from(area.width.saturating_sub(pet_size)) / scale,
        source: FootingSource::DesktopWorkArea,
    }
}

fn m1_world_point(area: &MonitorArea, pet_size: u32, x: i32, y: i32) -> WorldPoint {
    let scale = area.scale_factor.max(1.0);
    let max_x = area.width.saturating_sub(pet_size) as i32;
    let max_y = area.height.saturating_sub(pet_size) as i32;
    WorldPoint::new(
        area.id.clone(),
        f64::from((x - area.x).clamp(0, max_x)) / scale,
        f64::from((y - area.y).clamp(0, max_y)) / scale,
    )
}

fn place_bubble<R: Runtime>(
    app: &AppHandle<R>,
    pet_x: i32,
    pet_y: i32,
    area: &MonitorArea,
) -> Result<(), ()> {
    let (Some(pet), Some(bubble)) = (
        app.get_webview_window(PET_WINDOW),
        app.get_webview_window(BUBBLE_WINDOW),
    ) else {
        return Err(());
    };
    let scale = area.scale_factor;
    let width = (f64::from(BUBBLE_WIDTH) * scale).round().max(1.0) as u32;
    let height = (f64::from(BUBBLE_HEIGHT) * scale).round().max(1.0) as u32;
    let Ok(pet_size) = pet.outer_size() else {
        return Err(());
    };
    let placement = resolve_bubble_placement(
        &MonitorWorkArea::new(
            area.id.clone(),
            area.x,
            area.y,
            area.width,
            area.height,
            true,
        ),
        pet_x,
        pet_y,
        WindowSize::new(pet_size.width, pet_size.height),
        WindowSize::new(width, height),
    );
    bubble
        .set_size(PhysicalSize::new(width, height))
        .map_err(|_| ())?;
    bubble
        .set_position(PhysicalPosition::new(
            placement.x_physical,
            placement.y_physical,
        ))
        .map_err(|_| ())?;
    Ok(())
}

fn place_bubble_at_current_pet<R: Runtime>(app: &AppHandle<R>) -> Result<(), ()> {
    let pet = app.get_webview_window(PET_WINDOW).ok_or(())?;
    let position = pet.outer_position().map_err(|_| ())?;
    let areas = monitor_areas(&pet).map_err(|_| ())?;
    let area = areas
        .iter()
        .find(|area| area.contains(f64::from(position.x), f64::from(position.y)))
        .or_else(|| areas.first())
        .ok_or(())?;
    place_bubble(app, position.x, position.y, area)
}

fn planner_placement(settings: &PetSettings, area: MonitorArea) -> PlannerPlacement {
    let pet_size_physical = physical_pet_size(settings.scale, &area);
    let geometry = HomeGeometry {
        work_width_physical: area.width,
        work_height_physical: area.height,
        pet_size_physical,
        scale_factor: area.scale_factor,
    };
    let anchor = home_window_position(area.id.clone(), &settings.home_anchor, geometry)
        .unwrap_or_else(|| WorldPoint::new(area.id.clone(), 0.0, 0.0));
    let desktop = m1_footing(&area, pet_size_physical);
    let footing = if settings.position_mode == PositionMode::Fixed {
        let activity_radius = f64::from(settings.scale.logical_pixels());
        Footing {
            id: format!("{}:user-home-track", area.id),
            monitor_id: area.id.clone(),
            top_y_logical: anchor.y_logical,
            min_x_logical: (anchor.x_logical - activity_radius).max(desktop.min_x_logical),
            max_x_logical: (anchor.x_logical + activity_radius).min(desktop.max_x_logical),
            source: FootingSource::DesktopWorkArea,
        }
    } else {
        desktop
    };
    PlannerPlacement {
        area,
        pet_size_physical,
        footing,
        anchor,
    }
}

fn safe_recovery_placement(
    settings: &PetSettings,
    area: MonitorArea,
    requested_position: &WorldPoint,
) -> (DropPlacement, Footing) {
    if settings.position_mode == PositionMode::Fixed {
        let placement = planner_placement(settings, area);
        return (
            DropPlacement {
                position: placement.anchor,
                pet_size_physical: placement.pet_size_physical,
            },
            placement.footing,
        );
    }

    let pet_size_physical = physical_pet_size(settings.scale, &area);
    let footing = m1_footing(&area, pet_size_physical);
    let position = footing.clamp(requested_position);
    (
        DropPlacement {
            position,
            pet_size_physical,
        },
        footing,
    )
}

fn sync_menu_settings<R: Runtime>(
    app: &AppHandle<R>,
    manually_hidden: bool,
    settings: &PetSettings,
) {
    let Some(handles) = app.try_state::<MenuHandles>() else {
        return;
    };
    let _ = handles.visible.set_checked(!manually_hidden);
    let _ = handles.sound.set_checked(settings.sound_enabled);
    let _ = handles.autostart.set_checked(settings.autostart_enabled);
    let _ = handles.small.set_checked(settings.scale == PetScale::Small);
    let _ = handles
        .medium
        .set_checked(settings.scale == PetScale::Medium);
    let _ = handles.large.set_checked(settings.scale == PetScale::Large);
}

struct TauriSettingsPort<'a> {
    app: &'a AppHandle,
    state: &'a CoreState,
}

struct TauriAutostart<'a, R: Runtime> {
    app: &'a AppHandle<R>,
}

impl<R: Runtime> AutostartPort for TauriAutostart<'_, R> {
    fn is_enabled(&mut self) -> Result<bool, ()> {
        os_autostart_enabled(self.app).map_err(|_| ())
    }

    fn set_enabled(&mut self, enabled: bool) -> Result<(), ()> {
        set_os_autostart(self.app, enabled).map_err(|_| ())
    }
}

struct TauriInstanceWindows<'a> {
    app: &'a AppHandle,
}

struct TauriRendererBootstrap<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    ignore_cursor_events: bool,
}

impl<R: Runtime> RendererBootstrapPort for TauriRendererBootstrap<'_, R> {
    type Placement = WorldPoint;

    fn suppress_input(&mut self) -> Result<(), ()> {
        self.app
            .get_webview_window(PET_WINDOW)
            .ok_or(())?
            .set_ignore_cursor_events(true)
            .map_err(|_| ())
    }

    fn show_without_focus(&mut self) -> Result<(), ()> {
        self.app
            .get_webview_window(PET_WINDOW)
            .ok_or(())?
            .show()
            .map_err(|_| ())
    }

    fn restore_authoritative(&mut self, placement: &Self::Placement) -> Result<(), ()> {
        try_apply_m1_position(self.app, placement).map(|_| ())
    }

    fn apply_input_policy(&mut self) -> Result<(), ()> {
        self.app
            .get_webview_window(PET_WINDOW)
            .ok_or(())?
            .set_ignore_cursor_events(self.ignore_cursor_events)
            .map_err(|_| ())
    }

    fn hide(&mut self) -> Result<(), ()> {
        self.app
            .get_webview_window(PET_WINDOW)
            .ok_or(())?
            .hide()
            .map_err(|_| ())
    }
}

impl InstanceWindowPort for TauriInstanceWindows<'_> {
    fn show_pet(&mut self) -> Result<(), ()> {
        let state = self.app.state::<CoreState>();
        let visible = window_visible(&lock_runtime(&state));
        let pet = self.app.get_webview_window(PET_WINDOW).ok_or(())?;
        if visible {
            pet.show().map_err(|_| ())
        } else {
            Ok(())
        }
    }

    fn focus_settings_if_open(&mut self) -> Result<(), ()> {
        let Some(settings) = self.app.get_webview_window(SETTINGS_WINDOW) else {
            return Ok(());
        };
        settings.show().map_err(|_| ())?;
        settings.set_focus().map_err(|_| ())
    }
}

impl SettingsTransactionPort for TauriSettingsPort<'_> {
    type WindowReceipt = PlannerPlacement;

    fn set_autostart(&mut self, enabled: bool) -> Result<(), ()> {
        lifecycle::apply_autostart(&mut TauriAutostart { app: self.app }, enabled).map_err(|_| ())
    }

    fn save(&mut self, settings: &PetSettings) -> Result<(), ()> {
        save_settings(self.state, settings).map_err(|_| ())
    }

    fn apply_window_policy(
        &mut self,
        settings: &PetSettings,
    ) -> Result<(PetSettings, Self::WindowReceipt), ()> {
        let _window_transaction = self
            .state
            .window_motion_transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .invalidate_hit_test();
        let _ = self.state.effects.discard_pending_motion();
        lock_runtime(self.state)
            .runtime_core
            .discard_pending_window_operation();
        let pet = self.app.get_webview_window(PET_WINDOW).ok_or(())?;
        let area =
            selected_monitor(&pet, settings.home_anchor.monitor_id.as_deref()).map_err(|_| ())?;
        let mut applied_settings = settings.clone();
        applied_settings.home_anchor.monitor_id = Some(area.id.clone());
        let size = physical_pet_size(applied_settings.scale, &area);
        let placement = planner_placement(&applied_settings, area);
        pet.set_size(PhysicalSize::new(size, size))
            .map_err(|_| ())?;
        pet.set_ignore_cursor_events(settings.hit_test_mode == SettingsHitTestMode::ClickThrough)
            .map_err(|_| ())?;
        let applied = try_apply_m1_position(self.app, &placement.anchor)?;
        lock_runtime(self.state)
            .runtime_core
            .confirm_external_position(applied);
        Ok((applied_settings, placement))
    }
}

fn settings_error(
    request_id: String,
    failure: SettingsFailure,
    fallback_applied: bool,
) -> SettingsError {
    SettingsError {
        protocol_version: PROTOCOL_VERSION,
        request_id,
        code: failure.into(),
        recoverable: true,
        fallback_applied,
    }
}

#[tauri::command]
fn get_settings_snapshot(state: State<'_, CoreState>) -> SettingsSnapshot {
    let mut data = lock_runtime(&state);
    settings_snapshot(&state, &mut data)
}

#[tauri::command]
async fn settings_requested(
    app: AppHandle,
    request: serde_json::Value,
) -> Result<SettingsSnapshot, SettingsError> {
    let request = match decode_settings_request(request) {
        Ok(request) => request,
        Err(request_id) => {
            let error = settings_error(request_id, SettingsFailure::InvalidPatch, false);
            let _ = app.emit("pet://settings-error", error.clone());
            return Err(error);
        }
    };
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<CoreState>();
        apply_settings_request(task_app.clone(), state, request)
    })
    .await
    .unwrap_or_else(|_| {
        let error = settings_error(
            "settings-task".into(),
            SettingsFailure::WindowPolicyFailed,
            false,
        );
        let _ = app.emit("pet://settings-error", error.clone());
        Err(error)
    })
}

fn decode_settings_request(request: serde_json::Value) -> Result<SettingsRequest, String> {
    let request_id = request
        .get("requestId")
        .and_then(serde_json::Value::as_str)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .unwrap_or("invalid-request")
        .to_owned();
    serde_json::from_value::<SettingsRequest>(request).map_err(|_| request_id)
}

fn apply_settings_request(
    app: AppHandle,
    state: State<'_, CoreState>,
    request: SettingsRequest,
) -> Result<SettingsSnapshot, SettingsError> {
    if let Err(failure) = request.validate() {
        let error = settings_error(request.request_id, failure, false);
        let _ = app.emit("pet://settings-error", error.clone());
        return Err(error);
    }

    // Settings operations may involve Win32, registry, and file I/O. Serialize
    // transactions separately, but never keep RuntimeData locked across them.
    let _transaction = state
        .settings_transaction
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let request_id = request.request_id;
    let patch = request.patch;
    let interaction_active = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_active();
    let (interaction_blocked, current) = {
        let data = lock_runtime(&state);
        (
            interaction_active || data.drag.is_some(),
            data.settings.clone(),
        )
    };
    if interaction_blocked {
        let error = settings_error(request_id, SettingsFailure::WindowPolicyFailed, true);
        let _ = app.emit("pet://settings-error", error.clone());
        return Err(error);
    }
    let mut port = TauriSettingsPort {
        app: &app,
        state: &state,
    };
    let commit = match product_settings::transact_settings(&mut port, &current, patch) {
        Ok(commit) => commit,
        Err(transaction_error) => {
            let failure = transaction_error.failure;
            let fallback_applied = transaction_error.fallback_applied;
            let (recovery_visibility, rollback_presentation) = {
                let mut data = lock_runtime(&state);
                if failure == SettingsFailure::WriteFailed {
                    data.settings_recovery = RecoveryKind::WriteFailed;
                }
                if let Some(placement) = transaction_error.rollback_receipt {
                    data.position_recovery = PositionRecoveryState::Healthy;
                    data.planner
                        .reanchor(current_ms(), placement.footing, placement.anchor);
                    (
                        Some(window_visibility(&data)),
                        Some(m1_plan_presentation(&mut data, current_ms())),
                    )
                } else {
                    data.position_recovery = PositionRecoveryState::NeedsRetry;
                    (Some(window_visibility(&data)), None)
                }
            };
            drop(_transaction);
            if let Some(visibility) = recovery_visibility {
                apply_window_visibility_state(&app, visibility);
            }
            let _ = rollback_presentation;
            record_diagnostic(
                &state,
                DiagnosticEvent {
                    timestamp_ms: unix_timestamp_ms(),
                    level: DiagnosticLevel::Error,
                    component: DiagnosticComponent::Settings,
                    operation: DiagnosticOperation::Apply,
                    outcome: DiagnosticOutcome::Failed,
                    error_code: Some(match failure {
                        SettingsFailure::InvalidPatch => DiagnosticErrorCode::InvalidData,
                        SettingsFailure::WriteFailed => DiagnosticErrorCode::IoFailure,
                        SettingsFailure::AutostartFailed | SettingsFailure::WindowPolicyFailed => {
                            DiagnosticErrorCode::Unavailable
                        }
                    }),
                    count: None,
                },
            );
            let error = settings_error(request_id, failure, fallback_applied);
            let _ = app.emit("pet://settings-error", error.clone());
            return Err(error);
        }
    };

    let now_ms = current_ms();
    let next = commit.settings;
    let placement = commit.window_receipt;
    let (plan, runtime, snapshot, visibility, manually_hidden, menu_settings) = {
        let mut data = lock_runtime(&state);
        data.settings = next.clone();
        data.position_recovery = PositionRecoveryState::Healthy;
        data.settings_recovery = RecoveryKind::Clean;
        data.environment_policy =
            EnvironmentPolicy::new(data.settings.display_mode, data.settings.hide_rules.clone());
        let speech_frequency = data.settings.speech_frequency;
        let rhythm_preset = data.settings.rhythm_preset;
        data.speech.set_frequency(speech_frequency, now_ms);
        let _ = data.planner.set_rhythm(rhythm_preset, now_ms);
        data.planner
            .reanchor(now_ms, placement.footing, placement.anchor);
        let plan = data.planner.active_plan().clone();
        let runtime = runtime_snapshot(&mut data, now_ms);
        let snapshot = settings_snapshot(&state, &mut data);
        (
            plan,
            runtime,
            snapshot,
            window_visibility(&data),
            data.manually_hidden,
            data.settings.clone(),
        )
    };
    drop(_transaction);
    let _ = (plan, runtime);
    apply_window_visibility_state(&app, visibility);
    sync_menu_settings(&app, manually_hidden, &menu_settings);
    let _ = app.emit("pet://settings", snapshot.clone());
    update_windows_environment(&app);
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: unix_timestamp_ms(),
            level: DiagnosticLevel::Info,
            component: DiagnosticComponent::Settings,
            operation: DiagnosticOperation::Apply,
            outcome: DiagnosticOutcome::Succeeded,
            error_code: None,
            count: None,
        },
    );
    Ok(snapshot)
}

#[tauri::command]
async fn set_pet_visible(app: AppHandle, visible: bool) -> Result<VisibilityPayload, String> {
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<CoreState>();
        set_pet_visible_blocking(task_app.clone(), state, visible)
    })
    .await
    .map_err(|_| "宠物显示任务未能完成，请稍后重试".to_string())?
}

fn set_pet_visible_blocking(
    app: AppHandle,
    state: State<'_, CoreState>,
    visible: bool,
) -> Result<VisibilityPayload, String> {
    if visible {
        retry_position_recovery(&app, &state)
            .map_err(|_| "宠物位置恢复失败，请稍后重试".to_string())?;
    }
    let (speech, visibility, snapshot, manually_hidden, settings, payload) = {
        let mut data = lock_runtime(&state);
        data.manually_hidden = !visible;
        sync_liveness_visibility(&mut data);
        let speech = react_to_speech(&mut data, current_ms(), SpeechStimulus::ContextChanged);
        let visibility = window_visibility(&data);
        let snapshot = m1_snapshot(&mut data, current_ms());
        (
            speech,
            visibility,
            snapshot,
            data.manually_hidden,
            data.settings.clone(),
            visibility_payload(&data),
        )
    };
    apply_speech_presentation(&app, speech);
    apply_window_visibility_state(&app, visibility);
    let _ = snapshot;
    sync_menu_settings(&app, manually_hidden, &settings);
    Ok(payload)
}

fn set_os_autostart<R: Runtime>(app: &AppHandle<R>, enabled: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if enabled {
            app.autolaunch().enable().map_err(|error| error.to_string())
        } else {
            app.autolaunch()
                .disable()
                .map_err(|error| error.to_string())
        }
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, enabled);
        Err("此平台不支持开机启动".into())
    }
}

fn os_autostart_enabled<R: Runtime>(app: &AppHandle<R>) -> Result<bool, String> {
    #[cfg(desktop)]
    {
        app.autolaunch()
            .is_enabled()
            .map_err(|error| error.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("此平台不支持开机启动".into())
    }
}

fn begin_drag_locked(app: &AppHandle, state: &CoreState) -> Result<(), String> {
    if lock_runtime(&state).drag.is_some() {
        return Err("拖动会话已存在".to_string());
    }
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    let position = pet.outer_position().map_err(|error| error.to_string())?;
    let cursor = native_cursor_position().ok_or_else(|| "无法读取原生光标位置".to_string())?;
    let monitor_areas = monitor_areas(&pet)?;
    // Pointer capture is already active in the webview. Keep the native small
    // window interactive before Rust publishes the drag visual plan.
    pet.set_ignore_cursor_events(false)
        .map_err(|error| error.to_string())?;
    let now_ms = current_ms();
    let (plan, snapshot, motion_effects) = {
        let mut data = lock_runtime(&state);
        if data.drag.is_some() {
            return Err("拖动会话已存在".to_string());
        }
        let origin_position = data.runtime_core.applied_position().clone();
        let origin_footing = data.planner.footing().clone();
        data.drag = Some(DragState {
            offset_x: cursor.x - f64::from(position.x),
            offset_y: cursor.y - f64::from(position.y),
            monitor_areas,
            origin_position,
            origin_footing,
        });
        data.last_ignore_cursor_events = Some(false);
        let drag_plan = data.planner.begin_drag(now_ms);
        data.runtime_core.replace_motion_plan(drag_plan.clone());
        let motion_effects = data.runtime_core.transition(RuntimeEvent::DragTarget {
            position: drag_plan.to.clone(),
        });
        let (plan, snapshot) = m1_plan_presentation(&mut data, now_ms);
        (plan, snapshot, motion_effects)
    };
    let _ = (plan, snapshot);
    for effect in motion_effects {
        state.effects.submit_motion(effect);
    }
    Ok(())
}

fn drag_pet_locked(_app: &AppHandle, state: &CoreState) -> Result<(), String> {
    let (drag, fallback_monitor_id) = {
        let data = lock_runtime(&state);
        (
            data.drag
                .clone()
                .ok_or_else(|| "尚未开始拖动".to_string())?,
            data.planner.footing().monitor_id.clone(),
        )
    };
    let cursor = native_cursor_position().ok_or_else(|| "无法读取原生光标位置".to_string())?;
    let x = (cursor.x - drag.offset_x).round() as i32;
    let y = (cursor.y - drag.offset_y).round() as i32;
    let area = drag_target_monitor(
        &drag.monitor_areas,
        cursor.x,
        cursor.y,
        &fallback_monitor_id,
    )
    .ok_or_else(|| "没有检测到可用显示器".to_string())?;
    let target_pet_size = {
        let data = lock_runtime(&state);
        physical_pet_size(data.settings.scale, area)
    };
    let point = m1_world_point(area, target_pet_size, x, y);
    let footing = m1_footing(area, target_pet_size);
    let pointer_scale_factor = area.scale_factor.max(0.5);
    let now_ms = current_ms();
    let (plan, snapshot, motion_effects) = {
        let mut data = lock_runtime(&state);
        data.pointer_scale_factor = pointer_scale_factor;
        state
            .pointer_scale_factor_bits
            .store(pointer_scale_factor.to_bits(), Ordering::Release);
        let drag_plan = data
            .planner
            .drag_to_on_footing(now_ms, footing, point.clone());
        data.runtime_core.replace_motion_plan(drag_plan);
        let motion_effects = data
            .runtime_core
            .transition(RuntimeEvent::DragTarget { position: point });
        let (plan, snapshot) = m1_plan_presentation(&mut data, now_ms);
        (plan, snapshot, motion_effects)
    };
    let _ = (plan, snapshot);
    for effect in motion_effects {
        state.effects.submit_motion(effect);
    }
    Ok(())
}

struct TauriDropTransactionPort<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    state: &'a CoreState,
}

impl<R: Runtime> DropTransactionPort for TauriDropTransactionPort<'_, R> {
    fn apply_placement(&mut self, placement: &DropPlacement) -> Result<(), ()> {
        let _window_transaction = self
            .state
            .window_motion_transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = self.state.effects.discard_pending_motion();
        let pet = self.app.get_webview_window(PET_WINDOW).ok_or(())?;
        let result = pet
            .set_size(PhysicalSize::new(
                placement.pet_size_physical,
                placement.pet_size_physical,
            ))
            .map_err(|_| ())
            .and_then(|_| try_apply_m1_position(self.app, &placement.position).map(|_| ()));
        let mut data = lock_runtime(self.state);
        if result.is_ok() {
            data.runtime_core
                .confirm_external_position(placement.position.clone());
        } else {
            data.runtime_core.discard_pending_window_operation();
        }
        result
    }

    fn persist(&mut self, settings: &PetSettings) -> Result<(), ()> {
        save_settings(self.state, settings).map_err(|_| ())
    }

    fn hide(&mut self) -> Result<(), ()> {
        let _window_transaction = self
            .state
            .window_motion_transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pet = self.app.get_webview_window(PET_WINDOW).ok_or(())?;
        let bubble = self.app.get_webview_window(BUBBLE_WINDOW).ok_or(())?;
        let pet_result = pet.hide().map_err(|_| ());
        let bubble_result = bubble.hide().map_err(|_| ());
        let result = pet_result.and(bubble_result);
        lock_runtime(self.state)
            .runtime_core
            .discard_pending_window_operation();
        result
    }
}

fn end_drag_locked(
    app: &AppHandle,
    state: &CoreState,
    cancelled: bool,
) -> Result<PetSettings, String> {
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    let areas = monitor_areas(&pet)?;
    let now_ms = current_ms();
    let (terminal_position, origin_position, origin_footing, position_mode, current_settings) = {
        let data = lock_runtime(&state);
        let drag = data
            .drag
            .as_ref()
            .ok_or_else(|| "尚未开始拖动".to_string())?;
        (
            terminal_drag_position(
                cancelled,
                &drag.origin_position,
                data.planner.position_at(now_ms),
            ),
            drag.origin_position.clone(),
            drag.origin_footing.clone(),
            data.settings.position_mode,
            data.settings.clone(),
        )
    };
    let target_area = areas
        .iter()
        .find(|area| area.id == terminal_position.monitor_id)
        .cloned()
        .ok_or_else(|| "权威落脚显示器不可用".to_string())?;
    let target_pet_size = physical_pet_size(current_settings.scale, &target_area);
    let origin_area = areas
        .iter()
        .find(|area| area.id == origin_position.monitor_id)
        .cloned()
        .ok_or_else(|| "原始落脚显示器不可用".to_string())?;
    let origin_pet_size = physical_pet_size(current_settings.scale, &origin_area);
    let target_placement = DropPlacement {
        position: terminal_position.clone(),
        pet_size_physical: target_pet_size,
    };
    let origin_placement = DropPlacement {
        position: origin_position.clone(),
        pet_size_physical: origin_pet_size,
    };
    let mut candidate = current_settings.clone();
    let advance_tutorial = should_advance_drag_tutorial(current_settings.tutorial_step, cancelled);
    if advance_tutorial && position_mode == PositionMode::Fixed {
        candidate.tutorial_step = 2;
    }
    if !cancelled && position_mode == PositionMode::Fixed {
        let x =
            target_area.x + (terminal_position.x_logical * target_area.scale_factor).round() as i32;
        let y =
            target_area.y + (terminal_position.y_logical * target_area.scale_factor).round() as i32;
        candidate.home_anchor.monitor_id = Some(target_area.id.clone());
        candidate.home_anchor.normalized_anchor_x =
            normalized_anchor_from_x(&target_area, target_pet_size, x);
        candidate.home_anchor.normalized_anchor_y =
            normalized_anchor_from_y(&target_area, target_pet_size, y);
        candidate.home_anchor.last_known_good_at_ms = now_ms;
    }

    let outcome = {
        let mut port = TauriDropTransactionPort {
            app: &app,
            state: &state,
        };
        if cancelled {
            execute_transient_drop(&mut port, &origin_placement, &origin_placement)
        } else if position_mode == PositionMode::Fixed {
            execute_fixed_drop(&mut port, &candidate, &target_placement, &origin_placement)
        } else {
            execute_transient_drop(&mut port, &target_placement, &origin_placement)
        }
    };

    match outcome {
        DropTransactionOutcome::Committed(position) => {
            let follow_tutorial_candidate =
                if advance_tutorial && position_mode == PositionMode::FollowFooting {
                    let mut settings = current_settings.clone();
                    settings.tutorial_step = 2;
                    save_settings(&state, &settings).ok().map(|_| settings)
                } else {
                    None
                };
            let follow_tutorial_advanced = follow_tutorial_candidate.is_some();
            let (plan, snapshot, settings_snapshot_to_emit) = {
                let mut data = lock_runtime(&state);
                data.drag.take().ok_or_else(|| "尚未开始拖动".to_string())?;
                if cancelled {
                    data.planner
                        .reanchor(now_ms, origin_footing, origin_position);
                    let presentation = m1_plan_presentation(&mut data, now_ms);
                    (presentation.0, presentation.1, None)
                } else if position_mode == PositionMode::Fixed {
                    data.settings = candidate;
                    data.settings_recovery = RecoveryKind::Clean;
                    data.follow_position.clear();
                    let placement = planner_placement(&data.settings, target_area);
                    data.planner.reanchor(now_ms, placement.footing, position);
                    if advance_tutorial {
                        replace_tutorial_directive(&mut data);
                    }
                    let presentation = m1_plan_presentation(&mut data, now_ms);
                    let settings_snapshot = settings_snapshot(&state, &mut data);
                    (presentation.0, presentation.1, Some(settings_snapshot))
                } else {
                    if let Some(settings) = follow_tutorial_candidate {
                        data.settings = settings;
                        replace_tutorial_directive(&mut data);
                    }
                    let footing = m1_footing(&target_area, target_pet_size);
                    data.follow_position
                        .commit_drop(footing.clone(), position.clone());
                    data.planner.reanchor(now_ms, footing, position);
                    let presentation = m1_plan_presentation(&mut data, now_ms);
                    let settings_snapshot =
                        follow_tutorial_advanced.then(|| settings_snapshot(&state, &mut data));
                    (presentation.0, presentation.1, settings_snapshot)
                }
            };
            let _ = (plan, snapshot);
            if let Some(settings_snapshot) = settings_snapshot_to_emit {
                let _ = app.emit("pet://settings", settings_snapshot);
            }
            if advance_tutorial && position_mode == PositionMode::Fixed {
                let tutorial = {
                    let data = lock_runtime(&state);
                    tutorial_presentation(&data)
                };
                apply_tutorial_presentation(&app, tutorial.0, tutorial.1);
            } else if follow_tutorial_advanced {
                let tutorial = {
                    let data = lock_runtime(&state);
                    tutorial_presentation(&data)
                };
                apply_tutorial_presentation(&app, tutorial.0, tutorial.1);
            }
        }
        DropTransactionOutcome::Recovered { position, failure } => {
            let (plan, snapshot) = {
                let mut data = lock_runtime(&state);
                data.drag.take().ok_or_else(|| "尚未开始拖动".to_string())?;
                data.planner.reanchor(now_ms, origin_footing, position);
                m1_plan_presentation(&mut data, now_ms)
            };
            let _ = (plan, snapshot);
            return Err(match failure {
                DropFailure::Persist => "家园位置未能保存，已恢复原位置".to_string(),
                DropFailure::ApplyTarget => "终端拖拽位置应用失败，已恢复原位置".to_string(),
            });
        }
        outcome
        @ (DropTransactionOutcome::Hidden(_) | DropTransactionOutcome::Unrecoverable(_)) => {
            let hidden = matches!(outcome, DropTransactionOutcome::Hidden(_));
            let payload = {
                let mut data = lock_runtime(&state);
                data.drag = None;
                data.planner
                    .reanchor(now_ms, origin_footing, origin_position);
                data.position_recovery = PositionRecoveryState::NeedsRetry;
                visibility_payload(&data)
            };
            state.diagnostic_degraded.store(true, Ordering::Release);
            if hidden {
                let _ = app.emit("pet://visibility", payload);
            }
            record_diagnostic(
                &state,
                DiagnosticEvent {
                    timestamp_ms: unix_timestamp_ms(),
                    level: DiagnosticLevel::Error,
                    component: DiagnosticComponent::Window,
                    operation: DiagnosticOperation::Recover,
                    outcome: DiagnosticOutcome::Degraded,
                    error_code: Some(DiagnosticErrorCode::Unavailable),
                    count: None,
                },
            );
            return Err(if hidden {
                "拖放提交与原位补偿均失败，宠物已安全隐藏".to_string()
            } else {
                "拖放提交、原位补偿与隐藏均失败，已进入恢复降级状态".to_string()
            });
        }
    }

    let settings = lock_runtime(&state).settings.clone();
    Ok(settings)
}

fn should_advance_drag_tutorial(tutorial_step: u8, cancelled: bool) -> bool {
    tutorial_step == 1 && !cancelled
}

fn terminal_drag_position(cancelled: bool, origin: &WorldPoint, current: WorldPoint) -> WorldPoint {
    if cancelled {
        origin.clone()
    } else {
        current
    }
}

#[tauri::command]
fn pointer_session_open(
    state: State<'_, CoreState>,
    request: PointerSessionOpenV3,
) -> Result<PointerSessionAckV3, String> {
    let _interaction_policy_fence = state
        .settings_transaction
        .try_lock()
        .map_err(|_| "设置策略提交期间暂停指针会话".to_string())?;
    let command_received_at_ms = monotonic_ms();
    let mut sessions = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Invalidate any queued click-through before reading any other product state.
    sessions.invalidate_hit_test();
    request.validate().map_err(str::to_owned)?;
    let (threshold_x_physical, threshold_y_physical) = state.drag_threshold_physical;
    let scale_factor = state.pointer_scale_factor_bits.load(Ordering::Acquire);
    let threshold = DragThreshold::from_physical(
        threshold_x_physical,
        threshold_y_physical,
        f64::from_bits(scale_factor),
    );
    let ack = sessions.open(
        PointerSessionOpen {
            sequence: request.sequence,
            session_id: request.session_id,
            pointer_id: request.pointer_id,
            occurred_at_ms: command_received_at_ms,
        },
        monotonic_ms(),
        threshold,
    );
    let accepted = ack.outcome == PointerSessionOutcome::Accepted;
    drop(sessions);
    if accepted {
        let mut data = lock_runtime(&state);
        let _ = data.liveness.cancel_for_priority(monotonic_ms());
    }
    record_runtime_outcome(
        &state,
        RuntimeOutcome {
            timestamp_ms: unix_timestamp_ms(),
            session_id: Some(ack.session_id),
            plan_id: None,
            directive_id: None,
            bubble_id: None,
            stage: RuntimeStage::PointerSession,
            result_code: if accepted {
                RuntimeResultCode::Accepted
            } else if ack.outcome == PointerSessionOutcome::RejectedTimeout {
                RuntimeResultCode::TimedOut
            } else {
                RuntimeResultCode::Suppressed
            },
            latency_bucket: RuntimeLatencyBucket::from_elapsed_ms(
                monotonic_ms().saturating_sub(command_received_at_ms),
            ),
        },
    );
    Ok(PointerSessionAckV3 {
        protocol_version: RUNTIME_PROTOCOL_VERSION,
        sequence: request.sequence.saturating_add(1),
        session_id: ack.session_id,
        accepted,
        session_epoch: ack.session_epoch,
        drag_threshold_x_logical: ack.threshold.map(|value| value.x_logical),
        drag_threshold_y_logical: ack.threshold.map(|value| value.y_logical),
        outcome: if accepted {
            PointerSessionOutcomeV3::Accepted
        } else if ack.outcome == PointerSessionOutcome::RejectedTimeout {
            PointerSessionOutcomeV3::Timeout
        } else {
            PointerSessionOutcomeV3::Rejected
        },
    })
}

#[tauri::command]
fn pointer_session_observed(
    app: AppHandle,
    state: State<'_, CoreState>,
    observation: InputObservationV3,
) -> Result<(), String> {
    let command_received_at_ms = monotonic_ms();
    let _interaction_policy_fence = state
        .settings_transaction
        .try_lock()
        .map_err(|_| "设置策略提交期间暂停指针会话".to_string())?;
    observation.validate().map_err(str::to_owned)?;
    if observation.kind != InputObservationKindV3::DragStarted {
        return Err("pointer session only accepts dragStarted observation".to_owned());
    }
    let accepted = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .start_drag(
            observation.session_id.unwrap_or(0),
            observation.pointer_id.unwrap_or(-1),
            observation.session_sequence.unwrap_or(0),
            monotonic_ms(),
        );
    if !accepted {
        return Err("pointer session is stale or not accepted".to_owned());
    }
    if let Err(error) = begin_drag_locked(&app, &state) {
        let _ = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .client_close(
                observation.session_id.unwrap_or(0),
                observation.pointer_id.unwrap_or(-1),
                observation.session_sequence.unwrap_or(0).saturating_add(1),
                ClientCloseReason::Cancelled,
            );
        record_runtime_outcome(
            &state,
            RuntimeOutcome {
                timestamp_ms: unix_timestamp_ms(),
                session_id: observation.session_id,
                plan_id: None,
                directive_id: None,
                bubble_id: None,
                stage: RuntimeStage::PointerSession,
                result_code: RuntimeResultCode::PortFailed,
                latency_bucket: RuntimeLatencyBucket::from_elapsed_ms(
                    monotonic_ms().saturating_sub(command_received_at_ms),
                ),
            },
        );
        return Err(error);
    }
    let effects = lock_runtime(&state).bubble_delivery.cancel();
    apply_bubble_effects(&app, effects, monotonic_ms());
    Ok(())
}

#[tauri::command]
async fn pointer_session_close(app: AppHandle, close: PointerSessionCloseV3) -> Result<(), String> {
    close.validate().map_err(str::to_owned)?;
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<CoreState>();
        pointer_session_close_blocking(task_app.clone(), state, close)
    })
    .await
    .map_err(|_| "指针会话关闭任务未能完成".to_string())?
}

fn pointer_session_close_blocking(
    app: AppHandle,
    state: State<'_, CoreState>,
    close: PointerSessionCloseV3,
) -> Result<(), String> {
    let _interaction_policy_lease = state
        .settings_transaction
        .try_lock()
        .map_err(|_| "设置策略提交期间暂停关闭指针会话".to_string())?;
    let reason = match close.reason {
        PointerSessionCloseReasonV3::Released => ClientCloseReason::Released,
        PointerSessionCloseReasonV3::Cancelled => ClientCloseReason::Cancelled,
        PointerSessionCloseReasonV3::Timeout => ClientCloseReason::Timeout,
        PointerSessionCloseReasonV3::LostCapture => ClientCloseReason::LostCapture,
    };
    let (identity, directive) = {
        let mut sessions = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let identity = sessions.active_identity();
        let directive =
            sessions.client_close(close.session_id, close.pointer_id, close.sequence, reason);
        (identity, directive)
    };
    if directive == SessionDirective::CancelDrag {
        let _ = end_drag_locked(&app, &state, true);
        apply_speech_stimulus(
            &app,
            &state,
            current_ms(),
            SpeechStimulus::DragEnded { cancelled: true },
        );
    }
    if directive != SessionDirective::None {
        emit_pointer_session_ended(
            &app,
            identity,
            close.reason != PointerSessionCloseReasonV3::Released,
        );
    }
    record_runtime_outcome(
        &state,
        RuntimeOutcome {
            timestamp_ms: unix_timestamp_ms(),
            session_id: Some(close.session_id),
            plan_id: None,
            directive_id: None,
            bubble_id: None,
            stage: RuntimeStage::PointerSession,
            result_code: if directive == SessionDirective::None {
                RuntimeResultCode::RejectedStale
            } else {
                match close.reason {
                    PointerSessionCloseReasonV3::Released => RuntimeResultCode::Completed,
                    PointerSessionCloseReasonV3::Timeout => RuntimeResultCode::TimedOut,
                    PointerSessionCloseReasonV3::Cancelled
                    | PointerSessionCloseReasonV3::LostCapture => RuntimeResultCode::Cancelled,
                }
            },
            latency_bucket: RuntimeLatencyBucket::Under16Ms,
        },
    );
    Ok(())
}

#[tauri::command]
fn in_place_action_observed(
    state: State<'_, CoreState>,
    observation: InPlaceActionObservationV3,
) -> Result<(), String> {
    observation.validate().map_err(str::to_owned)?;
    let directive_id = observation.directive_id;
    let presentation_result = observation.result;
    let mut data = lock_runtime(&state);
    let accepted = data.liveness.observe(monotonic_ms(), &observation);
    drop(data);
    record_runtime_outcome(
        &state,
        RuntimeOutcome {
            timestamp_ms: unix_timestamp_ms(),
            session_id: None,
            plan_id: None,
            directive_id: Some(directive_id),
            bubble_id: None,
            stage: RuntimeStage::InPlaceDirective,
            result_code: if !accepted {
                RuntimeResultCode::RejectedStale
            } else {
                match presentation_result {
                    InPlaceActionResultV3::Completed => RuntimeResultCode::Completed,
                    InPlaceActionResultV3::Cancelled => RuntimeResultCode::Cancelled,
                    InPlaceActionResultV3::Failed => RuntimeResultCode::PortFailed,
                }
            },
            latency_bucket: RuntimeLatencyBucket::Under16Ms,
        },
    );
    Ok(())
}

fn native_drag_threshold_physical() -> (f64, f64) {
    SystemNativePointer.drag_threshold_physical()
}

fn native_cursor_position() -> Option<PhysicalPosition<f64>> {
    SystemNativePointer
        .cursor_position()
        .ok()
        .map(|point| PhysicalPosition::new(point.x, point.y))
}

fn native_primary_button_state() -> NativeButtonState {
    SystemNativePointer.primary_button_state()
}

#[tauri::command]
fn input_observed(
    app: AppHandle,
    state: State<'_, CoreState>,
    protocol_version: u8,
    observation: InputObservation,
) -> Result<(), String> {
    if protocol_version != PROTOCOL_VERSION {
        eprintln!("[protocol] ignored unsupported input version {protocol_version}");
        return Ok(());
    }
    observation.validate().map_err(str::to_owned)?;
    match observation {
        InputObservation::SingleClick { .. } => {
            advance_tutorial_if_expected(&app, &state, 0, 1)?;
            let now_ms = current_ms();
            apply_interaction_action(&app, &state, now_ms, InteractionAction::SingleClick);
            apply_speech_stimulus(&app, &state, now_ms, SpeechStimulus::SingleClick);
            Ok(())
        }
        InputObservation::RepeatedClick { .. } => {
            advance_tutorial_if_expected(&app, &state, 0, 1)?;
            let now_ms = current_ms();
            apply_interaction_action(&app, &state, now_ms, InteractionAction::RepeatedClick);
            apply_speech_stimulus(&app, &state, now_ms, SpeechStimulus::RepeatedClick);
            Ok(())
        }
        InputObservation::Hover { .. } => {
            let now_ms = current_ms();
            apply_interaction_action(&app, &state, now_ms, InteractionAction::Hover);
            apply_speech_stimulus(&app, &state, now_ms, SpeechStimulus::Hover);
            Ok(())
        }
        InputObservation::Petting { .. } => {
            let now_ms = current_ms();
            apply_interaction_action(&app, &state, now_ms, InteractionAction::Petting);
            apply_speech_stimulus(&app, &state, now_ms, SpeechStimulus::Petting);
            Ok(())
        }
    }
}

#[tauri::command]
fn animation_observed(state: State<'_, CoreState>, observation: AnimationObservation) {
    if observation.protocol_version != PROTOCOL_VERSION {
        eprintln!("[protocol] ignored unsupported animation version");
        return;
    }
    let active_plan_id = { lock_runtime(&state).planner.active_plan().id };
    if active_plan_id != observation.plan_id {
        eprintln!(
            "[m1 protocol] ignored stale animation for plan {}",
            observation.plan_id
        );
    }
}

#[tauri::command]
fn local_hit_region_observed(
    state: State<'_, CoreState>,
    observation: HitRegionFacts,
) -> Result<(), String> {
    observation.validate().map_err(str::to_owned)?;
    let mut data = lock_runtime(&state);
    if observation.sequence <= data.last_hit_sequence {
        return Ok(());
    }
    data.last_hit_sequence = observation.sequence;
    data.hit_region = Some(observation);
    Ok(())
}

#[tauri::command]
fn presentation_bootstrap(app: AppHandle, state: State<'_, CoreState>) -> PresentationBootstrap {
    let _window_transaction = state
        .window_motion_transaction
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pointer_presentation = {
        let pointer = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pointer_presentation_v3(pointer.presentation())
    };
    let mut data = lock_runtime(&state);
    data.renderer_epoch = data.renderer_epoch.saturating_add(1).max(1);
    data.presentation_ready = false;
    data.last_presentation_sequence = 0;
    let snapshot = authoritative_runtime_snapshot_v3(
        &mut data,
        pointer_presentation,
        current_ms(),
        monotonic_ms(),
    );
    let renderer_epoch = data.renderer_epoch;
    let position = data.runtime_core.applied_position().clone();
    drop(data);
    let _ = activate_transparent_renderer(
        &mut TauriRendererBootstrap {
            app: &app,
            ignore_cursor_events: true,
        },
        &position,
    );
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: unix_timestamp_ms(),
            level: DiagnosticLevel::Info,
            component: DiagnosticComponent::Window,
            operation: DiagnosticOperation::Initialize,
            outcome: DiagnosticOutcome::Succeeded,
            error_code: None,
            count: Some(renderer_epoch.min(u64::from(u32::MAX)) as u32),
        },
    );
    PresentationBootstrap {
        protocol_version: RUNTIME_PROTOCOL_VERSION,
        renderer_epoch,
        snapshot,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentationBootstrap {
    protocol_version: u8,
    renderer_epoch: u64,
    snapshot: RuntimeSnapshotV3,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentationAck {
    protocol_version: u8,
    renderer_epoch: u64,
    accepted: bool,
}

#[tauri::command]
fn bubble_renderer_ready(
    app: AppHandle,
    state: State<'_, CoreState>,
    observation: BubbleRendererReadyV3,
) -> BubbleRendererReadyAckV3 {
    let renderer_epoch = observation.renderer_epoch;
    let now_ms = monotonic_ms();
    let (accepted, sequence, effects) = {
        let mut data = lock_runtime(&state);
        let accepted = data.bubble_delivery.renderer_ready(observation);
        let sequence = data.next_runtime_snapshot_sequence;
        data.next_runtime_snapshot_sequence = sequence.saturating_add(1);
        let effects = if accepted {
            tutorial_text(data.settings.tutorial_step)
                .map(|text| BubbleDirectiveV3 {
                    protocol_version: RUNTIME_PROTOCOL_VERSION,
                    sequence,
                    id: 1_000_000_u64.saturating_add(u64::from(data.settings.tutorial_step)),
                    visible_session_epoch: data.liveness.visible_session_epoch().max(1),
                    source: BubbleSourceV3::Tutorial,
                    priority: 3,
                    category: model::BubbleCategory::Greeting,
                    text: text.to_owned(),
                    anchor: model::BubbleAnchor::AbovePet,
                    delivery_timeout_ms: 500,
                    duration_ms: 6_000,
                    replacement: model::BubbleReplacePolicy::ReplaceCurrent,
                })
                .map(|directive| data.bubble_delivery.offer(directive, now_ms))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        (accepted, sequence, effects)
    };
    if accepted {
        if let Some(window) = app.get_webview_window("bubble") {
            let _ = window.hide();
        }
    }
    apply_bubble_effects(&app, effects, now_ms);
    BubbleRendererReadyAckV3 {
        protocol_version: RUNTIME_PROTOCOL_VERSION,
        sequence,
        renderer_epoch,
        accepted,
        outcome: if accepted {
            BubbleReadyOutcomeV3::Accepted
        } else {
            BubbleReadyOutcomeV3::Rejected
        },
    }
}

#[tauri::command]
fn bubble_prepared(app: AppHandle, state: State<'_, CoreState>, observation: BubblePreparedV3) {
    let now_ms = monotonic_ms();
    let effects = lock_runtime(&state)
        .bubble_delivery
        .prepared(observation, now_ms);
    apply_bubble_effects(&app, effects, now_ms);
}

#[tauri::command]
fn bubble_presented(app: AppHandle, state: State<'_, CoreState>, observation: BubblePresentedV3) {
    let now_ms = monotonic_ms();
    let effects = lock_runtime(&state)
        .bubble_delivery
        .presented(observation, now_ms);
    apply_bubble_effects(&app, effects, now_ms);
}

#[tauri::command]
fn bubble_elapsed(app: AppHandle, state: State<'_, CoreState>, observation: BubbleElapsedV3) {
    let effects = lock_runtime(&state).bubble_delivery.elapsed(observation);
    apply_bubble_effects(&app, effects, monotonic_ms());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RendererReadyRejection {
    Protocol,
    Dimensions,
    EmptyFrame,
    OpaqueCount,
    EpochMismatch,
    StaleSequence,
    NativeRestore,
}

fn classify_renderer_ready(
    observation: &RendererReadyObservation,
    expected_epoch: u64,
    last_sequence: u64,
) -> Result<(), RendererReadyRejection> {
    if observation.protocol_version != PROTOCOL_VERSION
        || observation.renderer_epoch == 0
        || observation.sequence == 0
    {
        return Err(RendererReadyRejection::Protocol);
    }
    if observation.width < 32
        || observation.height < 32
        || observation.width > 2_048
        || observation.height > 2_048
    {
        return Err(RendererReadyRejection::Dimensions);
    }
    if observation.opaque_pixel_count == 0 {
        return Err(RendererReadyRejection::EmptyFrame);
    }
    if observation.opaque_pixel_count > observation.width.saturating_mul(observation.height) {
        return Err(RendererReadyRejection::OpaqueCount);
    }
    if observation.renderer_epoch != expected_epoch {
        return Err(RendererReadyRejection::EpochMismatch);
    }
    if observation.sequence <= last_sequence {
        return Err(RendererReadyRejection::StaleSequence);
    }
    Ok(())
}

fn accept_renderer_ready(
    data: &mut RuntimeData,
    observation: RendererReadyObservation,
) -> Result<(), RendererReadyRejection> {
    classify_renderer_ready(
        &observation,
        data.renderer_epoch,
        data.last_presentation_sequence,
    )?;
    data.last_presentation_sequence = observation.sequence;
    Ok(())
}

#[tauri::command]
fn renderer_ready(
    app: AppHandle,
    state: State<'_, CoreState>,
    observation: RendererReadyObservation,
) -> PresentationAck {
    let renderer_epoch = observation.renderer_epoch;
    let mut result = {
        let mut data = lock_runtime(&state);
        accept_renderer_ready(&mut data, observation)
    };
    let mut visibility = None;
    if result.is_ok() {
        let _window_transaction = state
            .window_motion_transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let restore = {
            let data = lock_runtime(&state);
            if data.renderer_epoch != renderer_epoch {
                Err(RendererReadyRejection::EpochMismatch)
            } else {
                let position = data.runtime_core.applied_position().clone();
                let ignore_cursor_events =
                    data.settings.hit_test_mode == SettingsHitTestMode::ClickThrough;
                drop(data);
                commit_renderer_ready(
                    &mut TauriRendererBootstrap {
                        app: &app,
                        ignore_cursor_events,
                    },
                    &position,
                )
                .map_err(|()| RendererReadyRejection::NativeRestore)
            }
        };
        result = restore;
        if result.is_ok() {
            let mut data = lock_runtime(&state);
            if data.renderer_epoch == renderer_epoch {
                data.presentation_ready = true;
                visibility = Some(window_visibility(&data));
            } else {
                result = Err(RendererReadyRejection::EpochMismatch);
            }
        }
    }
    let accepted = result.is_ok();
    if let Some(visibility) = visibility {
        apply_window_visibility_state(&app, visibility);
    }
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: unix_timestamp_ms(),
            level: if accepted {
                DiagnosticLevel::Info
            } else {
                DiagnosticLevel::Warn
            },
            component: DiagnosticComponent::Window,
            operation: DiagnosticOperation::Apply,
            outcome: if accepted {
                DiagnosticOutcome::Succeeded
            } else {
                DiagnosticOutcome::Failed
            },
            error_code: result.err().map(|reason| match reason {
                RendererReadyRejection::Protocol => DiagnosticErrorCode::RendererProtocol,
                RendererReadyRejection::Dimensions => DiagnosticErrorCode::RendererDimensions,
                RendererReadyRejection::EmptyFrame => DiagnosticErrorCode::RendererEmptyFrame,
                RendererReadyRejection::OpaqueCount => DiagnosticErrorCode::RendererOpaqueCount,
                RendererReadyRejection::EpochMismatch => DiagnosticErrorCode::RendererEpochMismatch,
                RendererReadyRejection::StaleSequence => DiagnosticErrorCode::RendererStaleSequence,
                RendererReadyRejection::NativeRestore => DiagnosticErrorCode::Unavailable,
            }),
            count: Some(renderer_epoch.min(u64::from(u32::MAX)) as u32),
        },
    );
    PresentationAck {
        protocol_version: PROTOCOL_VERSION,
        renderer_epoch,
        accepted,
    }
}

/// A fully copied request is deliberately built before a window query and
/// applied after the runtime mutex is released. Tauri's position/cursor
/// getters synchronously wait for the UI event loop on Windows; using either
/// while holding `RuntimeData` can deadlock a tray or single-instance event.
#[derive(Clone)]
struct NativeHitTestRequest {
    generation: u64,
    dragging: bool,
    mode: PolicyHitTestMode,
    facts: Option<HitRegionFacts>,
    last_applied: Option<bool>,
    window_x: i32,
    window_y: i32,
    window_width: u32,
    window_height: u32,
    cursor_x: f64,
    cursor_y: f64,
}

fn next_native_hit_test_command(request: &NativeHitTestRequest) -> Option<bool> {
    let ignore = if request.dragging {
        // Native smart-hit sampling must never turn the small pet window
        // transparent while it owns a pointer capture for a drag.
        false
    } else if request.mode == PolicyHitTestMode::ClickThrough {
        true
    } else {
        let x = (request.cursor_x - f64::from(request.window_x))
            / f64::from(request.window_width.max(1));
        let y = (request.cursor_y - f64::from(request.window_y))
            / f64::from(request.window_height.max(1));
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            true
        } else {
            match decide_hit_test(request.mode, request.facts.as_ref(), x, y).command {
                HitTestCommand::SetIgnoreCursorEvents(ignore) => ignore,
            }
        }
    };
    (request.last_applied != Some(ignore)).then_some(ignore)
}

fn build_native_hit_test_request(
    app: &AppHandle,
    mode: PolicyHitTestMode,
    facts: Option<HitRegionFacts>,
    last_applied: Option<bool>,
    dragging: bool,
    generation: u64,
) -> Option<NativeHitTestRequest> {
    let Some(pet) = app.get_webview_window(PET_WINDOW) else {
        return None;
    };
    let position = pet.outer_position().ok()?;
    let size = pet.outer_size().ok()?;
    let cursor = pet.cursor_position().ok()?;
    Some(NativeHitTestRequest {
        generation,
        dragging,
        mode,
        facts,
        last_applied,
        window_x: position.x,
        window_y: position.y,
        window_width: size.width,
        window_height: size.height,
        cursor_x: cursor.x,
        cursor_y: cursor.y,
    })
}

fn apply_native_hit_test(app: &AppHandle, request: &NativeHitTestRequest) -> Option<bool> {
    let requested_ignore = next_native_hit_test_command(request)?;
    let state = app.state::<CoreState>();
    let _window_transaction = state.window_motion_transaction.try_lock().ok()?;
    let native_pressed = matches!(native_primary_button_state(), NativeButtonState::Pressed);
    let execution = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .validate_hit_test(request.generation, native_pressed, requested_ignore);
    let ignore = match execution {
        HitTestExecution::Stale => return None,
        HitTestExecution::ApplyInteractive => false,
        HitTestExecution::ApplyClickThrough => true,
    };
    let pet = app.get_webview_window(PET_WINDOW)?;
    pet.set_ignore_cursor_events(ignore).ok()?;
    if ignore {
        let still_current = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .hit_test_is_current(request.generation);
        let pressed_after_apply =
            matches!(native_primary_button_state(), NativeButtonState::Pressed);
        if !still_current || pressed_after_apply {
            // Close the only remaining check/apply race: a newer Open or a
            // physical press that arrived during the native window call wins.
            pet.set_ignore_cursor_events(false).ok()?;
            return Some(false);
        }
    }
    Some(ignore)
}

fn refresh_native_hit_test(app: &AppHandle) {
    let state = app.state::<CoreState>();
    let Ok(_interaction_policy_lease) = state.settings_transaction.try_lock() else {
        return;
    };
    let (mode, facts, last_applied, dragging) = {
        let data = lock_runtime(&state);
        (
            match data.settings.hit_test_mode {
                SettingsHitTestMode::Smart => PolicyHitTestMode::Smart,
                SettingsHitTestMode::ClickThrough => PolicyHitTestMode::ClickThrough,
            },
            data.hit_region.clone(),
            data.last_ignore_cursor_events,
            data.drag.is_some() || data.planner.behavior() == model::BehaviorState::Dragged,
        )
    };
    let generation = state
        .pointer_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .hit_test_generation();
    let Some(request) =
        build_native_hit_test_request(app, mode, facts, last_applied, dragging, generation)
    else {
        return;
    };
    if let Some(ignore) = apply_native_hit_test(app, &request) {
        lock_runtime(&state).last_ignore_cursor_events = Some(ignore);
    }
}

#[tauri::command]
fn show_context_menu(
    app: AppHandle,
    state: State<'_, CoreState>,
    menus: State<'_, MenuHandles>,
) -> Result<(), String> {
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    pet.popup_menu(&menus.menu)
        .map_err(|error| error.to_string())?;
    advance_tutorial_if_expected(&app, &state, 2, 3)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn open_settings_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(SETTINGS_WINDOW) {
        window
            .show()
            .map_err(|_| "settings window unavailable".to_string())?;
        window
            .set_focus()
            .map_err(|_| "settings window unavailable".to_string())?;
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(
        app,
        SETTINGS_WINDOW,
        WebviewUrl::App("settings.html".into()),
    )
    .title("云尾兽设置")
    .inner_size(560.0, 720.0)
    .min_inner_size(420.0, 560.0)
    .resizable(true)
    .decorations(true)
    .transparent(false)
    .always_on_top(false)
    .skip_taskbar(false)
    .center()
    .prevent_overflow()
    .build()
    .map_err(|_| "settings window unavailable".to_string())?;
    let close_window = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = close_window.hide();
        }
    });
    Ok(())
}

fn request_menu_patch(app: &AppHandle, id: &str, patch: SettingsPatch) {
    let _ = apply_settings_request(
        app.clone(),
        app.state(),
        SettingsRequest {
            protocol_version: PROTOCOL_VERSION,
            request_id: format!("tray-{id}-{}", current_ms()),
            patch,
        },
    );
}

fn tray_settings_patch(id: &str, settings: &PetSettings) -> Option<SettingsPatch> {
    Some(match id {
        "sound" => SettingsPatch {
            sound_enabled: Some(!settings.sound_enabled),
            ..Default::default()
        },
        "autostart" => SettingsPatch {
            autostart_enabled: Some(!settings.autostart_enabled),
            ..Default::default()
        },
        "scale-small" => SettingsPatch {
            scale: Some(PetScale::Small),
            ..Default::default()
        },
        "scale-medium" => SettingsPatch {
            scale: Some(PetScale::Medium),
            ..Default::default()
        },
        "scale-large" => SettingsPatch {
            scale: Some(PetScale::Large),
            ..Default::default()
        },
        "reset-position" => SettingsPatch {
            monitor_id: Some(None),
            normalized_anchor_x: Some(PetSettings::default().home_anchor.normalized_anchor_x),
            ..Default::default()
        },
        _ => return None,
    })
}

fn handle_menu(app: &AppHandle, id: &str) {
    let state = app.state::<CoreState>();
    // Do not let an `if let` temporary retain RuntimeData while a settings
    // transaction re-enters it. This callback is deliberately dispatched from
    // the Windows UI thread before it reaches here.
    let settings = { lock_runtime(&state).settings.clone() };
    if let Some(patch) = tray_settings_patch(id, &settings) {
        request_menu_patch(app, id, patch);
        return;
    }
    match id {
        "visible" => {
            let state = app.state::<CoreState>();
            let visible = lock_runtime(&state).manually_hidden;
            let _ = set_pet_visible_blocking(app.clone(), state, visible);
        }
        "settings" => {
            if open_settings_window(app).is_err() {
                let state = app.state::<CoreState>();
                record_diagnostic(
                    &state,
                    DiagnosticEvent {
                        timestamp_ms: unix_timestamp_ms(),
                        level: DiagnosticLevel::Error,
                        component: DiagnosticComponent::Window,
                        operation: DiagnosticOperation::Initialize,
                        outcome: DiagnosticOutcome::Failed,
                        error_code: Some(DiagnosticErrorCode::Unavailable),
                        count: None,
                    },
                );
            }
        }
        "quit" => app.exit(0),
        _ => {}
    }
}

/// Tauri invokes tray callbacks on the Windows message thread. Menu/window
/// APIs can synchronously marshal back to that same thread, so the callback
/// must only hand off an intent and return.
fn enqueue_menu_action(app: AppHandle, id: String) {
    thread::spawn(move || handle_menu(&app, &id));
}

fn activate_from_second_instance(app: AppHandle) {
    thread::spawn(move || {
        let state = app.state::<CoreState>();
        let (speech, visibility, manually_hidden, settings) = {
            let mut data = lock_runtime(&state);
            data.manually_hidden = false;
            sync_liveness_visibility(&mut data);
            let speech = react_to_speech(&mut data, current_ms(), SpeechStimulus::ContextChanged);
            (
                speech,
                window_visibility(&data),
                data.manually_hidden,
                data.settings.clone(),
            )
        };
        apply_speech_presentation(&app, speech);
        apply_window_visibility_state(&app, visibility);
        // This runs off the UI callback thread. `sync_menu` may synchronously
        // marshal to the main loop, which is now free to service it.
        sync_menu_settings(&app, manually_hidden, &settings);
        let activation =
            lifecycle::activate_existing_instance(&mut TauriInstanceWindows { app: &app });
        record_diagnostic(
            &state,
            DiagnosticEvent {
                timestamp_ms: unix_timestamp_ms(),
                level: if activation == ActivationStatus::Activated {
                    DiagnosticLevel::Info
                } else {
                    DiagnosticLevel::Warn
                },
                component: DiagnosticComponent::SingleInstance,
                operation: DiagnosticOperation::Apply,
                outcome: if activation == ActivationStatus::Activated {
                    DiagnosticOutcome::Succeeded
                } else {
                    DiagnosticOutcome::Degraded
                },
                error_code: (activation == ActivationStatus::Degraded)
                    .then_some(DiagnosticErrorCode::Unavailable),
                count: None,
            },
        );
    });
}

fn create_menu(app: &tauri::App) -> tauri::Result<MenuHandles> {
    let settings = lock_runtime(&app.state::<CoreState>()).settings.clone();
    let visible = CheckMenuItem::with_id(app, "visible", "显示宠物", true, true, None::<&str>)?;
    let sound = CheckMenuItem::with_id(
        app,
        "sound",
        "声音",
        true,
        settings.sound_enabled,
        None::<&str>,
    )?;
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "开机启动",
        true,
        settings.autostart_enabled,
        None::<&str>,
    )?;
    let small = CheckMenuItem::with_id(
        app,
        "scale-small",
        "小（120px）",
        true,
        settings.scale == PetScale::Small,
        None::<&str>,
    )?;
    let medium = CheckMenuItem::with_id(
        app,
        "scale-medium",
        "中（180px）",
        true,
        settings.scale == PetScale::Medium,
        None::<&str>,
    )?;
    let large = CheckMenuItem::with_id(
        app,
        "scale-large",
        "大（260px）",
        true,
        settings.scale == PetScale::Large,
        None::<&str>,
    )?;
    let menu = MenuBuilder::new(app)
        .item(&visible)
        .text("settings", "设置…")
        .separator()
        .item(&small)
        .item(&medium)
        .item(&large)
        .separator()
        .item(&sound)
        .item(&autostart)
        .separator()
        .text("reset-position", "重置位置")
        .text("quit", "退出")
        .build()?;
    Ok(MenuHandles {
        menu,
        visible,
        sound,
        autostart,
        small,
        medium,
        large,
    })
}

fn configure_windows(app: &tauri::App) -> tauri::Result<()> {
    if let Some(pet) = app.get_webview_window(PET_WINDOW) {
        pet.set_always_on_top(true)?;
        pet.set_skip_taskbar(true)?;
        pet.set_shadow(false)?;
    }
    if let Some(bubble) = app.get_webview_window(BUBBLE_WINDOW) {
        bubble.set_always_on_top(true)?;
        bubble.set_skip_taskbar(true)?;
        bubble.set_shadow(false)?;
        bubble.set_ignore_cursor_events(true)?;
        bubble.set_focusable(false)?;
        bubble.hide()?;
    }
    Ok(())
}

fn start_runtime(app: AppHandle) {
    start_motion_effect_worker(app.clone());
    start_persistence_effect_worker(app.clone());
    start_diagnostic_effect_worker(app.clone());
    thread::spawn(move || {
        let mut last_environment_check_ms = 0_u64;
        let mut last_hit_test_ms = 0_u64;
        let mut last_visible_epoch = 0_u64;
        let mut clock_guard = RuntimeClockGuard::default();
        let mut snapshot_gate = SnapshotEmissionGate::default();
        loop {
            let state = app.state::<CoreState>();
            let runtime_before_sleep_ms = current_ms();
            let monotonic_before_sleep_ms = monotonic_ms();
            let pointer_active = state
                .pointer_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active_identity()
                .is_some();
            let (visible, active_visual, deadlines) = {
                let data = lock_runtime(&state);
                let visible = window_visible(&data);
                let smart_hit_test = data.settings.hit_test_mode == SettingsHitTestMode::Smart;
                (
                    visible,
                    data.drag.is_some()
                        || data.liveness.has_active_action()
                        || data.planner.behavior() != model::BehaviorState::Idle,
                    RuntimeDeadlines {
                        planner_in_ms: visible.then(|| {
                            data.planner
                                .next_action_due_at_ms()
                                .saturating_sub(runtime_before_sleep_ms)
                        }),
                        liveness_in_ms: visible
                            .then(|| data.liveness.next_deadline_ms())
                            .flatten()
                            .map(|deadline| deadline.saturating_sub(monotonic_before_sleep_ms)),
                        speech_in_ms: visible.then(|| {
                            data.speech
                                .next_ambient_ms()
                                .saturating_sub(runtime_before_sleep_ms)
                        }),
                        bubble_in_ms: data
                            .bubble_delivery
                            .next_deadline_ms()
                            .map(|deadline| deadline.saturating_sub(monotonic_before_sleep_ms)),
                        snapshot_in_ms: Some(
                            snapshot_gate.next_recovery_in_ms(monotonic_before_sleep_ms),
                        ),
                        environment_in_ms: Some(
                            last_environment_check_ms
                                .saturating_add(ENVIRONMENT_POLL_MS)
                                .saturating_sub(monotonic_before_sleep_ms),
                        ),
                        hit_test_in_ms: ((visible && smart_hit_test) || pointer_active).then(
                            || {
                                last_hit_test_ms
                                    .saturating_add(SMART_HIT_TEST_POLL_MS)
                                    .saturating_sub(monotonic_before_sleep_ms)
                            },
                        ),
                    },
                )
            };
            let work = deadlines.work_after_wait(visible && active_visual, pointer_active);
            thread::sleep(Duration::from_millis(work.wait_ms));

            let liveness_now_ms = monotonic_ms();
            if clock_guard.observe(liveness_now_ms) {
                let recovered_epoch = {
                    let mut data = lock_runtime(&state);
                    let now_ms = current_ms();
                    let confirmed_position = data.runtime_core.applied_position().clone();
                    let idle = data
                        .planner
                        .recover_visible_session(now_ms, confirmed_position);
                    data.runtime_core.replace_motion_plan(idle);
                    let recovered = data
                        .liveness
                        .recover_from_clock_discontinuity(liveness_now_ms);
                    data.speech.recover_from_clock_discontinuity(now_ms);
                    recovered.then(|| data.liveness.visible_session_epoch().max(1))
                };
                if let Some(visible_session_epoch) = recovered_epoch {
                    last_visible_epoch = visible_session_epoch;
                    record_runtime_milestone(
                        &state,
                        RuntimeMilestone {
                            timestamp_ms: unix_timestamp_ms(),
                            runtime_elapsed_ms: liveness_now_ms,
                            visible_session_epoch,
                            event: RuntimeMilestoneEvent::VisibleSessionStarted {
                                reason: RuntimeSessionReason::ClockDiscontinuity,
                            },
                        },
                    );
                }
            }
            if work.environment_due {
                last_environment_check_ms = liveness_now_ms;
                update_windows_environment(&app);
            }

            if work.hit_test_due {
                last_hit_test_ms = liveness_now_ms;
                update_native_pointer_drag(&app);
            }
            if !work.domain_due {
                if work.hit_test_due {
                    refresh_native_hit_test(&app);
                }
                continue;
            }

            // Only pure Rust state transition and correlated motion submission
            // live inside this fence. Tauri getters/setters and presentation
            // must execute after release to avoid blocking the Windows UI loop.
            let Ok(_interaction_policy_fence) = state.settings_transaction.try_lock() else {
                continue;
            };
            let now_ms = current_ms();
            let (pointer_active, pointer_presentation) = {
                let pointer = state
                    .pointer_session
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (
                    pointer.active_identity().is_some(),
                    pointer_presentation_v3(pointer.presentation()),
                )
            };
            let (speech, runtime_snapshot_v3, motion_effects, bubble_effects, milestones) = {
                let mut data = lock_runtime(&state);
                let mut milestones = Vec::new();
                let speech = react_to_speech(&mut data, now_ms, SpeechStimulus::AmbientTick);
                let visible = window_visible(&data);
                let rhythm = data.settings.rhythm_preset;
                data.liveness
                    .sync_visibility(visible, liveness_now_ms, rhythm);
                let visible_session_epoch = data.liveness.visible_session_epoch().max(1);
                if visible && visible_session_epoch != last_visible_epoch {
                    milestones.push(RuntimeMilestone {
                        timestamp_ms: unix_timestamp_ms(),
                        runtime_elapsed_ms: liveness_now_ms,
                        visible_session_epoch,
                        event: RuntimeMilestoneEvent::VisibleSessionStarted {
                            reason: if last_visible_epoch == 0 {
                                RuntimeSessionReason::Startup
                            } else {
                                RuntimeSessionReason::VisibilityRestored
                            },
                        },
                    });
                    last_visible_epoch = visible_session_epoch;
                }
                let dragging =
                    data.drag.is_some() || data.planner.behavior() == model::BehaviorState::Dragged;
                let motion_active = !matches!(
                    data.planner.behavior(),
                    model::BehaviorState::Idle | model::BehaviorState::Dragged
                );
                let bubble_effects = if visible {
                    data.bubble_delivery.tick(liveness_now_ms)
                } else {
                    data.bubble_delivery.cancel()
                };
                let bubble_visible = !matches!(
                    data.bubble_delivery.snapshot(liveness_now_ms).stage,
                    runtime_protocol::BubbleStageV3::Vacant
                        | runtime_protocol::BubbleStageV3::Closed
                );
                let in_place = data.liveness.tick(
                    liveness_now_ms,
                    ActionAvailability {
                        pointer_active,
                        dragging,
                        motion_active,
                        bubble_visible,
                    },
                );
                if let Some(directive) = in_place {
                    milestones.push(RuntimeMilestone {
                        timestamp_ms: unix_timestamp_ms(),
                        runtime_elapsed_ms: liveness_now_ms,
                        visible_session_epoch,
                        event: RuntimeMilestoneEvent::InPlaceStarted {
                            directive_id: directive.id,
                            source: diagnostic_action_source(directive.source),
                        },
                    });
                }
                let action_active = data.liveness.has_active_action();
                let motion_effects = if visible && !dragging && !action_active && !bubble_visible {
                    let active_plan = data.planner.active_plan().clone();
                    data.runtime_core.replace_motion_plan(active_plan);
                    data.runtime_core
                        .transition(RuntimeEvent::MotionDeadline { now_ms })
                } else {
                    Vec::new()
                };
                // Sample and submit the current plan before the planner changes
                // an expired walk into idle. This guarantees that the exact
                // endpoint reaches the native window and remains confirmable.
                let next_plan = if visible
                    && !bubble_visible
                    && !action_active
                    && data.planner.behavior() != model::BehaviorState::Dragged
                {
                    data.planner.tick(now_ms)
                } else {
                    None
                };
                if let Some(plan) = next_plan {
                    if let Some(kind) = diagnostic_motion_kind(plan.kind) {
                        milestones.push(RuntimeMilestone {
                            timestamp_ms: unix_timestamp_ms(),
                            runtime_elapsed_ms: liveness_now_ms,
                            visible_session_epoch,
                            event: RuntimeMilestoneEvent::MotionStarted {
                                plan_id: plan.id,
                                kind,
                            },
                        });
                    }
                    data.runtime_core.replace_motion_plan(plan);
                }
                let runtime_snapshot_v3 = authoritative_runtime_snapshot_v3(
                    &mut data,
                    pointer_presentation,
                    now_ms,
                    liveness_now_ms,
                );
                (
                    speech,
                    runtime_snapshot_v3,
                    motion_effects,
                    bubble_effects,
                    milestones,
                )
            };
            for milestone in milestones {
                record_runtime_milestone(&state, milestone);
            }
            for effect in motion_effects {
                state.effects.submit_motion(effect);
            }
            drop(_interaction_policy_fence);

            // All synchronous Tauri getters/setters and event emission execute
            // after the interaction-policy fence and RuntimeData lock.
            apply_speech_presentation(&app, speech);
            apply_bubble_effects(&app, bubble_effects, liveness_now_ms);
            let snapshot_key = runtime_snapshot_emission_key(&runtime_snapshot_v3);
            if snapshot_gate.should_emit(snapshot_key, liveness_now_ms) {
                let _ = app.emit("runtime://snapshot-v3", runtime_snapshot_v3);
            }
            if work.hit_test_due {
                refresh_native_hit_test(&app);
            }
        }
    });
}

fn update_native_pointer_drag(app: &AppHandle) {
    let state = app.state::<CoreState>();
    let Ok(_interaction_policy_lease) = state.settings_transaction.try_lock() else {
        return;
    };
    let visible = { window_visible(&lock_runtime(&state)) };
    let (identity, was_dragging) = {
        let session = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (session.active_identity(), session.active_drag())
    };
    let button = was_dragging.then(native_primary_button_state);
    let mut directive = {
        let mut sessions = state
            .pointer_session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !visible {
            sessions.cancel_for_environment()
        } else {
            let watchdog = sessions.watchdog(monotonic_ms());
            if watchdog != SessionDirective::None {
                watchdog
            } else {
                SessionDirective::None
            }
        }
    };
    if directive == SessionDirective::None {
        if let Some(button) = button {
            let observed_button =
                if button == NativeButtonState::Pressed && drag_pet_locked(app, &state).is_err() {
                    NativeButtonState::Unreadable
                } else {
                    button
                };
            directive = state
                .pointer_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .native_sample(monotonic_ms(), observed_button);
        }
    }
    let cancelled = match directive {
        SessionDirective::FinishDrag => false,
        SessionDirective::CancelDrag | SessionDirective::EndSession => true,
        SessionDirective::None => return,
    };
    let mut final_cancelled = cancelled;
    if was_dragging {
        if end_drag_locked(app, &state, cancelled).is_err() {
            final_cancelled = true;
        }
        apply_speech_stimulus(
            app,
            &state,
            current_ms(),
            SpeechStimulus::DragEnded {
                cancelled: final_cancelled,
            },
        );
    }
    emit_pointer_session_ended(app, identity, final_cancelled);
}

fn emit_pointer_session_ended(
    app: &AppHandle,
    identity: Option<pointer_session::PointerSessionIdentity>,
    cancelled: bool,
) {
    if let Some(identity) = identity {
        let _ = app.emit(
            POINTER_SESSION_ENDED_EVENT,
            PointerSessionEndedV3 {
                protocol_version: RUNTIME_PROTOCOL_VERSION,
                sequence: identity.epoch,
                session_id: identity.session_id,
                pointer_id: identity.pointer_id,
                session_epoch: identity.epoch,
                outcome: if cancelled {
                    PointerSessionEndOutcomeV3::Cancelled
                } else {
                    PointerSessionEndOutcomeV3::Released
                },
            },
        );
    }
}

fn start_persistence_effect_worker(app: AppHandle) {
    let (effects, store) = {
        let state = app.state::<CoreState>();
        (Arc::clone(&state.effects), state.store.clone())
    };
    thread::spawn(move || loop {
        let effect = effects.wait_persistence();
        let result = store
            .save(&effect.settings)
            .map_err(|error| error.to_string());
        let _ = effect.result.send(result);
    });
}

fn start_diagnostic_effect_worker(app: AppHandle) {
    let effects = {
        let state = app.state::<CoreState>();
        Arc::clone(&state.effects)
    };
    thread::spawn(move || loop {
        let event = effects.wait_diagnostic();
        let state = app.state::<CoreState>();
        write_diagnostic(&state, event);
    });
}

fn start_motion_effect_worker(app: AppHandle) {
    let effects = {
        let state = app.state::<CoreState>();
        Arc::clone(&state.effects)
    };
    thread::spawn(move || loop {
        let effect = effects.wait_motion();
        let state = app.state::<CoreState>();
        let _transaction = state
            .window_motion_transaction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (operation_id, plan_id, plan_sequence, motion_kind, terminal) = match &effect {
            RuntimeEffect::ApplyWindowPosition {
                operation_id,
                plan_id,
                plan_sequence,
                motion_kind,
                terminal,
                ..
            } => (
                *operation_id,
                *plan_id,
                *plan_sequence,
                *motion_kind,
                *terminal,
            ),
        };
        if !lock_runtime(&state)
            .runtime_core
            .is_pending_window_operation(operation_id, plan_sequence)
        {
            record_runtime_outcome(
                &state,
                RuntimeOutcome {
                    timestamp_ms: unix_timestamp_ms(),
                    session_id: None,
                    plan_id: Some(plan_id),
                    directive_id: Some(operation_id),
                    bubble_id: None,
                    stage: RuntimeStage::MotionPlan,
                    result_code: RuntimeResultCode::RejectedStale,
                    latency_bucket: RuntimeLatencyBucket::Under16Ms,
                },
            );
            continue;
        }
        let started_at_ms = monotonic_ms();
        let result = execute_runtime_window_effect(&app, effect);
        let result_code = if matches!(result, RuntimeEvent::WindowPositionApplied { .. }) {
            RuntimeResultCode::Completed
        } else {
            RuntimeResultCode::PortFailed
        };
        lock_runtime(&state).runtime_core.transition(result);
        record_runtime_outcome(
            &state,
            RuntimeOutcome {
                timestamp_ms: unix_timestamp_ms(),
                session_id: None,
                plan_id: Some(plan_id),
                directive_id: Some(operation_id),
                bubble_id: None,
                stage: RuntimeStage::MotionPlan,
                result_code,
                latency_bucket: RuntimeLatencyBucket::from_elapsed_ms(
                    monotonic_ms().saturating_sub(started_at_ms),
                ),
            },
        );
        if terminal && result_code == RuntimeResultCode::Completed {
            let runtime_kind = diagnostic_motion_kind(motion_kind);
            if let Some(kind) = runtime_kind {
                let visible_session_epoch =
                    lock_runtime(&state).liveness.visible_session_epoch().max(1);
                record_runtime_milestone(
                    &state,
                    RuntimeMilestone {
                        timestamp_ms: unix_timestamp_ms(),
                        runtime_elapsed_ms: monotonic_ms(),
                        visible_session_epoch,
                        event: RuntimeMilestoneEvent::MotionCompleted { plan_id, kind },
                    },
                );
            }
        }
    });
}

fn try_apply_m1_position<R: Runtime>(
    app: &AppHandle<R>,
    point: &WorldPoint,
) -> Result<WorldPoint, ()> {
    let Some(pet) = app.get_webview_window(PET_WINDOW) else {
        return Err(());
    };
    let Ok(areas) = monitor_areas(&pet) else {
        return Err(());
    };
    let Some(area) = areas.iter().find(|area| area.id == point.monitor_id) else {
        return Err(());
    };
    let x = area.x + (point.x_logical * area.scale_factor).round() as i32;
    let y = area.y + (point.y_logical * area.scale_factor).round() as i32;
    pet.set_position(PhysicalPosition::new(x, y))
        .map_err(|_| ())?;
    place_bubble(app, x, y, area)?;
    Ok(point.clone())
}

fn retry_position_recovery(app: &AppHandle, state: &CoreState) -> Result<bool, ()> {
    let _settings_transaction = state.settings_transaction.try_lock().map_err(|_| ())?;
    retry_position_recovery_locked(app, state)
}

fn retry_position_recovery_locked(app: &AppHandle, state: &CoreState) -> Result<bool, ()> {
    let now_ms = current_ms();
    let (settings, requested_position) = {
        let data = lock_runtime(state);
        if !data.position_recovery.needs_retry() {
            return Ok(false);
        }
        (data.settings.clone(), data.planner.position_at(now_ms))
    };
    let pet = app.get_webview_window(PET_WINDOW).ok_or(())?;
    let areas = monitor_areas(&pet).map_err(|_| ())?;
    let area = if settings.position_mode == PositionMode::Fixed {
        selected_monitor(&pet, settings.home_anchor.monitor_id.as_deref()).map_err(|_| ())?
    } else if let Some(area) = areas
        .iter()
        .find(|area| area.id == requested_position.monitor_id)
        .cloned()
    {
        area
    } else {
        selected_monitor(&pet, settings.home_anchor.monitor_id.as_deref()).map_err(|_| ())?
    };
    let (placement, footing) = safe_recovery_placement(&settings, area, &requested_position);
    TauriDropTransactionPort { app, state }.apply_placement(&placement)?;
    pet.set_ignore_cursor_events(settings.hit_test_mode == SettingsHitTestMode::ClickThrough)
        .map_err(|_| ())?;
    let (plan, snapshot) = {
        let mut data = lock_runtime(state);
        data.position_recovery.confirm_native_recovery();
        data.planner.reanchor(now_ms, footing, placement.position);
        m1_plan_presentation(&mut data, now_ms)
    };
    let _ = (plan, snapshot);
    Ok(true)
}

fn execute_runtime_window_effect<R: Runtime>(
    app: &AppHandle<R>,
    effect: RuntimeEffect,
) -> RuntimeEvent {
    execute_window_motion(&mut TauriWindowMotionPort { app }, effect)
}

struct TauriWindowMotionPort<'a, R: Runtime> {
    app: &'a AppHandle<R>,
}

impl<R: Runtime> WindowMotionPort for TauriWindowMotionPort<'_, R> {
    type Error = ();

    fn apply_position(&mut self, position: &WorldPoint) -> Result<WorldPoint, Self::Error> {
        try_apply_m1_position(self.app, position)
    }
}

fn update_windows_environment(app: &AppHandle) {
    #[cfg(target_os = "windows")]
    let ignored = [PET_WINDOW, BUBBLE_WINDOW]
        .iter()
        .filter_map(|label| app.get_webview_window(label))
        .filter_map(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize)
        .collect::<Vec<_>>();
    #[cfg(not(target_os = "windows"))]
    let ignored = Vec::new();

    let now_ms = current_ms();
    let environment_snapshot = platform::WindowsEnvironmentPort::new(ignored).snapshot(now_ms);

    let state = app.state::<CoreState>();
    let Ok(_transaction) = state.settings_transaction.try_lock() else {
        return;
    };
    let recovered_position = retry_position_recovery_locked(app, &state).unwrap_or(false);
    let (fixed_settings, is_fixed) = {
        let data = lock_runtime(&state);
        (
            data.settings.clone(),
            data.settings.position_mode == PositionMode::Fixed,
        )
    };
    // `selected_monitor` performs synchronous Tauri window queries, so it
    // must not run while an IPC/tray handler is waiting for RuntimeData.
    let fixed_footing = if is_fixed {
        app.get_webview_window(PET_WINDOW)
            .and_then(|pet| {
                selected_monitor(&pet, fixed_settings.home_anchor.monitor_id.as_deref()).ok()
            })
            .map(|area| planner_placement(&fixed_settings, area).footing)
    } else {
        None
    };
    let (plan, runtime, speech, visibility, visibility_milestone) = {
        let mut data = lock_runtime(&state);
        let recovery = RecoveryPosition {
            monitor_id: data.settings.home_anchor.monitor_id.clone(),
            normalized_x: data.settings.home_anchor.normalized_anchor_x,
        };
        let mut decision = data.environment_policy.resolve(
            &environment_snapshot,
            f64::from(data.settings.scale.logical_pixels()),
            Some(&recovery),
            data.manually_hidden,
        );
        let mut follow_target = None;
        if !is_fixed {
            if let Some(authoritative) = decision.footing.as_ref() {
                let changed = data
                    .follow_position
                    .observe_authoritative_footing(authoritative);
                if !changed {
                    if let Some(offset) = data.follow_position.active_offset() {
                        decision.footing = Some(offset.transient_footing.clone());
                        follow_target = data.follow_position.resolve_position();
                    }
                }
            }
        } else {
            data.follow_position.clear();
        }
        if let Some(footing) = decision.footing.as_ref() {
            if let Some(monitor) = environment_snapshot
                .monitors
                .iter()
                .find(|monitor| monitor.id == footing.monitor_id)
            {
                data.pointer_scale_factor = monitor.scale_factor.max(0.5);
                state
                    .pointer_scale_factor_bits
                    .store(data.pointer_scale_factor.to_bits(), Ordering::Release);
            }
        }
        if is_fixed && decision.visibility_reason.is_none() {
            if let Some(footing) = fixed_footing {
                decision.footing = Some(footing);
            }
        }
        let changed_visibility = data.visibility_reason != decision.visibility_reason;
        data.visibility_reason = decision.visibility_reason;
        if changed_visibility {
            sync_liveness_visibility(&mut data);
        }
        let visibility_milestone = changed_visibility.then(|| RuntimeMilestone {
            timestamp_ms: unix_timestamp_ms(),
            runtime_elapsed_ms: monotonic_ms(),
            visible_session_epoch: data.liveness.visible_session_epoch().max(1),
            event: RuntimeMilestoneEvent::EnvironmentVisibilityChanged {
                visible: decision.visibility_reason.is_none(),
                reason: match decision.visibility_reason {
                    None => RuntimeEnvironmentVisibilityReason::Available,
                    Some(VisibilityReason::Fullscreen) => {
                        RuntimeEnvironmentVisibilityReason::Fullscreen
                    }
                    Some(VisibilityReason::SpecifiedApp) => {
                        RuntimeEnvironmentVisibilityReason::SpecifiedApp
                    }
                    Some(VisibilityReason::DesktopOnlyForeground) => {
                        RuntimeEnvironmentVisibilityReason::DesktopOnlyForeground
                    }
                    Some(VisibilityReason::MonitorUnavailable) => {
                        RuntimeEnvironmentVisibilityReason::MonitorUnavailable
                    }
                },
            },
        });
        let mut plan = None;
        let mut runtime = None;
        if let Some(footing) = decision.footing {
            let follow_target_changed = follow_target
                .as_ref()
                .is_some_and(|target| data.planner.position_at(now_ms) != *target);
            if (*data.planner.footing() != footing || follow_target_changed)
                && data.planner.behavior() != model::BehaviorState::Dragged
            {
                let point = follow_target
                    .filter(|target| target.monitor_id == footing.monitor_id)
                    .unwrap_or_else(|| {
                        let x = if data.planner.position().monitor_id == footing.monitor_id {
                            data.planner.position_at(now_ms).x_logical
                        } else {
                            footing.min_x_logical
                                + (footing.max_x_logical - footing.min_x_logical)
                                    * recovery.normalized_x.clamp(0.0, 1.0)
                        };
                        WorldPoint::new(footing.monitor_id.clone(), x, footing.top_y_logical)
                    });
                data.planner.reanchor(now_ms, footing, point);
                plan = Some(m1_plan_presentation(&mut data, now_ms));
            } else if changed_visibility {
                runtime = Some(m1_snapshot(&mut data, now_ms));
            }
        } else if changed_visibility {
            runtime = Some(m1_snapshot(&mut data, now_ms));
        }
        let speech = changed_visibility
            .then(|| react_to_speech(&mut data, now_ms, SpeechStimulus::ContextChanged));
        let visibility =
            (changed_visibility || recovered_position).then(|| window_visibility(&data));
        (plan, runtime, speech, visibility, visibility_milestone)
    };
    if let Some((plan, snapshot)) = plan {
        let _ = (plan, snapshot);
    } else if let Some(snapshot) = runtime {
        let _ = snapshot;
    }
    if let Some(speech) = speech {
        apply_speech_presentation(app, speech);
    }
    if let Some(visibility) = visibility {
        apply_window_visibility_state(app, visibility);
    }
    if let Some(milestone) = visibility_milestone {
        record_runtime_milestone(&state, milestone);
    }
}

fn current_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(1)
}

/// One process-wide monotonic epoch for behavior, speech, and motion. It is
/// intentionally unrelated to calendar time so wall-clock edits cannot replay
/// or prematurely expire authoritative runtime plans.
fn current_ms() -> u64 {
    monotonic_ms()
}

fn unix_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn monotonic_ms() -> u64 {
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ORIGIN
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            activate_from_second_instance(app.clone());
        }))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .setup(|app| {
            let app_data = app.path().app_data_dir()?;
            let store = SettingsStore::new(app_data.clone());
            let loaded = store.load_with_recovery()?;
            let settings_recovery = recovery_kind(loaded.recovery);
            let mut settings = loaded.settings;
            let mut startup_degraded = false;
            let mut autostart_failed = false;
            #[cfg(desktop)]
            {
                if lifecycle::apply_autostart(
                    &mut TauriAutostart { app: app.handle() },
                    settings.autostart_enabled,
                )
                .is_err()
                {
                    startup_degraded = true;
                    autostart_failed = true;
                }
            }
            let required_windows_available = app.get_webview_window(PET_WINDOW).is_some()
                && app.get_webview_window(BUBBLE_WINDOW).is_some();
            let windows_configured = configure_windows(app).is_ok();
            let resource_fallback = lifecycle::startup_resource_status(required_windows_available)
                == ResourceStatus::FallbackAssets;
            if resource_fallback || !windows_configured {
                startup_degraded = true;
            }
            let pet = app
                .get_webview_window(PET_WINDOW)
                .ok_or_else(|| tauri::Error::AssetNotFound(PET_WINDOW.into()))?;
            let requested_monitor = settings
                .legacy_window_position
                .as_ref()
                .and_then(|legacy| legacy.monitor_id.as_deref())
                .or(settings.home_anchor.monitor_id.as_deref());
            let area = selected_monitor(&pet, requested_monitor)?;
            let pet_size_physical = physical_pet_size(settings.scale, &area);
            if let Some(legacy) = settings.legacy_window_position.take() {
                settings.home_anchor = migrate_legacy_window_position(
                    &legacy,
                    HomeGeometry {
                        work_width_physical: area.width,
                        work_height_physical: area.height,
                        pet_size_physical,
                        scale_factor: area.scale_factor,
                    },
                    current_ms(),
                )
                .ok_or_else(|| tauri::Error::AssetNotFound("invalid monitor geometry".into()))?;
            }
            let placement = planner_placement(&settings, area);
            settings.home_anchor.monitor_id = Some(placement.area.id.clone());
            pet.set_size(PhysicalSize::new(
                placement.pet_size_physical,
                placement.pet_size_physical,
            ))?;
            let runtime_core = RuntimeCore::new(placement.anchor.clone());
            let pointer_scale_factor = placement.area.scale_factor.max(0.5);
            let planner = BehaviorPlanner::new(
                PlannerConfig::for_rhythm(settings.rhythm_preset),
                Lcg::new(current_seed()),
                placement.anchor,
                placement.footing,
                current_ms(),
            );
            let liveness = LivenessScheduler::new(Lcg::new(current_seed()));
            let mut speech = SpeechEngine::with_frequency(
                SpeechLcg::from_seed(current_seed()),
                current_ms(),
                settings.speech_frequency,
            );
            speech.begin_visible_session(
                current_ms(),
                tutorial_text(settings.tutorial_step).is_some(),
            );
            let bubble_delivery = BubbleDeliveryCore::new();
            let tutorial_bubble = tutorial_directive(settings.tutorial_step, 1, 1);
            let environment_policy =
                EnvironmentPolicy::new(settings.display_mode, settings.hide_rules.clone());
            let settings_save_failed = store.save(&settings).is_err();
            if settings_save_failed {
                startup_degraded = true;
            }
            app.manage(CoreState {
                store,
                diagnostics: Mutex::new(DiagnosticRuntime {
                    recorder: DiagnosticRecorder::new(1_048_576, 3),
                    sink: FileDiagnosticSink::new(app_data.join("logs").join("yunweishou.jsonl")),
                }),
                diagnostic_degraded: AtomicBool::new(startup_degraded),
                logging_degraded: AtomicBool::new(false),
                settings_transaction: Mutex::new(()),
                window_motion_transaction: Mutex::new(()),
                effects: Arc::new(RuntimeEffectDispatcher::new(256)),
                pointer_session: Mutex::new(PointerSessionCore::new()),
                drag_threshold_physical: native_drag_threshold_physical(),
                pointer_scale_factor_bits: AtomicU64::new(pointer_scale_factor.to_bits()),
                runtime: Mutex::new(RuntimeData {
                    settings,
                    manually_hidden: false,
                    visibility_reason: None,
                    environment_policy,
                    follow_position: FollowPositionState::default(),
                    drag: None,
                    planner,
                    liveness,
                    next_runtime_snapshot_sequence: 1,
                    runtime_core,
                    pointer_scale_factor,
                    speech,
                    bubble_delivery,
                    tutorial_bubble,
                    next_tutorial_bubble_id: 2,
                    next_tutorial_bubble_sequence: 2,
                    next_settings_sequence: 1,
                    settings_recovery,
                    hit_region: None,
                    last_hit_sequence: 0,
                    last_ignore_cursor_events: None,
                    last_presentation_sequence: 0,
                    renderer_epoch: 0,
                    presentation_ready: false,
                    bubble_safe: windows_configured,
                    position_recovery: PositionRecoveryState::Healthy,
                }),
            });
            {
                let state = app.state::<CoreState>();
                record_diagnostic(
                    &state,
                    DiagnosticEvent {
                        timestamp_ms: unix_timestamp_ms(),
                        level: if startup_degraded {
                            DiagnosticLevel::Warn
                        } else {
                            DiagnosticLevel::Info
                        },
                        component: DiagnosticComponent::Startup,
                        operation: DiagnosticOperation::Initialize,
                        outcome: if startup_degraded {
                            DiagnosticOutcome::Degraded
                        } else {
                            DiagnosticOutcome::Succeeded
                        },
                        error_code: startup_degraded.then_some(DiagnosticErrorCode::Unavailable),
                        count: None,
                    },
                );
                if settings_recovery != RecoveryKind::Clean {
                    record_diagnostic(
                        &state,
                        DiagnosticEvent {
                            timestamp_ms: unix_timestamp_ms(),
                            level: DiagnosticLevel::Warn,
                            component: DiagnosticComponent::Settings,
                            operation: DiagnosticOperation::Recover,
                            outcome: DiagnosticOutcome::Recovered,
                            error_code: Some(DiagnosticErrorCode::InvalidData),
                            count: None,
                        },
                    );
                }
                for (failed, component, operation) in [
                    (
                        autostart_failed,
                        DiagnosticComponent::Autostart,
                        DiagnosticOperation::Apply,
                    ),
                    (
                        resource_fallback,
                        DiagnosticComponent::Resource,
                        DiagnosticOperation::Load,
                    ),
                    (
                        settings_save_failed,
                        DiagnosticComponent::Settings,
                        DiagnosticOperation::Save,
                    ),
                ] {
                    if failed {
                        record_diagnostic(
                            &state,
                            DiagnosticEvent {
                                timestamp_ms: unix_timestamp_ms(),
                                level: DiagnosticLevel::Error,
                                component,
                                operation,
                                outcome: DiagnosticOutcome::Degraded,
                                error_code: Some(DiagnosticErrorCode::Unavailable),
                                count: None,
                            },
                        );
                    }
                }
            }
            {
                let state = app.state::<CoreState>();
                {
                    let _window_transaction = state
                        .window_motion_transaction
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let _ = state.effects.discard_pending_motion();
                    let position = {
                        let data = lock_runtime(&state);
                        data.runtime_core.applied_position().clone()
                    };
                    if activate_transparent_renderer(
                        &mut TauriRendererBootstrap {
                            app: app.handle(),
                            ignore_cursor_events: true,
                        },
                        &position,
                    )
                    .is_err()
                    {
                        let mut data = lock_runtime(&state);
                        data.runtime_core.discard_pending_window_operation();
                        data.position_recovery = PositionRecoveryState::NeedsRetry;
                    }
                }
                let (snapshot, tutorial) = {
                    let mut data = lock_runtime(&state);
                    (
                        m1_snapshot(&mut data, current_ms()),
                        tutorial_presentation(&data),
                    )
                };
                let _ = snapshot;
                apply_tutorial_presentation(app.handle(), tutorial.0, tutorial.1);
            }

            let handles = create_menu(app)?;
            let tray_menu = handles.menu.clone();
            app.manage(handles);
            let mut tray = TrayIconBuilder::with_id("yunweishou")
                .menu(&tray_menu)
                .show_menu_on_left_click(true)
                .tooltip("云尾兽");
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            start_runtime(app.handle().clone());
            Ok(())
        })
        .on_menu_event(|app, event| {
            enqueue_menu_action(app.clone(), event.id().as_ref().to_owned())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings_snapshot,
            pointer_session_open,
            pointer_session_observed,
            pointer_session_close,
            in_place_action_observed,
            settings_requested,
            set_pet_visible,
            input_observed,
            local_hit_region_observed,
            presentation_bootstrap,
            renderer_ready,
            bubble_renderer_ready,
            bubble_prepared,
            bubble_presented,
            bubble_elapsed,
            animation_observed,
            show_context_menu,
            quit_app,
        ]);

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::HomeAnchor;

    #[test]
    fn bottom_center_home_anchor_round_trips_on_a_negative_monitor() {
        let area = MonitorArea {
            id: "test".into(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
            scale_factor: 1.0,
        };
        let anchor = HomeAnchor {
            monitor_id: Some(area.id.clone()),
            normalized_anchor_x: 0.64,
            normalized_anchor_y: 0.72,
            ..HomeAnchor::default()
        };
        let geometry = HomeGeometry {
            work_width_physical: area.width,
            work_height_physical: area.height,
            pet_size_physical: 180,
            scale_factor: area.scale_factor,
        };
        let position = home_window_position(area.id.clone(), &anchor, geometry).unwrap();
        let physical_x = area.x + position.x_logical.round() as i32;
        let physical_y = area.y + position.y_logical.round() as i32;
        assert!((normalized_anchor_from_x(&area, 180, physical_x) - 0.64).abs() < 0.001);
        assert!((normalized_anchor_from_y(&area, 180, physical_y) - 0.72).abs() < 0.001);
    }

    #[test]
    fn position_is_clamped_when_pet_is_wider_than_work_area() {
        let area = MonitorArea {
            id: "tiny".into(),
            x: 20,
            y: 30,
            width: 100,
            height: 100,
            scale_factor: 1.0,
        };
        let position = home_window_position(
            area.id.clone(),
            &HomeAnchor {
                normalized_anchor_x: 0.8,
                normalized_anchor_y: 1.0,
                ..HomeAnchor::default()
            },
            HomeGeometry {
                work_width_physical: area.width,
                work_height_physical: area.height,
                pet_size_physical: 260,
                scale_factor: area.scale_factor,
            },
        )
        .unwrap();
        assert_eq!(position.x_logical, 0.0);
        assert_eq!(position.y_logical, 0.0);
    }

    #[test]
    fn settings_reanchor_builds_a_planner_owned_desktop_footing() {
        let settings = PetSettings::default();
        let placement = planner_placement(
            &settings,
            MonitorArea {
                id: "primary".into(),
                x: -1920,
                y: 40,
                width: 1920,
                height: 1040,
                scale_factor: 1.5,
            },
        );
        assert_eq!(placement.anchor.monitor_id, "primary");
        assert_eq!(placement.anchor.y_logical, placement.footing.top_y_logical);
        assert!(placement.footing.contains(&placement.anchor));
    }

    #[test]
    fn fixed_home_keeps_the_dragged_height_and_limits_roaming_to_one_pet_width() {
        let mut settings = PetSettings::default();
        settings.position_mode = PositionMode::Fixed;
        settings.home_anchor.normalized_anchor_x = 0.50;
        settings.home_anchor.normalized_anchor_y = 0.40;
        let placement = planner_placement(
            &settings,
            MonitorArea {
                id: "primary".into(),
                x: 0,
                y: 0,
                width: 2_000,
                height: 1_200,
                scale_factor: 1.0,
            },
        );

        assert!((placement.anchor.y_logical - 300.0).abs() < 0.001);
        assert!(placement.footing.contains(&placement.anchor));
        assert!(
            placement.footing.max_x_logical - placement.footing.min_x_logical
                <= 2.0 * f64::from(settings.scale.logical_pixels()) + f64::EPSILON
        );
    }

    #[test]
    fn drag_uses_the_monitor_under_the_pointer_instead_of_the_old_footing_monitor() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        let case = fixture["pointerSession"]["adversarialCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "cross-monitor-dpi")
            .unwrap();
        let areas = vec![
            MonitorArea {
                id: "primary".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: case["fromScale"].as_f64().unwrap(),
            },
            MonitorArea {
                id: "secondary".into(),
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: case["toScale"].as_f64().unwrap(),
            },
        ];
        let cursor = case["cursor"].as_array().unwrap();

        let target = drag_target_monitor(
            &areas,
            cursor[0].as_f64().unwrap(),
            cursor[1].as_f64().unwrap(),
            "primary",
        )
        .expect("target monitor");

        assert_eq!(target.id, case["expectedMonitorId"].as_str().unwrap());
        let target_size =
            (case["logicalPetSize"].as_f64().unwrap() * target.scale_factor).round() as u32;
        assert_eq!(
            target_size,
            case["targetPhysicalSize"].as_u64().unwrap() as u32
        );
        let target_top_left = case["targetTopLeft"].as_array().unwrap();
        let x = target_top_left[0].as_i64().unwrap() as i32;
        let y = target_top_left[1].as_i64().unwrap() as i32;
        assert!(
            (normalized_anchor_from_x(target, target_size, x)
                - case["expectedAnchor"]["normalizedAnchorX"]
                    .as_f64()
                    .unwrap())
            .abs()
                < 0.000_001
        );
        assert!(
            (normalized_anchor_from_y(target, target_size, y)
                - case["expectedAnchor"]["normalizedAnchorY"]
                    .as_f64()
                    .unwrap())
            .abs()
                < 0.000_001
        );
    }

    #[test]
    fn manual_hide_has_priority_over_fullscreen_restore() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut data = RuntimeData {
            settings: PetSettings::default(),
            manually_hidden: true,
            visibility_reason: None,
            environment_policy: EnvironmentPolicy::default(),
            follow_position: FollowPositionState::default(),
            drag: None,
            planner: BehaviorPlanner::new(
                PlannerConfig::default(),
                Lcg::new(1),
                WorldPoint::new("primary", 100.0, 420.0),
                footing,
                0,
            ),
            liveness: LivenessScheduler::new(Lcg::new(2)),
            next_runtime_snapshot_sequence: 1,
            runtime_core: RuntimeCore::new(WorldPoint::new("primary", 100.0, 420.0)),
            pointer_scale_factor: 1.0,
            speech: SpeechEngine::new(SpeechLcg::from_seed(1), 0),
            bubble_delivery: BubbleDeliveryCore::new(),
            tutorial_bubble: tutorial_directive(0, 1, 1),
            next_tutorial_bubble_id: 2,
            next_tutorial_bubble_sequence: 2,
            next_settings_sequence: 1,
            settings_recovery: RecoveryKind::Clean,
            hit_region: None,
            last_hit_sequence: 0,
            last_ignore_cursor_events: None,
            last_presentation_sequence: 0,
            renderer_epoch: 0,
            presentation_ready: false,
            bubble_safe: true,
            position_recovery: PositionRecoveryState::Healthy,
        };
        assert!(!effective_visible(&data));
        assert!(!window_visible(&data));

        data.manually_hidden = false;
        data.position_recovery = PositionRecoveryState::Healthy;
        data.presentation_ready = false;
        assert!(effective_visible(&data));
        assert!(!window_visible(&data));
        assert!(window_visibility(&data).pet_visible);
        assert!(!window_visibility(&data).bubble_visible);

        data.manually_hidden = false;
        data.position_recovery = PositionRecoveryState::NeedsRetry;
        data.presentation_ready = true;
        assert!(!effective_visible(&data));
        assert!(!window_visible(&data));
    }

    #[test]
    fn v3_snapshot_uses_confirmed_native_position_and_one_presentation_lane() {
        let footing = Footing {
            id: "desktop".into(),
            monitor_id: "primary".into(),
            top_y_logical: 420.0,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        };
        let mut data = RuntimeData {
            settings: PetSettings::default(),
            manually_hidden: false,
            visibility_reason: None,
            environment_policy: EnvironmentPolicy::default(),
            follow_position: FollowPositionState::default(),
            drag: None,
            planner: BehaviorPlanner::new(
                PlannerConfig::default(),
                Lcg::new(1),
                WorldPoint::new("primary", 200.0, 420.0),
                footing,
                0,
            ),
            liveness: LivenessScheduler::new(Lcg::new(2)),
            next_runtime_snapshot_sequence: 1,
            runtime_core: RuntimeCore::new(WorldPoint::new("primary", 100.0, 420.0)),
            pointer_scale_factor: 1.0,
            speech: SpeechEngine::new(SpeechLcg::from_seed(1), 0),
            bubble_delivery: BubbleDeliveryCore::new(),
            tutorial_bubble: tutorial_directive(0, 1, 1),
            next_tutorial_bubble_id: 2,
            next_tutorial_bubble_sequence: 2,
            next_settings_sequence: 1,
            settings_recovery: RecoveryKind::Clean,
            hit_region: None,
            last_hit_sequence: 0,
            last_ignore_cursor_events: None,
            last_presentation_sequence: 0,
            renderer_epoch: 0,
            presentation_ready: false,
            bubble_safe: false,
            position_recovery: PositionRecoveryState::Healthy,
        };
        data.liveness
            .sync_visibility(true, 0, model::RhythmPreset::Default);

        let snapshot = authoritative_runtime_snapshot_v3(&mut data, None, 0, 0);

        assert_eq!(snapshot.applied_position.x_logical, 100.0);
        assert!(snapshot.validate().is_ok());
        assert!(snapshot.sequence > 0);
    }

    #[test]
    fn production_presentation_has_no_legacy_behavior_position_or_action_events() {
        let source = include_str!("lib.rs");
        for forbidden in [
            ["pet://motion", "-plan"].concat(),
            ["pet://runtime", "-snapshot"].concat(),
            ["runtime://in-place-action", "-runtime"].concat(),
            ["pet://bubble", "-directive"].concat(),
            ["tutorial://", "directive"].concat(),
            ["get_tutorial_bubble", "_directive"].concat(),
            ["get_active_bubble", "_directive"].concat(),
            ["bubble_", "observed"].concat(),
        ] {
            assert!(
                !source.contains(&forbidden),
                "legacy presentation event: {forbidden}"
            );
        }
    }

    #[test]
    fn position_recovery_only_clears_after_confirmed_native_recovery() {
        let mut recovery = PositionRecoveryState::NeedsRetry;
        assert!(recovery.needs_retry());

        recovery.confirm_native_recovery();

        assert_eq!(recovery, PositionRecoveryState::Healthy);
        assert!(!recovery.needs_retry());
    }

    #[test]
    fn recovery_rebuilds_follow_footing_from_current_monitor_geometry() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m4-productization.json"
        ))
        .unwrap();
        let case = fixture["positionSemanticsCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "same-monitor-new-geometry-clamps-follow-position")
            .unwrap();
        let mut settings = PetSettings::default();
        settings.position_mode = PositionMode::FollowFooting;
        let area = MonitorArea {
            id: case["monitorId"].as_str().unwrap().to_owned(),
            x: 0,
            y: 0,
            width: case["workWidthPhysical"].as_u64().unwrap() as u32,
            height: case["workHeightPhysical"].as_u64().unwrap() as u32,
            scale_factor: case["scaleFactor"].as_f64().unwrap(),
        };
        let requested = WorldPoint::new(
            area.id.clone(),
            case["requested"]["xLogical"].as_f64().unwrap(),
            case["requested"]["yLogical"].as_f64().unwrap(),
        );

        let (placement, footing) = safe_recovery_placement(&settings, area, &requested);

        assert_eq!(
            placement.pet_size_physical,
            case["petSizePhysical"].as_u64().unwrap() as u32
        );
        assert!(
            (placement.position.x_logical - case["expected"]["xLogical"].as_f64().unwrap()).abs()
                < 0.000_001
        );
        assert!(
            (placement.position.y_logical - case["expected"]["yLogical"].as_f64().unwrap()).abs()
                < 0.000_001
        );
        assert!(footing.contains(&placement.position));
        assert!(!case["persist"].as_bool().unwrap());
    }

    #[test]
    fn fixed_recovery_ignores_stale_runtime_position_and_rebuilds_from_home() {
        let mut settings = PetSettings::default();
        settings.position_mode = PositionMode::Fixed;
        settings.home_anchor.monitor_id = Some("primary".into());
        settings.home_anchor.normalized_anchor_x = 0.25;
        settings.home_anchor.normalized_anchor_y = 0.75;
        let area = MonitorArea {
            id: "primary".into(),
            x: -1280,
            y: 0,
            width: 1280,
            height: 720,
            scale_factor: 1.5,
        };
        let stale = WorldPoint::new("primary", 5_000.0, 5_000.0);

        let (placement, footing) = safe_recovery_placement(&settings, area, &stale);

        assert_ne!(placement.position, stale);
        assert!(footing.contains(&placement.position));
        assert_eq!(placement.pet_size_physical, 270);
    }

    #[test]
    fn environment_recovery_has_no_settings_persistence_path() {
        let source = include_str!("lib.rs");
        let body = source
            .split("fn update_windows_environment(app: &AppHandle) {")
            .nth(1)
            .expect("environment updater")
            .split("fn current_seed()")
            .next()
            .expect("environment updater body");
        assert!(!body.contains("save_settings"));
        assert!(!body.contains("settings_to_save"));
        assert!(!body.contains("home_anchor.monitor_id ="));
    }

    #[test]
    fn drag_updates_are_only_called_while_the_nonblocking_policy_lease_is_held() {
        let source = include_str!("lib.rs");
        assert!(source.contains("fn drag_pet_locked("));
        assert!(source.contains("fn end_drag_locked("));
        let native = source
            .split("fn update_native_pointer_drag(app: &AppHandle) {")
            .nth(1)
            .unwrap()
            .split("fn emit_pointer_session_ended")
            .next()
            .unwrap();
        assert!(native.contains("settings_transaction.try_lock()"));
        assert!(native.contains("drag_pet_locked(app, &state)"));
        assert!(native.contains("end_drag_locked(app, &state, cancelled)"));
        assert!(!source.contains("#[tauri::command]\nfn begin_drag"));
        assert!(!source.contains("#[tauri::command]\nfn drag_pet"));
        assert!(!source.contains("#[tauri::command]\nfn end_drag"));
    }

    #[test]
    fn pointer_session_open_and_drag_start_share_the_settings_fence() {
        let source = include_str!("lib.rs");
        for signature in ["fn pointer_session_open(", "fn pointer_session_observed("] {
            let body = source
                .split(signature)
                .nth(1)
                .expect("pointer command")
                .split("#[tauri::command]")
                .next()
                .expect("pointer command body");
            assert!(body.contains("settings_transaction") && body.contains(".try_lock()"));
        }
    }

    #[test]
    fn native_drag_start_failures_emit_a_correlated_runtime_outcome() {
        let source = include_str!("lib.rs");
        let body = source
            .split("fn pointer_session_observed(")
            .nth(1)
            .expect("pointer observation command")
            .split("#[tauri::command]")
            .next()
            .expect("pointer observation command body");
        assert!(body.contains("record_runtime_outcome"));
        assert!(body.contains("RuntimeResultCode::PortFailed"));
        assert!(body.contains("session_id: observation.session_id"));
    }

    #[test]
    fn ui_reachable_settings_command_offloads_before_waiting_for_transaction_serialization() {
        let source = include_str!("lib.rs");
        let command = source
            .split("async fn settings_requested(")
            .nth(1)
            .expect("async settings command")
            .split("fn decode_settings_request")
            .next()
            .expect("settings command body");
        assert!(command.contains("tauri::async_runtime::spawn_blocking"));
        assert!(!command.contains("settings_transaction"));
    }

    #[test]
    fn every_ui_command_that_can_reach_a_blocking_window_transaction_is_offloaded() {
        let source = include_str!("lib.rs");
        for signature in [
            "async fn settings_requested(",
            "async fn set_pet_visible(",
            "async fn pointer_session_close(",
        ] {
            let body = source
                .split(signature)
                .nth(1)
                .unwrap_or_else(|| panic!("missing async command {signature}"))
                .split("\n}")
                .next()
                .expect("command body");
            assert!(
                body.contains("tauri::async_runtime::spawn_blocking"),
                "{signature} must leave the UI command executor before blocking"
            );
        }
    }

    #[test]
    fn rollback_receipt_is_published_as_a_new_authoritative_presentation() {
        let source = include_str!("lib.rs");
        let failure = source
            .split("Err(transaction_error) => {")
            .nth(1)
            .expect("settings failure path")
            .split("let now_ms = current_ms();")
            .next()
            .expect("settings failure body");
        assert!(failure.contains("m1_plan_presentation"));
        assert!(failure.contains("drop(_transaction)"));
        assert!(failure.contains("Some(window_visibility(&data))"));
        assert!(failure.contains("apply_window_visibility_state"));
        assert!(source.contains("app.emit(\"runtime://snapshot-v3\""));
    }

    #[test]
    fn successful_settings_receipt_reapplies_visibility_after_position_recovery() {
        let source = include_str!("lib.rs");
        let success = source
            .split("let now_ms = current_ms();\n    let next = commit.settings;")
            .nth(1)
            .expect("settings success path")
            .split("#[tauri::command]\nasync fn set_pet_visible")
            .next()
            .expect("settings success body");
        assert!(success.contains("data.position_recovery = PositionRecoveryState::Healthy"));
        assert!(success.contains("window_visibility(&data)"));
        assert!(success.contains("apply_window_visibility_state(&app, visibility)"));
    }

    #[test]
    fn terminal_window_transactions_wait_instead_of_treating_busy_as_native_failure() {
        let source = include_str!("lib.rs");
        let settings_port = source
            .split("impl SettingsTransactionPort for TauriSettingsPort<'_> {")
            .nth(1)
            .expect("settings window port")
            .split("fn settings_error")
            .next()
            .expect("settings port body");
        assert!(settings_port.contains("window_motion_transaction\n            .lock()"));
        assert!(!settings_port.contains("window_motion_transaction\n            .try_lock()"));

        let drop_port = source
            .split("impl<R: Runtime> DropTransactionPort for TauriDropTransactionPort<'_, R> {")
            .nth(1)
            .expect("drop window port")
            .split("fn end_drag_locked")
            .next()
            .expect("drop port body");
        assert_eq!(drop_port.matches("window_motion_transaction").count(), 2);
        assert!(!drop_port.contains("window_motion_transaction\n            .try_lock()"));
    }

    #[test]
    fn runtime_tick_holds_policy_fence_until_motion_is_submitted() {
        let source = include_str!("lib.rs");
        let body = source
            .split("fn start_runtime(app: AppHandle) {")
            .nth(1)
            .expect("runtime loop")
            .split("fn update_native_pointer_drag")
            .next()
            .expect("runtime loop body");
        let lock = body.find("let Ok(_interaction_policy_fence)").unwrap();
        let submit = body.find("state.effects.submit_motion(effect)").unwrap();
        let release = body.find("drop(_interaction_policy_fence)").unwrap();
        assert!(lock < submit && submit < release);
        assert!(!body[lock..release].contains("refresh_native_hit_test(&app)"));
    }

    #[test]
    fn environment_recovery_reapplies_visibility_after_native_position_returns() {
        let source = include_str!("lib.rs");
        let body = source
            .split("fn update_windows_environment(app: &AppHandle) {")
            .nth(1)
            .expect("environment updater")
            .split("fn current_seed()")
            .next()
            .expect("environment updater body");
        assert!(body.contains("changed_visibility || recovered_position"));
    }

    #[test]
    fn renderer_ready_requires_a_real_non_transparent_canvas() {
        let valid = RendererReadyObservation {
            protocol_version: PROTOCOL_VERSION,
            renderer_epoch: 1,
            sequence: 1,
            width: 300,
            height: 300,
            opaque_pixel_count: 800,
        };
        assert!(valid.validate().is_ok());
        assert_eq!(classify_renderer_ready(&valid, 1, 0), Ok(()));
        assert_eq!(
            classify_renderer_ready(
                &RendererReadyObservation {
                    opaque_pixel_count: 0,
                    ..valid
                },
                1,
                0
            ),
            Err(RendererReadyRejection::EmptyFrame)
        );
        assert_eq!(
            classify_renderer_ready(&valid, 2, 0),
            Err(RendererReadyRejection::EpochMismatch)
        );
        assert_eq!(
            classify_renderer_ready(&valid, 1, 1),
            Err(RendererReadyRejection::StaleSequence)
        );
        assert!(RendererReadyObservation {
            width: 1,
            height: 1,
            opaque_pixel_count: 1,
            ..valid
        }
        .validate()
        .is_err());
        assert!(RendererReadyObservation {
            opaque_pixel_count: 0,
            ..valid
        }
        .validate()
        .is_err());
        assert!(RendererReadyObservation {
            renderer_epoch: 0,
            ..valid
        }
        .validate()
        .is_err());
    }

    #[test]
    fn cancelled_drag_does_not_advance_the_tutorial() {
        assert!(should_advance_drag_tutorial(1, false));
        assert!(!should_advance_drag_tutorial(1, true));
        assert!(!should_advance_drag_tutorial(0, false));
        let origin = WorldPoint::new("primary", 10.0, 20.0);
        let current = WorldPoint::new("primary", 90.0, 20.0);
        assert_eq!(
            terminal_drag_position(true, &origin, current.clone()),
            origin
        );
        assert_eq!(
            terminal_drag_position(false, &origin, current.clone()),
            current
        );
    }

    #[test]
    fn hit_test_decision_is_computed_from_a_lock_free_snapshot() {
        let request = NativeHitTestRequest {
            generation: 0,
            dragging: false,
            mode: PolicyHitTestMode::Smart,
            facts: None,
            last_applied: None,
            window_x: 100,
            window_y: 200,
            window_width: 180,
            window_height: 180,
            cursor_x: 120.0,
            cursor_y: 220.0,
        };
        assert_eq!(next_native_hit_test_command(&request), Some(false));
        assert_eq!(
            next_native_hit_test_command(&NativeHitTestRequest {
                mode: PolicyHitTestMode::ClickThrough,
                last_applied: Some(true),
                ..request.clone()
            }),
            None
        );
        assert_eq!(
            next_native_hit_test_command(&NativeHitTestRequest {
                dragging: true,
                mode: PolicyHitTestMode::ClickThrough,
                last_applied: Some(true),
                ..request
            }),
            Some(false)
        );
    }

    #[test]
    fn m4_tray_and_settings_page_share_the_scale_patch_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m4-productization.json"
        ))
        .expect("M4 fixture parses");
        let tray =
            tray_settings_patch("scale-large", &PetSettings::default()).expect("tray scale patch");
        let shared: SettingsPatch =
            serde_json::from_value(fixture["patchCases"][0]["patch"].clone())
                .expect("shared patch parses");
        assert_eq!(tray, shared);
    }

    #[test]
    fn m4_invalid_tauri_patch_still_maps_to_an_explicit_request_id() {
        let invalid = serde_json::json!({
            "protocolVersion": 2,
            "requestId": "settings-9",
            "patch": { "scale": "enormous" }
        });
        assert_eq!(decode_settings_request(invalid), Err("settings-9".into()));
        assert_eq!(
            decode_settings_request(serde_json::json!({"requestId": "C:/secret"})),
            Err("invalid-request".into())
        );
    }

    #[test]
    fn m3_activity_state_is_derived_from_m1_and_m2_authority() {
        assert_eq!(
            derive_activity_state(model::BehaviorState::Idle, true, None),
            ActivityState::Hidden
        );
        for reason in [
            VisibilityReason::Fullscreen,
            VisibilityReason::SpecifiedApp,
            VisibilityReason::DesktopOnlyForeground,
            VisibilityReason::MonitorUnavailable,
        ] {
            assert_eq!(
                derive_activity_state(model::BehaviorState::Idle, false, Some(reason)),
                ActivityState::EnvironmentSuppressed
            );
        }
        assert_eq!(
            derive_activity_state(model::BehaviorState::Landing, false, None),
            ActivityState::Moving
        );
        assert_eq!(
            derive_activity_state(model::BehaviorState::Jumping, false, None),
            ActivityState::Jumping
        );
    }

    #[test]
    fn m3_shared_suppression_fixture_never_produces_a_bubble() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m3-personality-interaction.json"
        ))
        .expect("M3 fixture parses");
        for case in fixture["suppressedCases"]
            .as_array()
            .expect("suppressed cases")
        {
            let manually_hidden = case["manuallyHidden"].as_bool().expect("hidden flag");
            let visibility_reason = if case["visibilityReason"].is_null() {
                None
            } else {
                Some(
                    serde_json::from_value(case["visibilityReason"].clone())
                        .expect("visibility reason"),
                )
            };
            let activity = derive_activity_state(
                model::BehaviorState::Idle,
                manually_hidden,
                visibility_reason,
            );
            let mut engine = SpeechEngine::new(SpeechLcg::from_seed(1), 0);
            assert_eq!(
                engine.react(
                    1_000,
                    SpeechContext::available(activity),
                    SpeechStimulus::SingleClick,
                ),
                SpeechEffect::None,
                "{} must suppress speech",
                case["name"]
            );
        }
    }
}
