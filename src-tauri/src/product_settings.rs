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
        && patch.normalized_anchor_x.is_none()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsFailure {
    InvalidPatch,
    WriteFailed,
    AutostartFailed,
    WindowPolicyFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsTransactionError<R> {
    pub failure: SettingsFailure,
    pub fallback_applied: bool,
    pub rollback_receipt: Option<R>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCommit<R> {
    pub settings: PetSettings,
    pub window_receipt: R,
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
    type WindowReceipt;

    fn set_autostart(&mut self, enabled: bool) -> Result<(), ()>;
    fn save(&mut self, settings: &PetSettings) -> Result<(), ()>;
    /// Returns the complete settings actually applied by the native adapter.
    /// The adapter may resolve a requested monitor to a currently available
    /// one; persistence and memory must commit this returned value.
    fn apply_window_policy(
        &mut self,
        settings: &PetSettings,
    ) -> Result<(PetSettings, Self::WindowReceipt), ()>;
}

pub fn transact_settings<P: SettingsTransactionPort>(
    port: &mut P,
    current: &PetSettings,
    patch: SettingsPatch,
) -> Result<SettingsCommit<P::WindowReceipt>, SettingsTransactionError<P::WindowReceipt>> {
    let autostart_changed = patch
        .autostart_enabled
        .is_some_and(|enabled| enabled != current.autostart_enabled);
    let mut staged = current.clone();
    patch.apply(&mut staged);

    let (staged, window_receipt) = match port.apply_window_policy(&staged) {
        Ok(applied) => applied,
        Err(()) => {
            let rollback = port.apply_window_policy(current).ok();
            return Err(SettingsTransactionError {
                failure: SettingsFailure::WindowPolicyFailed,
                fallback_applied: rollback.is_some(),
                rollback_receipt: rollback.map(|(_, receipt)| receipt),
            });
        }
    };
    if autostart_changed && port.set_autostart(staged.autostart_enabled).is_err() {
        let rollback = port.apply_window_policy(current).ok();
        return Err(SettingsTransactionError {
            failure: SettingsFailure::AutostartFailed,
            fallback_applied: rollback.is_some(),
            rollback_receipt: rollback.map(|(_, receipt)| receipt),
        });
    }
    if port.save(&staged).is_err() {
        let autostart = !autostart_changed || port.set_autostart(current.autostart_enabled).is_ok();
        let rollback = port.apply_window_policy(current).ok();
        return Err(SettingsTransactionError {
            failure: SettingsFailure::WriteFailed,
            fallback_applied: autostart && rollback.is_some(),
            rollback_receipt: rollback.map(|(_, receipt)| receipt),
        });
    }
    Ok(SettingsCommit {
        settings: staged,
        window_receipt,
    })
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
        calls: Vec<&'static str>,
    }

    impl SettingsTransactionPort for FakePort {
        type WindowReceipt = PetScale;

        fn set_autostart(&mut self, enabled: bool) -> Result<(), ()> {
            self.calls.push("autostart");
            self.autostart.push(enabled);
            (!self.fail_autostart).then_some(()).ok_or(())
        }
        fn save(&mut self, settings: &PetSettings) -> Result<(), ()> {
            self.calls.push("save");
            if self.fail_save {
                Err(())
            } else {
                self.saved.push(settings.clone());
                Ok(())
            }
        }
        fn apply_window_policy(
            &mut self,
            settings: &PetSettings,
        ) -> Result<(PetSettings, Self::WindowReceipt), ()> {
            self.calls.push("window");
            self.windows.push(settings.scale);
            (!self.fail_window)
                .then_some((settings.clone(), settings.scale))
                .ok_or(())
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
                rollback_receipt: Some(PetScale::Medium),
            })
        );
        assert_eq!(port.autostart, vec![true, false]);
        assert_eq!(port.windows, vec![PetScale::Large, PetScale::Medium]);
        assert_eq!(
            port.calls,
            ["window", "autostart", "save", "autostart", "window"]
        );
    }

    #[test]
    fn window_failure_never_changes_the_last_valid_file() {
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
                rollback_receipt: None,
            })
        );
        assert!(port.saved.is_empty());
        assert_eq!(port.windows, vec![PetScale::Large, PetScale::Medium]);
        assert_eq!(port.calls, ["window", "window"]);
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
        assert_eq!(next.settings.scale, PetScale::Small);
        assert_eq!(next.window_receipt, PetScale::Small);
        assert_eq!(port.saved, vec![next.settings.clone()]);
        assert_eq!(port.windows, vec![PetScale::Small]);
        assert_eq!(port.calls, ["window", "save"]);
    }

    #[test]
    fn native_monitor_resolution_is_the_value_committed_to_file_and_memory() {
        struct ResolvingPort {
            saved: Vec<PetSettings>,
        }
        impl SettingsTransactionPort for ResolvingPort {
            type WindowReceipt = String;

            fn set_autostart(&mut self, _enabled: bool) -> Result<(), ()> {
                Ok(())
            }
            fn save(&mut self, settings: &PetSettings) -> Result<(), ()> {
                self.saved.push(settings.clone());
                Ok(())
            }
            fn apply_window_policy(
                &mut self,
                settings: &PetSettings,
            ) -> Result<(PetSettings, Self::WindowReceipt), ()> {
                let mut applied = settings.clone();
                applied.home_anchor.monitor_id = Some("actual-monitor".into());
                Ok((applied, "actual-placement".into()))
            }
        }
        let mut port = ResolvingPort { saved: Vec::new() };
        let next = transact_settings(
            &mut port,
            &PetSettings::default(),
            SettingsPatch {
                monitor_id: Some(Some("disconnected-monitor".into())),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            next.settings.home_anchor.monitor_id.as_deref(),
            Some("actual-monitor")
        );
        assert_eq!(next.window_receipt, "actual-placement");
        assert_eq!(port.saved, vec![next.settings.clone()]);
    }

    #[test]
    fn failed_commit_returns_the_actual_rollback_receipt_without_rewriting_the_file() {
        struct MonitorFallbackPort {
            calls: usize,
            saved: Vec<PetSettings>,
        }
        impl SettingsTransactionPort for MonitorFallbackPort {
            type WindowReceipt = String;

            fn set_autostart(&mut self, _enabled: bool) -> Result<(), ()> {
                Ok(())
            }

            fn save(&mut self, _settings: &PetSettings) -> Result<(), ()> {
                Err(())
            }

            fn apply_window_policy(
                &mut self,
                settings: &PetSettings,
            ) -> Result<(PetSettings, Self::WindowReceipt), ()> {
                self.calls += 1;
                let mut applied = settings.clone();
                let monitor = if self.calls == 1 {
                    "requested-monitor"
                } else {
                    "fallback-monitor"
                };
                applied.home_anchor.monitor_id = Some(monitor.into());
                Ok((applied, format!("placement:{monitor}")))
            }
        }

        let current = PetSettings::default();
        let mut port = MonitorFallbackPort {
            calls: 0,
            saved: Vec::new(),
        };
        let error = transact_settings(
            &mut port,
            &current,
            SettingsPatch {
                scale: Some(PetScale::Large),
                ..Default::default()
            },
        )
        .unwrap_err();

        assert_eq!(error.failure, SettingsFailure::WriteFailed);
        assert!(error.fallback_applied);
        assert_eq!(
            error.rollback_receipt.as_deref(),
            Some("placement:fallback-monitor")
        );
        assert!(port.saved.is_empty());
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
        let find_case = |name: &str| {
            persistence
                .iter()
                .find(|case| case["name"] == name)
                .unwrap_or_else(|| panic!("missing fixture {name}"))
        };
        let (_, _, migrated) =
            PetSettings::from_persisted_value(find_case("old-v1-settings")["stored"].clone());
        assert!(migrated);
        let (missing_fields, _, migrated) = PetSettings::from_persisted_value(
            find_case("missing-and-unknown-fields")["stored"].clone(),
        );
        assert!(!migrated);
        assert!(missing_fields.sound_enabled);
        assert_eq!(missing_fields.scale, PetSettings::default().scale);
        assert!(serde_json::from_str::<serde_json::Value>(
            find_case("corrupt-json")["raw"]
                .as_str()
                .expect("corrupt raw JSON")
        )
        .is_err());
        let (v3, _, migrated) =
            PetSettings::from_persisted_value(find_case("old-v3-safe-position")["stored"].clone());
        assert!(migrated);
        let v3_case = find_case("old-v3-safe-position");
        let geometry = &v3_case["migrationGeometry"];
        let migrated_anchor = crate::home_anchor::migrate_legacy_window_position(
            v3.legacy_window_position.as_ref().expect("legacy input"),
            crate::home_anchor::HomeGeometry {
                work_width_physical: geometry["workWidthPhysical"].as_u64().unwrap() as u32,
                work_height_physical: geometry["workHeightPhysical"].as_u64().unwrap() as u32,
                pet_size_physical: geometry["petSizePhysical"].as_u64().unwrap() as u32,
                scale_factor: geometry["scaleFactor"].as_f64().unwrap(),
            },
            1,
        )
        .expect("monitor-aware migration");
        assert_eq!(
            migrated_anchor.monitor_id.as_deref(),
            v3_case["expectedHomeAnchor"]["monitorId"].as_str()
        );
        assert!(
            (migrated_anchor.normalized_anchor_x
                - v3_case["expectedHomeAnchor"]["normalizedAnchorX"]
                    .as_f64()
                    .unwrap())
            .abs()
                < 0.000_001
        );
        assert!(
            (migrated_anchor.normalized_anchor_y
                - v3_case["expectedHomeAnchor"]["normalizedAnchorY"]
                    .as_f64()
                    .unwrap())
            .abs()
                < 0.000_001
        );
        let (future, _, migrated) =
            PetSettings::from_persisted_value(find_case("future-v5-read-only")["stored"].clone());
        assert!(!migrated);
        assert_eq!(future.future_schema_version, Some(5));

        let monitor_loss = fixture["positionSemanticsCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "monitor-loss-keeps-committed-home")
            .unwrap();
        let mut committed = PetSettings::default();
        committed.home_anchor.monitor_id = monitor_loss["committedHomeMonitorId"]
            .as_str()
            .map(str::to_owned);
        let recovery_monitor = monitor_loss["recoveryMonitorId"].as_str().unwrap();
        assert_ne!(
            committed.home_anchor.monitor_id.as_deref(),
            Some(recovery_monitor)
        );
        assert_eq!(
            committed.home_anchor.monitor_id.as_deref(),
            monitor_loss["expectedCommittedHomeMonitorId"].as_str()
        );
        assert!(!monitor_loss["persist"].as_bool().unwrap());
    }
}
