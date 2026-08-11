mod behavior;
mod diagnostics;
mod environment;
mod lifecycle;
mod model;
mod platform;
mod product_settings;
mod settings;
mod speech;
mod window_policy;

use behavior::{BehaviorPlanner, Lcg, PlannerConfig};
use diagnostics::{
    DiagnosticComponent, DiagnosticErrorCode, DiagnosticEvent, DiagnosticLevel,
    DiagnosticOperation, DiagnosticOutcome, DiagnosticRecorder, FileDiagnosticSink, RecordOutcome,
};
use environment::{EnvironmentPolicy, EnvironmentPort, RecoveryPosition, VisibilityReason};
use lifecycle::{ActivationStatus, AutostartPort, InstanceWindowPort, ResourceStatus};
use model::{
    AnimationObservation, BubbleDirective, BubbleExpiredObservation, Footing, FootingSource,
    HitTestMode as SettingsHitTestMode, InputObservation, PetScale, PetSettings, PositionMode,
    RendererReadyObservation, RuntimeSnapshot, SettingsPatch, TutorialBubbleDirective,
    VisibilityPayload, WorldPoint, PROTOCOL_VERSION,
};
use product_settings::{
    DiagnosticStatus, RecoveryKind, RecoveryStatus, SettingsError, SettingsFailure,
    SettingsRequest, SettingsSnapshot, SettingsTransactionPort,
};
use settings::{SettingsRecovery, SettingsStore};
use speech::{ActivityState, SpeechContext, SpeechEffect, SpeechEngine, SpeechLcg, SpeechStimulus};
use std::{
    sync::Mutex,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuBuilder},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};
use window_policy::{
    decide_hit_test, resolve_bubble_placement, resolve_safe_placement, HitRegionFacts,
    HitTestCommand, HitTestMode as PolicyHitTestMode, MonitorWorkArea, SavedWindowPosition,
    WindowSize,
};

#[cfg(desktop)]
use tauri_plugin_autostart::ManagerExt;

const PET_WINDOW: &str = "pet";
const BUBBLE_WINDOW: &str = "bubble";
const SETTINGS_WINDOW: &str = "settings";
const BUBBLE_WIDTH: u32 = 260;
const BUBBLE_HEIGHT: u32 = 96;

struct CoreState {
    store: SettingsStore,
    diagnostics: Mutex<DiagnosticRuntime>,
    settings_transaction: Mutex<()>,
    runtime: Mutex<RuntimeData>,
}

struct DiagnosticRuntime {
    recorder: DiagnosticRecorder,
    sink: FileDiagnosticSink,
    degraded: bool,
    logging_degraded: bool,
}

struct RuntimeData {
    settings: PetSettings,
    manually_hidden: bool,
    visibility_reason: Option<VisibilityReason>,
    environment_policy: EnvironmentPolicy,
    drag: Option<DragState>,
    planner: BehaviorPlanner<Lcg>,
    speech: SpeechEngine<SpeechLcg>,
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
}

#[derive(Clone, Copy)]
struct DragState {
    offset_x: f64,
    offset_y: f64,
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
    !data.manually_hidden && data.visibility_reason.is_none()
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
    let pet_visible = window_visible(data);
    WindowVisibility {
        pet_visible,
        bubble_visible: pet_visible
            && data.bubble_safe
            && (data.tutorial_bubble.visible || data.speech.has_active()),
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

fn emit_visibility<R: Runtime>(app: &AppHandle<R>, data: &RuntimeData) {
    let payload = visibility_payload(data);
    let _ = app.emit("pet://visibility", payload);
}

fn apply_window_visibility<R: Runtime>(app: &AppHandle<R>, data: &RuntimeData) {
    apply_window_visibility_state(app, window_visibility(data));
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
    state
        .store
        .save(settings)
        .map_err(|error| error.to_string())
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
    let diagnostic = state
        .diagnostics
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snapshot = SettingsSnapshot {
        protocol_version: PROTOCOL_VERSION,
        sequence: data.next_settings_sequence,
        settings: data.settings.clone(),
        recovery_status: RecoveryStatus {
            kind: data.settings_recovery,
            message: None,
        },
        diagnostic_status: DiagnosticStatus {
            logging_available: !diagnostic.logging_degraded,
            degraded: diagnostic.degraded,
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

fn emit_settings<R: Runtime>(app: &AppHandle<R>, state: &CoreState, data: &mut RuntimeData) {
    let _ = app.emit("pet://settings", settings_snapshot(state, data));
}

fn record_diagnostic(state: &CoreState, event: DiagnosticEvent) {
    let mut diagnostic = state
        .diagnostics
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let recorder = diagnostic.recorder;
    if matches!(
        recorder.record(&mut diagnostic.sink, &event),
        RecordOutcome::Degraded(_) | RecordOutcome::DroppedOversized
    ) {
        diagnostic.degraded = true;
        diagnostic.logging_degraded = true;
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

fn emit_tutorial_bubble<R: Runtime>(app: &AppHandle<R>, data: &RuntimeData) {
    debug_assert!(data.tutorial_bubble.validate().is_ok());
    let _ = app.emit(
        "pet://tutorial-bubble-directive",
        data.tutorial_bubble.clone(),
    );
    if let Some(window) = app.get_webview_window(BUBBLE_WINDOW) {
        if data.bubble_safe && effective_visible(data) && data.tutorial_bubble.visible {
            let _ = window.show();
        } else {
            let _ = window.hide();
        }
    }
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

fn react_to_speech<R: Runtime>(
    app: &AppHandle<R>,
    data: &mut RuntimeData,
    now_ms: u64,
    stimulus: SpeechStimulus,
) {
    let context = speech_context(data);
    let effect = data.speech.react(now_ms, context, stimulus);
    match effect {
        SpeechEffect::None => {}
        SpeechEffect::Show(directive) => {
            debug_assert!(directive.validate().is_ok());
            let _ = app.emit("pet://bubble-directive", directive);
            if data.bubble_safe && effective_visible(data) && !data.tutorial_bubble.visible {
                if let Some(bubble) = app.get_webview_window(BUBBLE_WINDOW) {
                    let _ = bubble.show();
                }
            }
        }
        SpeechEffect::Hide { .. } => {
            if data.bubble_safe && !data.tutorial_bubble.visible {
                if let Some(bubble) = app.get_webview_window(BUBBLE_WINDOW) {
                    let _ = bubble.hide();
                }
            }
        }
    }
}

fn advance_tutorial_if_expected<R: Runtime>(
    app: &AppHandle<R>,
    state: &CoreState,
    data: &mut RuntimeData,
    expected_step: u8,
    next_step: u8,
) -> Result<(), String> {
    if data.settings.tutorial_step != expected_step {
        return Ok(());
    }
    data.settings.tutorial_step = next_step;
    replace_tutorial_directive(data);
    save_settings(state, &data.settings)?;
    emit_settings(app, state, data);
    emit_tutorial_bubble(app, data);
    Ok(())
}

fn emit_m1_snapshot<R: Runtime>(app: &AppHandle<R>, data: &mut RuntimeData, now_ms: u64) {
    let mut snapshot = data.planner.runtime_snapshot(now_ms);
    snapshot.display_mode = data.environment_policy.display_mode;
    snapshot.manually_hidden = data.manually_hidden;
    snapshot.visibility_reason = data.visibility_reason;
    debug_assert!(snapshot.validate().is_ok());
    let _ = app.emit("pet://runtime-snapshot", snapshot);
}

fn emit_m1_plan<R: Runtime>(app: &AppHandle<R>, data: &mut RuntimeData, now_ms: u64) {
    let _ = app.emit("pet://motion-plan", data.planner.active_plan().clone());
    emit_m1_snapshot(app, data, now_ms);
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

fn x_from_normalized(area: &MonitorArea, pet_width: u32, normalized_x: f64) -> i32 {
    let travel = area.width.saturating_sub(pet_width);
    area.x + (f64::from(travel) * normalized_x.clamp(0.0, 1.0)).round() as i32
}

fn normalized_from_x(area: &MonitorArea, pet_width: u32, x: i32) -> f64 {
    let travel = area.width.saturating_sub(pet_width);
    if travel == 0 {
        0.0
    } else {
        (f64::from(x - area.x) / f64::from(travel)).clamp(0.0, 1.0)
    }
}

fn normalized_from_y(area: &MonitorArea, pet_height: u32, y: i32) -> f64 {
    let travel = area.height.saturating_sub(pet_height);
    if travel == 0 {
        0.0
    } else {
        (f64::from(y - area.y) / f64::from(travel)).clamp(0.0, 1.0)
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

fn place_bubble<R: Runtime>(app: &AppHandle<R>, pet_x: i32, pet_y: i32, area: &MonitorArea) {
    let (Some(pet), Some(bubble)) = (
        app.get_webview_window(PET_WINDOW),
        app.get_webview_window(BUBBLE_WINDOW),
    ) else {
        return;
    };
    let scale = area.scale_factor;
    let width = (f64::from(BUBBLE_WIDTH) * scale).round().max(1.0) as u32;
    let height = (f64::from(BUBBLE_HEIGHT) * scale).round().max(1.0) as u32;
    let Ok(pet_size) = pet.outer_size() else {
        return;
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
    let _ = bubble.set_size(PhysicalSize::new(width, height));
    let _ = bubble.set_position(PhysicalPosition::new(
        placement.x_physical,
        placement.y_physical,
    ));
}

fn planner_placement(settings: &PetSettings, area: MonitorArea) -> PlannerPlacement {
    let pet_size_physical = physical_pet_size(settings.scale, &area);
    let safe = resolve_safe_placement(
        &[MonitorWorkArea::new(
            area.id.clone(),
            area.x,
            area.y,
            area.width,
            area.height,
            true,
        )],
        &SavedWindowPosition {
            monitor_id: Some(area.id.clone()),
            normalized_x: settings.safe_position.normalized_x,
            normalized_y: settings.safe_position.normalized_y,
        },
        WindowSize::new(pet_size_physical, pet_size_physical),
    );
    let anchor = m1_world_point(&area, pet_size_physical, safe.x_physical, safe.y_physical);
    let desktop = m1_footing(&area, pet_size_physical);
    let footing = if settings.position_mode == PositionMode::Fixed {
        let half_width = f64::from(settings.scale.logical_pixels()) / 2.0;
        Footing {
            id: format!("{}:user-home-track", area.id),
            monitor_id: area.id.clone(),
            top_y_logical: anchor.y_logical,
            min_x_logical: (anchor.x_logical - half_width).max(desktop.min_x_logical),
            max_x_logical: (anchor.x_logical + half_width).min(desktop.max_x_logical),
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

fn sync_menu<R: Runtime>(app: &AppHandle<R>, data: &RuntimeData) {
    sync_menu_settings(app, data.manually_hidden, &data.settings);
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
    store: &'a SettingsStore,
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
    fn set_autostart(&mut self, enabled: bool) -> Result<(), ()> {
        lifecycle::apply_autostart(&mut TauriAutostart { app: self.app }, enabled).map_err(|_| ())
    }

    fn save(&mut self, settings: &PetSettings) -> Result<(), ()> {
        self.store.save(settings).map_err(|_| ())
    }

    fn apply_window_policy(&mut self, settings: &PetSettings) -> Result<(), ()> {
        let pet = self.app.get_webview_window(PET_WINDOW).ok_or(())?;
        let area =
            selected_monitor(&pet, settings.safe_position.monitor_id.as_deref()).map_err(|_| ())?;
        let size = physical_pet_size(settings.scale, &area);
        pet.set_size(PhysicalSize::new(size, size))
            .map_err(|_| ())?;
        pet.set_ignore_cursor_events(settings.hit_test_mode == SettingsHitTestMode::ClickThrough)
            .map_err(|_| ())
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
fn settings_requested(
    app: AppHandle,
    state: State<'_, CoreState>,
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
    apply_settings_request(app, state, request)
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
    let mut patch = request.patch;
    let current = { lock_runtime(&state).settings.clone() };
    let pet = match app.get_webview_window(PET_WINDOW) {
        Some(pet) => pet,
        None => {
            let error = settings_error(request_id, SettingsFailure::WindowPolicyFailed, false);
            let _ = app.emit("pet://settings-error", error.clone());
            return Err(error);
        }
    };
    let requested_monitor = match patch.monitor_id.as_ref() {
        Some(Some(id)) => Some(id.as_str()),
        Some(None) => None,
        None => current.safe_position.monitor_id.as_deref(),
    };
    let area = match selected_monitor(&pet, requested_monitor) {
        Ok(area) => area,
        Err(_) => {
            let error = settings_error(request_id, SettingsFailure::WindowPolicyFailed, false);
            let _ = app.emit("pet://settings-error", error.clone());
            return Err(error);
        }
    };
    if requested_monitor != Some(area.id.as_str()) || patch.monitor_id.is_some() {
        patch.monitor_id = Some(Some(area.id.clone()));
    }
    let mut port = TauriSettingsPort {
        app: &app,
        store: &state.store,
    };
    let next = match product_settings::transact_settings(&mut port, &current, patch) {
        Ok(next) => next,
        Err(transaction_error) => {
            let failure = transaction_error.failure;
            if failure == SettingsFailure::WriteFailed {
                lock_runtime(&state).settings_recovery = RecoveryKind::WriteFailed;
            }
            record_diagnostic(
                &state,
                DiagnosticEvent {
                    timestamp_ms: current_ms(),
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
            let error = settings_error(request_id, failure, transaction_error.fallback_applied);
            let _ = app.emit("pet://settings-error", error.clone());
            return Err(error);
        }
    };

    let now_ms = current_ms();
    let placement = planner_placement(&next, area);
    let (point, plan, runtime, snapshot, manually_hidden, menu_settings) = {
        let mut data = lock_runtime(&state);
        data.settings = next.clone();
        data.settings.safe_position.monitor_id = Some(placement.area.id.clone());
        data.settings_recovery = RecoveryKind::Clean;
        data.environment_policy =
            EnvironmentPolicy::new(data.settings.display_mode, data.settings.hide_rules.clone());
        let speech_frequency = data.settings.speech_frequency;
        let rhythm_preset = data.settings.rhythm_preset;
        data.speech.set_frequency(speech_frequency, now_ms);
        let _ = data.planner.set_rhythm(rhythm_preset, now_ms);
        data.planner
            .reanchor(now_ms, placement.footing, placement.anchor);
        let point = data.planner.position_at(now_ms);
        let plan = data.planner.active_plan().clone();
        let runtime = runtime_snapshot(&mut data, now_ms);
        let snapshot = settings_snapshot(&state, &mut data);
        (
            point,
            plan,
            runtime,
            snapshot,
            data.manually_hidden,
            data.settings.clone(),
        )
    };
    apply_m1_position(&app, &point);
    let _ = app.emit("pet://motion-plan", plan);
    let _ = app.emit("pet://runtime-snapshot", runtime);
    sync_menu_settings(&app, manually_hidden, &menu_settings);
    let _ = app.emit("pet://settings", snapshot.clone());
    update_windows_environment(&app);
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: now_ms,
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
fn get_runtime_snapshot(state: State<'_, CoreState>) -> RuntimeSnapshot {
    let mut data = lock_runtime(&state);
    runtime_snapshot(&mut data, current_ms())
}

#[tauri::command]
fn get_tutorial_bubble_directive(state: State<'_, CoreState>) -> TutorialBubbleDirective {
    lock_runtime(&state).tutorial_bubble.clone()
}

#[tauri::command]
fn get_active_bubble_directive(state: State<'_, CoreState>) -> Option<BubbleDirective> {
    lock_runtime(&state).speech.current(current_ms()).cloned()
}

#[tauri::command]
fn bubble_observed(
    app: AppHandle,
    state: State<'_, CoreState>,
    observation: BubbleExpiredObservation,
) -> Result<(), String> {
    observation.validate().map_err(str::to_owned)?;
    let mut data = lock_runtime(&state);
    react_to_speech(
        &app,
        &mut data,
        current_ms(),
        SpeechStimulus::BubbleExpired {
            sequence: observation.sequence,
            id: observation.id,
        },
    );
    if !data.tutorial_bubble.visible && !data.speech.has_active() {
        if let Some(bubble) = app.get_webview_window(BUBBLE_WINDOW) {
            let _ = bubble.hide();
        }
    }
    Ok(())
}

#[tauri::command]
fn set_pet_visible(
    app: AppHandle,
    state: State<'_, CoreState>,
    visible: bool,
) -> Result<VisibilityPayload, String> {
    let mut data = lock_runtime(&state);
    data.manually_hidden = !visible;
    react_to_speech(
        &app,
        &mut data,
        current_ms(),
        SpeechStimulus::ContextChanged,
    );
    apply_window_visibility(&app, &data);
    emit_m1_snapshot(&app, &mut data, current_ms());
    sync_menu(&app, &data);
    Ok(visibility_payload(&data))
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

#[tauri::command]
fn begin_drag(
    app: AppHandle,
    state: State<'_, CoreState>,
    pointer_x: f64,
    pointer_y: f64,
) -> Result<(), String> {
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    let position = pet.outer_position().map_err(|error| error.to_string())?;
    let cursor = pet
        .cursor_position()
        .unwrap_or_else(|_| PhysicalPosition::new(pointer_x, pointer_y));
    // Pointer capture is already active in the webview. Keep the native small
    // window interactive before Rust publishes the drag visual plan.
    pet.set_ignore_cursor_events(false)
        .map_err(|error| error.to_string())?;
    let mut data = lock_runtime(&state);
    data.drag = Some(DragState {
        offset_x: cursor.x - f64::from(position.x),
        offset_y: cursor.y - f64::from(position.y),
    });
    data.last_ignore_cursor_events = Some(false);
    let now_ms = current_ms();
    data.planner.begin_drag(now_ms);
    emit_m1_plan(&app, &mut data, now_ms);
    Ok(())
}

#[tauri::command]
fn drag_pet(
    app: AppHandle,
    state: State<'_, CoreState>,
    pointer_x: f64,
    pointer_y: f64,
) -> Result<(), String> {
    let (drag, fallback_monitor_id) = {
        let data = lock_runtime(&state);
        (
            data.drag.ok_or_else(|| "尚未开始拖动".to_string())?,
            data.planner.footing().monitor_id.clone(),
        )
    };
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    let cursor = pet
        .cursor_position()
        .unwrap_or_else(|_| PhysicalPosition::new(pointer_x, pointer_y));
    let x = (cursor.x - drag.offset_x).round() as i32;
    let y = (cursor.y - drag.offset_y).round() as i32;
    let size = pet.outer_size().map_err(|error| error.to_string())?;
    let areas = monitor_areas(&pet)?;
    let area = drag_target_monitor(&areas, cursor.x, cursor.y, &fallback_monitor_id)
        .ok_or_else(|| "没有检测到可用显示器".to_string())?;
    let point = m1_world_point(area, size.width, x, y);
    let now_ms = current_ms();
    {
        let mut data = lock_runtime(&state);
        data.planner.drag_to(now_ms, point.clone());
    }
    // Tauri window operations synchronously marshal to the Windows UI event
    // loop. RuntimeData must never be held while they run.
    apply_m1_position(&app, &point);
    let mut data = lock_runtime(&state);
    emit_m1_plan(&app, &mut data, now_ms);
    Ok(())
}

#[tauri::command]
fn end_drag(
    app: AppHandle,
    state: State<'_, CoreState>,
    pointer_x: f64,
    pointer_y: f64,
    cancelled: bool,
) -> Result<PetSettings, String> {
    let terminal_move = drag_pet(app.clone(), state.clone(), pointer_x, pointer_y);
    // A completed drop only becomes the durable home after the terminal move
    // has actually been accepted by the Rust planner/window path.
    terminal_drag_move_result(cancelled, terminal_move)?;
    let pet = app
        .get_webview_window(PET_WINDOW)
        .ok_or_else(|| "pet 窗口不存在".to_string())?;
    let pet_size = pet.outer_size().map_err(|error| error.to_string())?;
    let areas = monitor_areas(&pet)?;
    let mut data = lock_runtime(&state);
    data.drag = None;
    let now_ms = current_ms();
    if !cancelled {
        let position = data.planner.position_at(now_ms);
        let area = areas
            .iter()
            .find(|area| area.id == position.monitor_id)
            .ok_or_else(|| "权威落脚显示器不可用".to_string())?
            .clone();
        let x = area.x + (position.x_logical * area.scale_factor).round() as i32;
        let y = area.y + (position.y_logical * area.scale_factor).round() as i32;
        data.settings.position_mode = PositionMode::Fixed;
        data.settings.safe_position.monitor_id = Some(area.id.clone());
        data.settings.safe_position.normalized_x = normalized_from_x(&area, pet_size.width, x);
        data.settings.safe_position.normalized_y = normalized_from_y(&area, pet_size.height, y);
        data.settings.safe_position.last_known_good_at_ms = now_ms;
        let placement = planner_placement(&data.settings, area);
        data.planner.reanchor(now_ms, placement.footing, position);
    } else {
        data.planner.land_after_drag(now_ms);
    }
    emit_m1_plan(&app, &mut data, now_ms);
    let advanced_tutorial = should_advance_drag_tutorial(data.settings.tutorial_step, cancelled);
    if advanced_tutorial {
        data.settings.tutorial_step = 2;
        replace_tutorial_directive(&mut data);
    }
    if !cancelled {
        save_settings(&state, &data.settings)?;
        emit_settings(&app, &state, &mut data);
    }
    if advanced_tutorial {
        emit_tutorial_bubble(&app, &data);
    }
    Ok(data.settings.clone())
}

fn should_advance_drag_tutorial(tutorial_step: u8, cancelled: bool) -> bool {
    tutorial_step == 1 && !cancelled
}

fn terminal_drag_move_result(cancelled: bool, result: Result<(), String>) -> Result<(), String> {
    if cancelled {
        Ok(())
    } else {
        result
    }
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
            let mut data = lock_runtime(&state);
            advance_tutorial_if_expected(&app, &state, &mut data, 0, 1)?;
            react_to_speech(&app, &mut data, current_ms(), SpeechStimulus::SingleClick);
            Ok(())
        }
        InputObservation::RepeatedClick { .. } => {
            let mut data = lock_runtime(&state);
            advance_tutorial_if_expected(&app, &state, &mut data, 0, 1)?;
            react_to_speech(&app, &mut data, current_ms(), SpeechStimulus::RepeatedClick);
            Ok(())
        }
        InputObservation::Hover { .. } => {
            let mut data = lock_runtime(&state);
            react_to_speech(&app, &mut data, current_ms(), SpeechStimulus::Hover);
            Ok(())
        }
        InputObservation::Petting { .. } => {
            let mut data = lock_runtime(&state);
            react_to_speech(&app, &mut data, current_ms(), SpeechStimulus::Petting);
            Ok(())
        }
        InputObservation::DragStarted {
            pointer_x_physical,
            pointer_y_physical,
            ..
        } => {
            if lock_runtime(&state).settings.hit_test_mode == SettingsHitTestMode::ClickThrough {
                return Ok(());
            }
            begin_drag(
                app.clone(),
                state.clone(),
                pointer_x_physical,
                pointer_y_physical,
            )?;
            let mut data = lock_runtime(&state);
            react_to_speech(&app, &mut data, current_ms(), SpeechStimulus::DragStarted);
            Ok(())
        }
        InputObservation::DragMoved {
            pointer_x_physical,
            pointer_y_physical,
            ..
        } => drag_pet(app, state, pointer_x_physical, pointer_y_physical),
        InputObservation::DragEnded {
            pointer_x_physical,
            pointer_y_physical,
            cancelled,
            ..
        } => {
            end_drag(
                app.clone(),
                state.clone(),
                pointer_x_physical,
                pointer_y_physical,
                cancelled,
            )?;
            let mut data = lock_runtime(&state);
            react_to_speech(
                &app,
                &mut data,
                current_ms(),
                SpeechStimulus::DragEnded { cancelled },
            );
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
    let data = lock_runtime(&state);
    if data.planner.active_plan().id != observation.plan_id {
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
    let mut data = lock_runtime(&state);
    data.renderer_epoch = data.renderer_epoch.saturating_add(1).max(1);
    data.presentation_ready = false;
    data.last_presentation_sequence = 0;
    let snapshot = runtime_snapshot(&mut data, current_ms());
    let visibility = window_visibility(&data);
    let renderer_epoch = data.renderer_epoch;
    drop(data);
    apply_window_visibility_state(&app, visibility);
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: current_ms(),
            level: DiagnosticLevel::Info,
            component: DiagnosticComponent::Window,
            operation: DiagnosticOperation::Initialize,
            outcome: DiagnosticOutcome::Succeeded,
            error_code: None,
            count: Some(renderer_epoch.min(u64::from(u32::MAX)) as u32),
        },
    );
    PresentationBootstrap {
        protocol_version: PROTOCOL_VERSION,
        renderer_epoch,
        snapshot,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentationBootstrap {
    protocol_version: u8,
    renderer_epoch: u64,
    snapshot: RuntimeSnapshot,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentationAck {
    protocol_version: u8,
    renderer_epoch: u64,
    accepted: bool,
}

fn accept_renderer_ready(data: &mut RuntimeData, observation: RendererReadyObservation) -> bool {
    observation.validate().is_ok()
        && observation.renderer_epoch == data.renderer_epoch
        && observation.sequence > data.last_presentation_sequence
        && {
            data.last_presentation_sequence = observation.sequence;
            data.presentation_ready = true;
            true
        }
}

#[tauri::command]
fn renderer_ready(
    app: AppHandle,
    state: State<'_, CoreState>,
    observation: RendererReadyObservation,
) -> PresentationAck {
    let mut data = lock_runtime(&state);
    let renderer_epoch = data.renderer_epoch;
    let accepted = accept_renderer_ready(&mut data, observation);
    let visibility = accepted.then(|| window_visibility(&data));
    drop(data);
    if let Some(visibility) = visibility {
        apply_window_visibility_state(&app, visibility);
    }
    record_diagnostic(
        &state,
        DiagnosticEvent {
            timestamp_ms: current_ms(),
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
            error_code: (!accepted).then_some(DiagnosticErrorCode::InvalidData),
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
) -> Option<NativeHitTestRequest> {
    let Some(pet) = app.get_webview_window(PET_WINDOW) else {
        return None;
    };
    let position = pet.outer_position().ok()?;
    let size = pet.outer_size().ok()?;
    let cursor = pet.cursor_position().ok()?;
    Some(NativeHitTestRequest {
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
    let ignore = next_native_hit_test_command(request)?;
    let pet = app.get_webview_window(PET_WINDOW)?;
    pet.set_ignore_cursor_events(ignore).ok()?;
    Some(ignore)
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
    let mut data = lock_runtime(&state);
    advance_tutorial_if_expected(&app, &state, &mut data, 2, 3)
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
            normalized_x: Some(PetSettings::default().safe_position.normalized_x),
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
            let _ = set_pet_visible(app.clone(), state, visible);
        }
        "settings" => {
            if open_settings_window(app).is_err() {
                let state = app.state::<CoreState>();
                record_diagnostic(
                    &state,
                    DiagnosticEvent {
                        timestamp_ms: current_ms(),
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
        let visibility = {
            let mut data = lock_runtime(&state);
            data.manually_hidden = false;
            react_to_speech(
                &app,
                &mut data,
                current_ms(),
                SpeechStimulus::ContextChanged,
            );
            window_visibility(&data)
        };
        apply_window_visibility_state(&app, visibility);
        // This runs off the UI callback thread. `sync_menu` may synchronously
        // marshal to the main loop, which is now free to service it.
        let menu_state = lock_runtime(&state);
        sync_menu(&app, &menu_state);
        drop(menu_state);
        let activation =
            lifecycle::activate_existing_instance(&mut TauriInstanceWindows { app: &app });
        record_diagnostic(
            &state,
            DiagnosticEvent {
                timestamp_ms: current_ms(),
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
    thread::spawn(move || {
        let mut environment_check_due = 0_u8;
        loop {
            let state = app.state::<CoreState>();
            let visible = {
                let data = lock_runtime(&state);
                window_visible(&data)
            };

            let sleep_ms = if visible { 33 } else { 250 };
            thread::sleep(Duration::from_millis(sleep_ms));

            environment_check_due = environment_check_due.saturating_add(1);
            let check_every = if visible { 30 } else { 4 };
            if environment_check_due >= check_every {
                environment_check_due = 0;
                update_windows_environment(&app);
            }

            let now_ms = current_ms();
            let (hit_mode, hit_region, last_ignore, dragging, position) = {
                let mut data = lock_runtime(&state);
                react_to_speech(&app, &mut data, now_ms, SpeechStimulus::AmbientTick);
                let hit_mode = match data.settings.hit_test_mode {
                    SettingsHitTestMode::Smart => PolicyHitTestMode::Smart,
                    SettingsHitTestMode::ClickThrough => PolicyHitTestMode::ClickThrough,
                };
                let position = if window_visible(&data)
                    && data.planner.tick(now_ms).is_some()
                    && data.planner.behavior() != model::BehaviorState::Dragged
                {
                    emit_m1_plan(&app, &mut data, now_ms);
                    Some(data.planner.position_at(now_ms))
                } else {
                    None
                };
                (
                    hit_mode,
                    data.hit_region.clone(),
                    data.last_ignore_cursor_events,
                    data.drag.is_some() || data.planner.behavior() == model::BehaviorState::Dragged,
                    position,
                )
            };

            // All synchronous Tauri getters/setters execute after the lock.
            if let Some(request) =
                build_native_hit_test_request(&app, hit_mode, hit_region, last_ignore, dragging)
            {
                if let Some(ignore) = apply_native_hit_test(&app, &request) {
                    let mut data = lock_runtime(&state);
                    data.last_ignore_cursor_events = Some(ignore);
                }
            }
            if let Some(point) = position {
                apply_m1_position(&app, &point);
            }
        }
    });
}

fn apply_m1_position<R: Runtime>(app: &AppHandle<R>, point: &WorldPoint) {
    let Some(pet) = app.get_webview_window(PET_WINDOW) else {
        return;
    };
    let Ok(areas) = monitor_areas(&pet) else {
        return;
    };
    let Some(area) = areas.iter().find(|area| area.id == point.monitor_id) else {
        return;
    };
    let x = area.x + (point.x_logical * area.scale_factor).round() as i32;
    let y = area.y + (point.y_logical * area.scale_factor).round() as i32;
    let _ = pet.set_position(PhysicalPosition::new(x, y));
    place_bubble(app, x, y, area);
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

    let state = app.state::<CoreState>();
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
                selected_monitor(&pet, fixed_settings.safe_position.monitor_id.as_deref()).ok()
            })
            .map(|area| planner_placement(&fixed_settings, area).footing)
    } else {
        None
    };
    let mut data = lock_runtime(&state);
    let snapshot = platform::WindowsEnvironmentPort::new(ignored).snapshot(current_ms());
    let recovery = RecoveryPosition {
        monitor_id: data.settings.safe_position.monitor_id.clone(),
        normalized_x: data.settings.safe_position.normalized_x,
    };
    let mut decision = data.environment_policy.resolve(
        &snapshot,
        f64::from(data.settings.scale.logical_pixels()),
        Some(&recovery),
        data.manually_hidden,
    );
    if is_fixed && decision.visibility_reason.is_none() {
        if let Some(footing) = fixed_footing {
            decision.footing = Some(footing);
        }
    }
    let changed_visibility = data.visibility_reason != decision.visibility_reason;
    data.visibility_reason = decision.visibility_reason;
    if let Some(footing) = decision.footing {
        if footing.source == FootingSource::DesktopWorkArea
            && data.settings.safe_position.monitor_id.as_deref()
                != Some(footing.monitor_id.as_str())
        {
            data.settings.safe_position.monitor_id = Some(footing.monitor_id.clone());
            data.settings.safe_position.last_known_good_at_ms = current_ms();
            data.settings_recovery = if state.store.save(&data.settings).is_ok() {
                RecoveryKind::RecoveredInvalid
            } else {
                RecoveryKind::WriteFailed
            };
            emit_settings(app, &state, &mut data);
        }
        if *data.planner.footing() != footing
            && data.planner.behavior() != model::BehaviorState::Dragged
        {
            let x = if data.planner.position().monitor_id == footing.monitor_id {
                data.planner.position_at(current_ms()).x_logical
            } else {
                footing.min_x_logical
                    + (footing.max_x_logical - footing.min_x_logical)
                        * recovery.normalized_x.clamp(0.0, 1.0)
            };
            let point = WorldPoint::new(footing.monitor_id.clone(), x, footing.top_y_logical);
            data.planner.reanchor(current_ms(), footing, point);
            emit_m1_plan(app, &mut data, current_ms());
        } else if changed_visibility {
            emit_m1_snapshot(app, &mut data, current_ms());
        }
    } else if changed_visibility {
        emit_m1_snapshot(app, &mut data, current_ms());
    }
    if changed_visibility {
        react_to_speech(app, &mut data, current_ms(), SpeechStimulus::ContextChanged);
        apply_window_visibility(app, &data);
    }
}

fn current_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(1)
}

fn current_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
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
            let area = selected_monitor(&pet, settings.safe_position.monitor_id.as_deref())?;
            let placement = planner_placement(&settings, area);
            settings.safe_position.monitor_id = Some(placement.area.id.clone());
            pet.set_size(PhysicalSize::new(
                placement.pet_size_physical,
                placement.pet_size_physical,
            ))?;
            let planner = BehaviorPlanner::new(
                PlannerConfig::for_rhythm(settings.rhythm_preset),
                Lcg::new(current_seed()),
                placement.anchor,
                placement.footing,
                current_ms(),
            );
            let speech = SpeechEngine::with_frequency(
                SpeechLcg::from_seed(current_seed()),
                current_ms(),
                settings.speech_frequency,
            );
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
                    degraded: startup_degraded,
                    logging_degraded: false,
                }),
                settings_transaction: Mutex::new(()),
                runtime: Mutex::new(RuntimeData {
                    settings,
                    manually_hidden: false,
                    visibility_reason: None,
                    environment_policy,
                    drag: None,
                    planner,
                    speech,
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
                }),
            });
            {
                let state = app.state::<CoreState>();
                record_diagnostic(
                    &state,
                    DiagnosticEvent {
                        timestamp_ms: current_ms(),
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
                            timestamp_ms: current_ms(),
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
                                timestamp_ms: current_ms(),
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
                let mut data = lock_runtime(&state);
                apply_m1_position(app.handle(), &data.planner.position_at(current_ms()));
                apply_window_visibility(app.handle(), &data);
                emit_m1_snapshot(app.handle(), &mut data, current_ms());
                emit_tutorial_bubble(app.handle(), &data);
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
            get_runtime_snapshot,
            get_tutorial_bubble_directive,
            get_active_bubble_directive,
            settings_requested,
            set_pet_visible,
            input_observed,
            local_hit_region_observed,
            presentation_bootstrap,
            renderer_ready,
            bubble_observed,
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

    #[test]
    fn normalized_position_round_trips() {
        let area = MonitorArea {
            id: "test".into(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
            scale_factor: 1.0,
        };
        let x = x_from_normalized(&area, 180, 0.64);
        let normalized = normalized_from_x(&area, 180, x);
        assert!((normalized - 0.64).abs() < 0.001);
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
        assert_eq!(x_from_normalized(&area, 260, 0.8), 20);
        assert_eq!(normalized_from_x(&area, 260, 20), 0.0);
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
        settings.safe_position.normalized_x = 0.50;
        settings.safe_position.normalized_y = 0.40;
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

        assert!((placement.anchor.y_logical - 408.0).abs() < 0.001);
        assert!(placement.footing.contains(&placement.anchor));
        assert!(
            placement.footing.max_x_logical - placement.footing.min_x_logical
                <= f64::from(settings.scale.logical_pixels()) + f64::EPSILON
        );
    }

    #[test]
    fn drag_uses_the_monitor_under_the_pointer_instead_of_the_old_footing_monitor() {
        let areas = vec![
            MonitorArea {
                id: "left".into(),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.0,
            },
            MonitorArea {
                id: "primary".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.5,
            },
        ];

        let target = drag_target_monitor(&areas, 640.0, 300.0, "left").expect("target monitor");

        assert_eq!(target.id, "primary");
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
        let data = RuntimeData {
            settings: PetSettings::default(),
            manually_hidden: true,
            visibility_reason: None,
            environment_policy: EnvironmentPolicy::default(),
            drag: None,
            planner: BehaviorPlanner::new(
                PlannerConfig::default(),
                Lcg::new(1),
                WorldPoint::new("primary", 100.0, 420.0),
                footing,
                0,
            ),
            speech: SpeechEngine::new(SpeechLcg::from_seed(1), 0),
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
        };
        assert!(!effective_visible(&data));
        assert!(!window_visible(&data));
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
        assert!(terminal_drag_move_result(true, Err("monitor unavailable".into())).is_ok());
        assert!(terminal_drag_move_result(false, Err("monitor unavailable".into())).is_err());
    }

    #[test]
    fn hit_test_decision_is_computed_from_a_lock_free_snapshot() {
        let request = NativeHitTestRequest {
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
