use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) const MAX_BACKUPS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticComponent {
    Startup,
    Settings,
    Window,
    Resource,
    Autostart,
    SingleInstance,
    Logging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticOperation {
    Initialize,
    Load,
    Save,
    Apply,
    Recover,
    Rotate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticOutcome {
    Succeeded,
    Recovered,
    Failed,
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticErrorCode {
    InvalidData,
    RendererProtocol,
    RendererDimensions,
    RendererEmptyFrame,
    RendererOpaqueCount,
    RendererEpochMismatch,
    RendererStaleSequence,
    NotFound,
    PermissionDenied,
    Unavailable,
    IoFailure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiagnosticEvent {
    pub timestamp_ms: u64,
    pub level: DiagnosticLevel,
    pub component: DiagnosticComponent,
    pub operation: DiagnosticOperation,
    pub outcome: DiagnosticOutcome,
    pub error_code: Option<DiagnosticErrorCode>,
    pub count: Option<u32>,
}

impl DiagnosticEvent {
    /// Serializes a closed set of non-sensitive fields. There is deliberately
    /// no arbitrary message, path, title, application id, argument, or cwd.
    pub(crate) fn to_json_line(&self) -> String {
        let mut line = format!(
            "{{\"timestampMs\":{},\"level\":\"{}\",\"component\":\"{}\",\"operation\":\"{}\",\"outcome\":\"{}\"",
            self.timestamp_ms,
            self.level.as_str(),
            self.component.as_str(),
            self.operation.as_str(),
            self.outcome.as_str(),
        );
        if let Some(error_code) = self.error_code {
            line.push_str(&format!(",\"errorCode\":\"{}\"", error_code.as_str()));
        }
        if let Some(count) = self.count {
            line.push_str(&format!(",\"count\":{count}"));
        }
        line.push_str("}\n");
        line
    }
}

/// A privacy-preserving account of one authoritative runtime transition.
///
/// All identifiers are opaque numeric correlation IDs and every descriptive
/// value is a closed enum. Deliberately absent are coordinates and arbitrary
/// strings such as window titles, speech text, paths, or messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeOutcome {
    pub timestamp_ms: u64,
    pub session_id: Option<u64>,
    pub plan_id: Option<u64>,
    pub directive_id: Option<u64>,
    pub bubble_id: Option<u64>,
    pub stage: RuntimeStage,
    pub result_code: RuntimeResultCode,
    pub latency_bucket: RuntimeLatencyBucket,
}

/// Sparse acceptance milestones complement high-volume runtime outcomes.
/// The event enum makes invalid combinations unrepresentable while retaining
/// only opaque IDs and closed vocabulary suitable for local diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeMilestone {
    pub timestamp_ms: u64,
    pub runtime_elapsed_ms: u64,
    pub visible_session_epoch: u64,
    pub event: RuntimeMilestoneEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeMilestoneEvent {
    VisibleSessionStarted {
        reason: RuntimeSessionReason,
    },
    MotionStarted {
        plan_id: u64,
        kind: RuntimeMotionKind,
    },
    MotionCompleted {
        plan_id: u64,
        kind: RuntimeMotionKind,
    },
    InPlaceStarted {
        directive_id: u64,
        source: RuntimeActionSource,
    },
    BubblePresented {
        bubble_id: u64,
        source: RuntimeBubbleSource,
    },
    EnvironmentVisibilityChanged {
        visible: bool,
        reason: RuntimeEnvironmentVisibilityReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeSessionReason {
    Startup,
    VisibilityRestored,
    ClockDiscontinuity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeMotionKind {
    Walk,
    Jump,
    Landing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeActionSource {
    Liveness,
    Interaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeBubbleSource {
    Tutorial,
    Interaction,
    Ambient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeEnvironmentVisibilityReason {
    Available,
    Fullscreen,
    SpecifiedApp,
    DesktopOnlyForeground,
    MonitorUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeStage {
    PointerSession,
    MotionPlan,
    InPlaceDirective,
    BubbleDelivery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeResultCode {
    Accepted,
    Presented,
    Completed,
    Cancelled,
    RejectedStale,
    TimedOut,
    PortFailed,
    Suppressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeLatencyBucket {
    Under16Ms,
    From16To49Ms,
    From50To249Ms,
    From250To999Ms,
    AtLeast1s,
}

impl RuntimeLatencyBucket {
    pub(crate) const fn from_elapsed_ms(elapsed_ms: u64) -> Self {
        match elapsed_ms {
            0..=15 => Self::Under16Ms,
            16..=49 => Self::From16To49Ms,
            50..=249 => Self::From50To249Ms,
            250..=999 => Self::From250To999Ms,
            _ => Self::AtLeast1s,
        }
    }
}

impl RuntimeOutcome {
    pub(crate) fn to_json_line(&self) -> String {
        let mut line = format!(
            "{{\"timestampMs\":{},\"stage\":\"{}\",\"resultCode\":\"{}\",\"latencyBucket\":\"{}\"",
            self.timestamp_ms,
            self.stage.as_str(),
            self.result_code.as_str(),
            self.latency_bucket.as_str(),
        );
        for (name, id) in [
            ("sessionId", self.session_id),
            ("planId", self.plan_id),
            ("directiveId", self.directive_id),
            ("bubbleId", self.bubble_id),
        ] {
            if let Some(id) = id {
                line.push_str(&format!(",\"{name}\":{id}"));
            }
        }
        line.push_str("}\n");
        line
    }
}

impl RuntimeMilestone {
    pub(crate) fn to_json_line(&self) -> String {
        let mut line = format!(
            "{{\"timestampMs\":{},\"runtimeElapsedMs\":{},\"visibleSessionEpoch\":{}",
            self.timestamp_ms, self.runtime_elapsed_ms, self.visible_session_epoch
        );
        match self.event {
            RuntimeMilestoneEvent::VisibleSessionStarted { reason } => {
                line.push_str(&format!(
                    ",\"milestone\":\"visibleSessionStarted\",\"sessionReason\":\"{}\"",
                    reason.as_str()
                ));
            }
            RuntimeMilestoneEvent::MotionStarted { plan_id, kind } => {
                line.push_str(&format!(
                    ",\"milestone\":\"motionStarted\",\"planId\":{plan_id},\"motionKind\":\"{}\"",
                    kind.as_str()
                ));
            }
            RuntimeMilestoneEvent::MotionCompleted { plan_id, kind } => {
                line.push_str(&format!(
                    ",\"milestone\":\"motionCompleted\",\"planId\":{plan_id},\"motionKind\":\"{}\"",
                    kind.as_str()
                ));
            }
            RuntimeMilestoneEvent::InPlaceStarted {
                directive_id,
                source,
            } => {
                line.push_str(&format!(
                    ",\"milestone\":\"inPlaceStarted\",\"directiveId\":{directive_id},\"actionSource\":\"{}\"",
                    source.as_str()
                ));
            }
            RuntimeMilestoneEvent::BubblePresented { bubble_id, source } => {
                line.push_str(&format!(
                    ",\"milestone\":\"bubblePresented\",\"bubbleId\":{bubble_id},\"bubbleSource\":\"{}\"",
                    source.as_str()
                ));
            }
            RuntimeMilestoneEvent::EnvironmentVisibilityChanged { visible, reason } => {
                line.push_str(&format!(
                    ",\"milestone\":\"environmentVisibilityChanged\",\"visible\":{visible},\"visibilityReason\":\"{}\"",
                    reason.as_str()
                ));
            }
        }
        line.push_str("}\n");
        line
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiagnosticRecord {
    System(DiagnosticEvent),
    Runtime(RuntimeOutcome),
    Milestone(RuntimeMilestone),
}

impl DiagnosticRecord {
    fn to_json_line(&self) -> String {
        match self {
            Self::System(event) => event.to_json_line(),
            Self::Runtime(outcome) => outcome.to_json_line(),
            Self::Milestone(milestone) => milestone.to_json_line(),
        }
    }
}

macro_rules! string_enum {
    ($type:ty, { $($variant:path => $value:literal),+ $(,)? }) => {
        impl $type {
            fn as_str(self) -> &'static str {
                match self { $($variant => $value),+ }
            }
        }
    };
}

string_enum!(DiagnosticLevel, {
    DiagnosticLevel::Info => "info",
    DiagnosticLevel::Warn => "warn",
    DiagnosticLevel::Error => "error",
});
string_enum!(DiagnosticComponent, {
    DiagnosticComponent::Startup => "startup",
    DiagnosticComponent::Settings => "settings",
    DiagnosticComponent::Window => "window",
    DiagnosticComponent::Resource => "resource",
    DiagnosticComponent::Autostart => "autostart",
    DiagnosticComponent::SingleInstance => "singleInstance",
    DiagnosticComponent::Logging => "logging",
});
string_enum!(DiagnosticOperation, {
    DiagnosticOperation::Initialize => "initialize",
    DiagnosticOperation::Load => "load",
    DiagnosticOperation::Save => "save",
    DiagnosticOperation::Apply => "apply",
    DiagnosticOperation::Recover => "recover",
    DiagnosticOperation::Rotate => "rotate",
});
string_enum!(DiagnosticOutcome, {
    DiagnosticOutcome::Succeeded => "succeeded",
    DiagnosticOutcome::Recovered => "recovered",
    DiagnosticOutcome::Failed => "failed",
    DiagnosticOutcome::Degraded => "degraded",
});
string_enum!(DiagnosticErrorCode, {
    DiagnosticErrorCode::InvalidData => "invalidData",
    DiagnosticErrorCode::RendererProtocol => "rendererProtocol",
    DiagnosticErrorCode::RendererDimensions => "rendererDimensions",
    DiagnosticErrorCode::RendererEmptyFrame => "rendererEmptyFrame",
    DiagnosticErrorCode::RendererOpaqueCount => "rendererOpaqueCount",
    DiagnosticErrorCode::RendererEpochMismatch => "rendererEpochMismatch",
    DiagnosticErrorCode::RendererStaleSequence => "rendererStaleSequence",
    DiagnosticErrorCode::NotFound => "notFound",
    DiagnosticErrorCode::PermissionDenied => "permissionDenied",
    DiagnosticErrorCode::Unavailable => "unavailable",
    DiagnosticErrorCode::IoFailure => "ioFailure",
});
string_enum!(RuntimeStage, {
    RuntimeStage::PointerSession => "pointerSession",
    RuntimeStage::MotionPlan => "motionPlan",
    RuntimeStage::InPlaceDirective => "inPlaceDirective",
    RuntimeStage::BubbleDelivery => "bubbleDelivery",
});
string_enum!(RuntimeResultCode, {
    RuntimeResultCode::Accepted => "accepted",
    RuntimeResultCode::Presented => "presented",
    RuntimeResultCode::Completed => "completed",
    RuntimeResultCode::Cancelled => "cancelled",
    RuntimeResultCode::RejectedStale => "rejectedStale",
    RuntimeResultCode::TimedOut => "timedOut",
    RuntimeResultCode::PortFailed => "portFailed",
    RuntimeResultCode::Suppressed => "suppressed",
});
string_enum!(RuntimeLatencyBucket, {
    RuntimeLatencyBucket::Under16Ms => "under16Ms",
    RuntimeLatencyBucket::From16To49Ms => "16To49Ms",
    RuntimeLatencyBucket::From50To249Ms => "50To249Ms",
    RuntimeLatencyBucket::From250To999Ms => "250To999Ms",
    RuntimeLatencyBucket::AtLeast1s => "atLeast1s",
});
string_enum!(RuntimeSessionReason, {
    RuntimeSessionReason::Startup => "startup",
    RuntimeSessionReason::VisibilityRestored => "visibilityRestored",
    RuntimeSessionReason::ClockDiscontinuity => "clockDiscontinuity",
});
string_enum!(RuntimeMotionKind, {
    RuntimeMotionKind::Walk => "walk",
    RuntimeMotionKind::Jump => "jump",
    RuntimeMotionKind::Landing => "landing",
});
string_enum!(RuntimeActionSource, {
    RuntimeActionSource::Liveness => "liveness",
    RuntimeActionSource::Interaction => "interaction",
});
string_enum!(RuntimeBubbleSource, {
    RuntimeBubbleSource::Tutorial => "tutorial",
    RuntimeBubbleSource::Interaction => "interaction",
    RuntimeBubbleSource::Ambient => "ambient",
});
string_enum!(RuntimeEnvironmentVisibilityReason, {
    RuntimeEnvironmentVisibilityReason::Available => "available",
    RuntimeEnvironmentVisibilityReason::Fullscreen => "fullscreen",
    RuntimeEnvironmentVisibilityReason::SpecifiedApp => "specifiedApp",
    RuntimeEnvironmentVisibilityReason::DesktopOnlyForeground => "desktopOnlyForeground",
    RuntimeEnvironmentVisibilityReason::MonitorUnavailable => "monitorUnavailable",
});

/// Minimal storage port. Production code owns paths and filesystem behavior;
/// policy tests can inject a deterministic in-memory sink.
pub(crate) trait DiagnosticSink {
    fn current_len(&self) -> Result<u64, ()>;
    fn rotate(&mut self, backups: u8) -> Result<(), ()>;
    fn append(&mut self, line: &str) -> Result<(), ()>;
}

/// Filesystem adapter for the bounded JSONL log. Filesystem details stay
/// behind `DiagnosticSink`; callers only observe the recorder's degraded
/// outcome and can continue startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDiagnosticSink {
    path: PathBuf,
}

impl FileDiagnosticSink {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl DiagnosticSink for FileDiagnosticSink {
    fn current_len(&self) -> Result<u64, ()> {
        match fs::metadata(&self.path) {
            Ok(metadata) => Ok(metadata.len()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(_) => Err(()),
        }
    }

    fn rotate(&mut self, backups: u8) -> Result<(), ()> {
        let backups = backups.min(MAX_BACKUPS);
        if !self.path.exists() {
            return Ok(());
        }
        if backups == 0 {
            return OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&self.path)
                .map(|_| ())
                .map_err(|_| ());
        }

        for index in (1..backups).rev() {
            let from = numbered_backup(&self.path, index);
            if !from.exists() {
                continue;
            }
            let to = numbered_backup(&self.path, index + 1);
            remove_if_present(&to)?;
            fs::rename(from, to).map_err(|_| ())?;
        }
        let first = numbered_backup(&self.path, 1);
        remove_if_present(&first)?;
        fs::rename(&self.path, first).map_err(|_| ())
    }

    fn append(&mut self, line: &str) -> Result<(), ()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|_| ())?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|_| ())?;
        file.write_all(line.as_bytes()).map_err(|_| ())?;
        file.flush().map_err(|_| ())
    }
}

fn numbered_backup(path: &Path, index: u8) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

fn remove_if_present(path: &Path) -> Result<(), ()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiagnosticFailureStage {
    Inspect,
    Rotate,
    Append,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordOutcome {
    Recorded,
    RecordedAfterRotation,
    DroppedOversized,
    Degraded(DiagnosticFailureStage),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiagnosticRecorder {
    max_bytes: u64,
    backups: u8,
}

impl DiagnosticRecorder {
    pub(crate) fn new(max_bytes: u64, backups: u8) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            backups: backups.min(MAX_BACKUPS),
        }
    }

    pub(crate) const fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub(crate) const fn backups(&self) -> u8 {
        self.backups
    }

    /// Logging is best effort: every storage failure becomes data and is never
    /// allowed to abort application startup.
    pub(crate) fn record<S: DiagnosticSink>(
        &self,
        sink: &mut S,
        record: &DiagnosticRecord,
    ) -> RecordOutcome {
        let line = record.to_json_line();
        let line_len = line.len() as u64;
        if line_len > self.max_bytes {
            return RecordOutcome::DroppedOversized;
        }
        let current_len = match sink.current_len() {
            Ok(len) => len,
            Err(()) => return RecordOutcome::Degraded(DiagnosticFailureStage::Inspect),
        };
        let should_rotate = current_len.saturating_add(line_len) > self.max_bytes;
        if should_rotate && sink.rotate(self.backups).is_err() {
            return RecordOutcome::Degraded(DiagnosticFailureStage::Rotate);
        }
        if sink.append(&line).is_err() {
            return RecordOutcome::Degraded(DiagnosticFailureStage::Append);
        }
        if should_rotate {
            RecordOutcome::RecordedAfterRotation
        } else {
            RecordOutcome::Recorded
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Default)]
    struct FakeSink {
        len: u64,
        lines: Vec<String>,
        rotations: Vec<u8>,
        fail_rotate: bool,
        fail_append: bool,
    }

    impl DiagnosticSink for FakeSink {
        fn current_len(&self) -> Result<u64, ()> {
            Ok(self.len)
        }

        fn rotate(&mut self, backups: u8) -> Result<(), ()> {
            self.rotations.push(backups);
            if self.fail_rotate {
                Err(())
            } else {
                self.len = 0;
                Ok(())
            }
        }

        fn append(&mut self, line: &str) -> Result<(), ()> {
            if self.fail_append {
                return Err(());
            }
            self.len += line.len() as u64;
            self.lines.push(line.to_owned());
            Ok(())
        }
    }

    fn event() -> DiagnosticEvent {
        DiagnosticEvent {
            timestamp_ms: 42,
            level: DiagnosticLevel::Warn,
            component: DiagnosticComponent::Settings,
            operation: DiagnosticOperation::Load,
            outcome: DiagnosticOutcome::Recovered,
            error_code: Some(DiagnosticErrorCode::InvalidData),
            count: Some(1),
        }
    }

    #[test]
    fn runtime_outcome_serializes_only_closed_non_sensitive_fields() {
        let outcome = RuntimeOutcome {
            timestamp_ms: 84,
            session_id: Some(11),
            plan_id: Some(12),
            directive_id: Some(13),
            bubble_id: Some(14),
            stage: RuntimeStage::BubbleDelivery,
            result_code: RuntimeResultCode::Presented,
            latency_bucket: RuntimeLatencyBucket::From50To249Ms,
        };

        let line = outcome.to_json_line();
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid json line");
        let object = value.as_object().expect("runtime outcome object");
        let mut keys = object.keys().map(String::as_str).collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "bubbleId",
                "directiveId",
                "latencyBucket",
                "planId",
                "resultCode",
                "sessionId",
                "stage",
                "timestampMs",
            ]
        );
        assert_eq!(object["stage"], "bubbleDelivery");
        assert_eq!(object["resultCode"], "presented");
        assert_eq!(object["latencyBucket"], "50To249Ms");
        for forbidden in ["coordinate", "x", "y", "title", "text", "path", "message"] {
            assert!(!object.contains_key(forbidden), "forbidden key {forbidden}");
        }
    }

    #[test]
    fn runtime_milestone_serializes_typed_ambient_evidence_on_the_monotonic_epoch() {
        let milestone = RuntimeMilestone {
            timestamp_ms: 84,
            runtime_elapsed_ms: 131_100,
            visible_session_epoch: 2,
            event: RuntimeMilestoneEvent::BubblePresented {
                bubble_id: 14,
                source: RuntimeBubbleSource::Ambient,
            },
        };

        let line = milestone.to_json_line();
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid json line");
        let object = value.as_object().expect("runtime milestone object");
        let mut keys = object.keys().map(String::as_str).collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "bubbleId",
                "bubbleSource",
                "milestone",
                "runtimeElapsedMs",
                "timestampMs",
                "visibleSessionEpoch",
            ]
        );
        assert_eq!(object["milestone"], "bubblePresented");
        assert_eq!(object["bubbleSource"], "ambient");
        for forbidden in ["coordinate", "x", "y", "title", "text", "path", "message"] {
            assert!(!object.contains_key(forbidden), "forbidden key {forbidden}");
        }
    }

    #[test]
    fn runtime_milestone_serializes_environment_visibility_without_window_details() {
        let milestone = RuntimeMilestone {
            timestamp_ms: 85,
            runtime_elapsed_ms: 12_000,
            visible_session_epoch: 1,
            event: RuntimeMilestoneEvent::EnvironmentVisibilityChanged {
                visible: false,
                reason: RuntimeEnvironmentVisibilityReason::Fullscreen,
            },
        };

        let line = milestone.to_json_line();
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid json line");
        let object = value.as_object().expect("runtime milestone object");
        assert_eq!(object["milestone"], "environmentVisibilityChanged");
        assert_eq!(object["visible"], false);
        assert_eq!(object["visibilityReason"], "fullscreen");
        for forbidden in ["coordinate", "x", "y", "title", "text", "path", "message"] {
            assert!(!object.contains_key(forbidden), "forbidden key {forbidden}");
        }
    }

    #[test]
    fn runtime_latency_is_reduced_to_a_bounded_bucket() {
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(0),
            RuntimeLatencyBucket::Under16Ms
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(15),
            RuntimeLatencyBucket::Under16Ms
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(16),
            RuntimeLatencyBucket::From16To49Ms
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(50),
            RuntimeLatencyBucket::From50To249Ms
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(250),
            RuntimeLatencyBucket::From250To999Ms
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(1_000),
            RuntimeLatencyBucket::AtLeast1s
        );
        assert_eq!(
            RuntimeLatencyBucket::from_elapsed_ms(u64::MAX),
            RuntimeLatencyBucket::AtLeast1s
        );
    }

    #[test]
    fn runtime_outcomes_share_the_bounded_best_effort_sink() {
        let record = DiagnosticRecord::Runtime(RuntimeOutcome {
            timestamp_ms: 84,
            session_id: None,
            plan_id: Some(12),
            directive_id: None,
            bubble_id: None,
            stage: RuntimeStage::MotionPlan,
            result_code: RuntimeResultCode::Completed,
            latency_bucket: RuntimeLatencyBucket::Under16Ms,
        });
        let recorder = DiagnosticRecorder::new(512, 2);
        let mut sink = FakeSink::default();
        assert_eq!(recorder.record(&mut sink, &record), RecordOutcome::Recorded);
        assert_eq!(sink.lines.len(), 1);
        assert!(sink.lines[0].contains("\"stage\":\"motionPlan\""));

        let mut failed_sink = FakeSink {
            fail_append: true,
            ..FakeSink::default()
        };
        let business_result = Ok::<_, &'static str>("window position applied");
        assert_eq!(
            recorder.record(&mut failed_sink, &record),
            RecordOutcome::Degraded(DiagnosticFailureStage::Append)
        );
        assert_eq!(business_result, Ok("window position applied"));
    }

    #[test]
    fn json_line_contains_only_allowlisted_structured_fields() {
        let line = event().to_json_line();
        assert_eq!(line, "{\"timestampMs\":42,\"level\":\"warn\",\"component\":\"settings\",\"operation\":\"load\",\"outcome\":\"recovered\",\"errorCode\":\"invalidData\",\"count\":1}\n");
        assert!(!line.contains('/'));
        assert!(!line.contains("path"));
        assert!(!line.contains("title"));
    }

    #[test]
    fn capacity_boundary_rotates_before_append() {
        let event_len = event().to_json_line().len() as u64;
        let mut sink = FakeSink {
            len: 1,
            ..FakeSink::default()
        };
        let recorder = DiagnosticRecorder::new(event_len, 2);
        let outcome = recorder.record(&mut sink, &DiagnosticRecord::System(event()));
        assert_eq!(sink.rotations, vec![2]);
        assert_eq!(sink.lines.len(), 1);
        assert_eq!(outcome, RecordOutcome::RecordedAfterRotation);
    }

    #[test]
    fn sink_failures_are_reported_as_degraded_without_panicking() {
        let recorder = DiagnosticRecorder::new(1024, 2);
        let mut append_failure = FakeSink {
            fail_append: true,
            ..FakeSink::default()
        };
        assert_eq!(
            recorder.record(&mut append_failure, &DiagnosticRecord::System(event())),
            RecordOutcome::Degraded(DiagnosticFailureStage::Append)
        );

        let mut rotate_failure = FakeSink {
            len: 1024,
            fail_rotate: true,
            ..FakeSink::default()
        };
        assert_eq!(
            recorder.record(&mut rotate_failure, &DiagnosticRecord::System(event())),
            RecordOutcome::Degraded(DiagnosticFailureStage::Rotate)
        );
    }

    #[test]
    fn invalid_capacity_is_normalized_and_oversized_event_is_safely_dropped() {
        let recorder = DiagnosticRecorder::new(0, 99);
        assert_eq!(recorder.max_bytes(), 1);
        assert_eq!(recorder.backups(), MAX_BACKUPS);
        let mut sink = FakeSink::default();
        assert_eq!(
            recorder.record(&mut sink, &DiagnosticRecord::System(event())),
            RecordOutcome::DroppedOversized
        );
        assert!(sink.lines.is_empty());
    }

    #[test]
    fn file_sink_rotates_with_bounded_numbered_backups() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "yunwei-diagnostic-test-{}-{unique}",
            std::process::id()
        ));
        let path = directory.join("yunwei.jsonl");
        let mut sink = FileDiagnosticSink::new(path.clone());
        sink.append("old\n").expect("write initial log");
        sink.rotate(2).expect("rotate");
        sink.append("new\n").expect("write current log");

        assert_eq!(fs::read_to_string(&path).expect("current"), "new\n");
        assert_eq!(
            fs::read_to_string(directory.join("yunwei.jsonl.1")).expect("backup"),
            "old\n"
        );
        assert!(!directory.join("yunwei.jsonl.3").exists());
        fs::remove_dir_all(directory).expect("clean temp diagnostic test directory");
    }
}
