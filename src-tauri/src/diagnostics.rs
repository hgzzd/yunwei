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
    DiagnosticErrorCode::NotFound => "notFound",
    DiagnosticErrorCode::PermissionDenied => "permissionDenied",
    DiagnosticErrorCode::Unavailable => "unavailable",
    DiagnosticErrorCode::IoFailure => "ioFailure",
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
        event: &DiagnosticEvent,
    ) -> RecordOutcome {
        let line = event.to_json_line();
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
        let outcome = recorder.record(&mut sink, &event());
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
            recorder.record(&mut append_failure, &event()),
            RecordOutcome::Degraded(DiagnosticFailureStage::Append)
        );

        let mut rotate_failure = FakeSink {
            len: 1024,
            fail_rotate: true,
            ..FakeSink::default()
        };
        assert_eq!(
            recorder.record(&mut rotate_failure, &event()),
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
            recorder.record(&mut sink, &event()),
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
