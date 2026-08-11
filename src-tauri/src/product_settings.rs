use crate::model::{PetSettings, SettingsPatch, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsRequest {
    pub protocol_version: u8,
    pub request_id: String,
    pub patch: SettingsPatch,
}

impl SettingsRequest {
    pub fn validate(&self) -> Result<(), SettingsFailure> {
        if self.protocol_version != PROTOCOL_VERSION
            || self.request_id.is_empty()
            || self.request_id.len() > 64
            || !self
                .request_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || patch_is_empty(&self.patch)
        {
            return Err(SettingsFailure::InvalidPatch);
        }
        Ok(())
    }
}

fn patch_is_empty(patch: &SettingsPatch) -> bool {
    patch.scale.is_none()
        && patch.sound_enabled.is_none()
        && patch.autostart_enabled.is_none()
        && patch.hit_test_mode.is_none()
        && patch.position_mode.is_none()
        && patch.rhythm_preset.is_none()
        && patch.speech_frequency.is_none()
        && patch.display_mode.is_none()
        && patch.hide_rules.is_none()
        && patch.monitor_id.is_none()
        && patch.normalized_x.is_none()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsFailure {
    InvalidPatch,
    WriteFailed,
    AutostartFailed,
    WindowPolicyFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsTransactionError {
    pub failure: SettingsFailure,
    pub fallback_applied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsErrorCode {
    InvalidPatch,
    WriteFailed,
    AutostartFailed,
    WindowPolicyFailed,
    ResourceUnavailable,
    LoggingUnavailable,
}

impl From<SettingsFailure> for SettingsErrorCode {
    fn from(value: SettingsFailure) -> Self {
        match value {
            SettingsFailure::InvalidPatch => Self::InvalidPatch,
            SettingsFailure::WriteFailed => Self::WriteFailed,
            SettingsFailure::AutostartFailed => Self::AutostartFailed,
            SettingsFailure::WindowPolicyFailed => Self::WindowPolicyFailed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsError {
    pub protocol_version: u8,
    pub request_id: String,
    pub code: SettingsErrorCode,
    pub recoverable: bool,
    pub fallback_applied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecoveryKind {
    Clean,
    Migrated,
    RecoveredCorrupt,
    RecoveredInvalid,
    WriteFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStatus {
    pub kind: RecoveryKind,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticStatus {
    pub logging_available: bool,
    pub degraded: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSnapshot {
    pub protocol_version: u8,
    pub sequence: u64,
    pub settings: PetSettings,
    pub recovery_status: RecoveryStatus,
    pub diagnostic_status: DiagnosticStatus,
}

pub trait SettingsTransactionPort {
    fn set_autostart(&mut self, enabled: bool) -> Result<(), ()>;
    fn save(&mut self, settings: &PetSettings) -> Result<(), ()>;
    fn apply_window_policy(&mut self, settings: &PetSettings) -> Result<(), ()>;
}

pub fn transact_settings(
    port: &mut impl SettingsTransactionPort,
    current: &PetSettings,
    patch: SettingsPatch,
) -> Result<PetSettings, SettingsTransactionError> {
    let autostart_changed = patch
        .autostart_enabled
        .is_some_and(|enabled| enabled != current.autostart_enabled);
    let mut staged = current.clone();
    patch.apply(&mut staged);

    if autostart_changed && port.set_autostart(staged.autostart_enabled).is_err() {
        return Err(SettingsTransactionError {
            failure: SettingsFailure::AutostartFailed,
            fallback_applied: true,
        });
    }
    if port.save(&staged).is_err() {
        let fallback_applied =
            !autostart_changed || port.set_autostart(current.autostart_enabled).is_ok();
        return Err(SettingsTransactionError {
            failure: SettingsFailure::WriteFailed,
            fallback_applied,
        });
    }
    if port.apply_window_policy(&staged).is_err() {
        let saved = port.save(current).is_ok();
        let autostart = !autostart_changed || port.set_autostart(current.autostart_enabled).is_ok();
        let window = port.apply_window_policy(current).is_ok();
        return Err(SettingsTransactionError {
            failure: SettingsFailure::WindowPolicyFailed,
            fallback_applied: saved && autostart && window,
        });
    }
    Ok(staged)
}

pub fn rollback_settings(
    port: &mut impl SettingsTransactionPort,
    staged: &PetSettings,
    current: &PetSettings,
) -> bool {
    let autostart = staged.autostart_enabled == current.autostart_enabled
        || port.set_autostart(current.autostart_enabled).is_ok();
    let saved = port.save(current).is_ok();
    let window = port.apply_window_policy(current).is_ok();
    autostart && saved && window
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PetScale, SettingsPatch};

    #[derive(Default)]
    struct FakePort {
        fail_autostart: bool,
        fail_save: bool,
        fail_window: bool,
        saved: Vec<PetSettings>,
        autostart: Vec<bool>,
        windows: Vec<PetScale>,
    }

    impl SettingsTransactionPort for FakePort {
        fn set_autostart(&mut self, enabled: bool) -> Result<(), ()> {
            self.autostart.push(enabled);
            (!self.fail_autostart).then_some(()).ok_or(())
        }
        fn save(&mut self, settings: &PetSettings) -> Result<(), ()> {
            if self.fail_save {
                Err(())
            } else {
                self.saved.push(settings.clone());
                Ok(())
            }
        }
        fn apply_window_policy(&mut self, settings: &PetSettings) -> Result<(), ()> {
            self.windows.push(settings.scale);
            (!self.fail_window).then_some(()).ok_or(())
        }
    }

    #[test]
    fn settings_request_is_strict_versioned_and_rejects_unknown_fields() {
        let request: SettingsRequest = serde_json::from_value(serde_json::json!({
            "protocolVersion": 2, "requestId": "settings-1", "patch": {"scale": "large"}
        }))
        .unwrap();
        assert!(request.validate().is_ok());
        assert!(serde_json::from_value::<SettingsRequest>(serde_json::json!({
            "protocolVersion": 2, "requestId": "settings-1", "patch": {"scale": "large", "extra": true}
        })).is_err());
        assert!(
            serde_json::from_value::<SettingsRequest>(serde_json::json!({
                "protocolVersion": 1, "requestId": "settings-1", "patch": {"scale": "large"}
            }))
            .unwrap()
            .validate()
            .is_err()
        );
    }

    #[test]
    fn save_failure_rolls_back_autostart_and_never_mutates_the_authoritative_value() {
        let current = PetSettings::default();
        let mut port = FakePort {
            fail_save: true,
            ..Default::default()
        };
        let result = transact_settings(
            &mut port,
            &current,
            SettingsPatch {
                autostart_enabled: Some(true),
                scale: Some(PetScale::Large),
                ..Default::default()
            },
        );
        assert_eq!(
            result,
            Err(SettingsTransactionError {
                failure: SettingsFailure::WriteFailed,
                fallback_applied: true,
            })
        );
        assert_eq!(port.autostart, vec![true, false]);
        assert!(port.windows.is_empty());
    }

    #[test]
    fn window_failure_restores_last_valid_file_and_native_policy() {
        let current = PetSettings::default();
        let mut port = FakePort {
            fail_window: true,
            ..Default::default()
        };
        let result = transact_settings(
            &mut port,
            &current,
            SettingsPatch {
                scale: Some(PetScale::Large),
                ..Default::default()
            },
        );
        assert_eq!(
            result,
            Err(SettingsTransactionError {
                failure: SettingsFailure::WindowPolicyFailed,
                fallback_applied: false,
            })
        );
        assert_eq!(
            port.saved,
            vec![
                PetSettings {
                    scale: PetScale::Large,
                    ..current.clone()
                },
                current.clone(),
            ]
        );
        assert_eq!(port.windows, vec![PetScale::Large, PetScale::Medium]);
    }

    #[test]
    fn successful_transaction_returns_only_the_complete_staged_settings() {
        let current = PetSettings::default();
        let mut port = FakePort::default();
        let next = transact_settings(
            &mut port,
            &current,
            SettingsPatch {
                scale: Some(PetScale::Small),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(next.scale, PetScale::Small);
        assert_eq!(port.saved, vec![next.clone()]);
        assert_eq!(port.windows, vec![PetScale::Small]);
    }

    #[test]
    fn m4_shared_fixture_is_consumed_by_the_rust_settings_boundary() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m4-productization.json"
        ))
        .expect("M4 fixture parses");

        for case in fixture["authoritativeSnapshots"]
            .as_array()
            .expect("authoritative snapshots")
        {
            let snapshot = &case["snapshot"];
            assert_eq!(snapshot["protocolVersion"], PROTOCOL_VERSION);
            assert!(snapshot["sequence"].as_u64().is_some_and(|value| value > 0));
            let (settings, invalid, migrated) =
                PetSettings::from_persisted_value(snapshot["settings"].clone());
            assert!(!invalid, "{}", case["name"]);
            assert!(!migrated, "{}", case["name"]);
            assert_eq!(
                settings.schema_version,
                crate::model::SETTINGS_SCHEMA_VERSION
            );
        }

        for case in fixture["failures"].as_array().expect("failure fixtures") {
            let error: SettingsError = serde_json::from_value(case["error"].clone())
                .expect("shared SettingsError must match Rust");
            assert_eq!(error.protocol_version, PROTOCOL_VERSION);
            assert!(error.recoverable);
        }

        for case in fixture["patchCases"].as_array().expect("patch fixtures") {
            let patch: SettingsPatch = serde_json::from_value(case["patch"].clone())
                .expect("shared SettingsPatch must match Rust");
            assert!(!patch_is_empty(&patch));
        }

        let persistence = fixture["persistenceCases"]
            .as_array()
            .expect("persistence fixtures");
        let (_, _, migrated) = PetSettings::from_persisted_value(persistence[0]["stored"].clone());
        assert!(migrated);
        let (missing_fields, _, migrated) =
            PetSettings::from_persisted_value(persistence[1]["stored"].clone());
        assert!(!migrated);
        assert!(missing_fields.sound_enabled);
        assert_eq!(missing_fields.scale, PetSettings::default().scale);
        assert!(serde_json::from_str::<serde_json::Value>(
            persistence[2]["raw"].as_str().expect("corrupt raw JSON")
        )
        .is_err());
    }
}
