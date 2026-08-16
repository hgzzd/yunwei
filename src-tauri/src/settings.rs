use crate::model::PetSettings;
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsRecovery {
    Clean,
    DefaultedMissing,
    MigratedLegacy,
    NormalizedInvalid,
    RecoveredCorrupt,
    RecoveredUnreadable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsLoad {
    pub settings: PetSettings,
    pub recovery: SettingsRecovery,
}

#[derive(Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(app_data_dir: PathBuf) -> Self {
        Self {
            path: app_data_dir.join("settings.json"),
        }
    }

    #[cfg(test)]
    fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> io::Result<PetSettings> {
        Ok(self.load_with_recovery()?.settings)
    }

    pub fn load_with_recovery(&self) -> io::Result<SettingsLoad> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(SettingsLoad {
                    settings: PetSettings::default(),
                    recovery: SettingsRecovery::DefaultedMissing,
                });
            }
            Err(_) => {
                return Ok(SettingsLoad {
                    settings: PetSettings::default(),
                    recovery: SettingsRecovery::RecoveredUnreadable,
                });
            }
        };

        let value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => {
                return Ok(SettingsLoad {
                    settings: PetSettings::default(),
                    recovery: SettingsRecovery::RecoveredCorrupt,
                });
            }
        };
        let (settings, normalized_invalid, migrated_legacy) =
            PetSettings::from_persisted_value(value);
        let recovery = if migrated_legacy {
            SettingsRecovery::MigratedLegacy
        } else if normalized_invalid {
            SettingsRecovery::NormalizedInvalid
        } else {
            SettingsRecovery::Clean
        };
        Ok(SettingsLoad { settings, recovery })
    }

    pub fn save(&self, settings: &PetSettings) -> io::Result<()> {
        self.save_with_replacer(settings, replace_file)
    }

    fn save_with_replacer<F>(&self, settings: &PetSettings, replace: F) -> io::Result<()>
    where
        F: FnOnce(&Path, &Path) -> io::Result<()>,
    {
        if settings.legacy_window_position.is_some() {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "legacy window position requires monitor-aware home-anchor migration",
            ));
        }
        if settings.future_schema_version.is_some() {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "future settings schema is read-only to this application version",
            ));
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }

        let contents = serde_json::to_vec_pretty(settings)
            .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
        let temporary = self.path.with_extension("json.tmp");
        let write_result = (|| {
            // Windows replacement APIs require the replacement file handle to be
            // closed before it can atomically take the destination's place.
            // Keep the write and sync in their own scope so the handle is dropped
            // before invoking the platform-specific replacer.
            {
                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(&temporary)?;
                file.write_all(&contents)?;
                file.sync_all()?;
            }
            replace(&temporary, &self.path)
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        write_result
    }
}

#[cfg(not(target_os = "windows"))]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(target_os = "windows")]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;

    #[link(name = "Kernel32")]
    extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    let destination_exists = destination.exists();
    let source = wide(source);
    let destination = wide(destination);
    let succeeded = unsafe {
        if destination_exists {
            ReplaceFileW(
                destination.as_ptr(),
                source.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } else {
            MoveFileExW(
                source.as_ptr(),
                destination.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
    };
    if succeeded == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PetScale, SETTINGS_SCHEMA_VERSION};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_store(name: &str) -> SettingsStore {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        SettingsStore::at(std::env::temp_dir().join(format!(
            "yunweishou-{name}-{}-{unique}.json",
            std::process::id()
        )))
    }

    #[test]
    fn missing_file_uses_defaults() {
        let store = temporary_store("missing");
        assert_eq!(store.load().unwrap(), PetSettings::default());
    }

    #[test]
    fn corrupt_file_falls_back_without_panicking() {
        let store = temporary_store("corrupt");
        fs::write(&store.path, b"not json").unwrap();
        assert_eq!(store.load().unwrap(), PetSettings::default());
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn round_trip_and_migration_normalize_values() {
        let store = temporary_store("round-trip");
        fs::write(
            &store.path,
            br#"{"schemaVersion":0,"scale":"large","normalizedX":2.5,"tutorialStep":9}"#,
        )
        .unwrap();

        let loaded = store.load().unwrap();
        assert_eq!(loaded.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(loaded.scale, PetScale::Large);
        assert_eq!(loaded.home_anchor.normalized_anchor_x, 0.86);
        assert!(loaded.legacy_window_position.is_some());
        assert_eq!(loaded.tutorial_step, 3);
        let error = store.save(&loaded).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn pending_monitor_aware_migration_cannot_be_serialized_as_a_default_home() {
        let store = temporary_store("pending-home-migration");
        let mut settings = PetSettings::default();
        settings.legacy_window_position = Some(crate::model::LegacyWindowPosition {
            monitor_id: Some("secondary".into()),
            normalized_x: 0.25,
            normalized_y: 0.75,
        });

        let error = store.save(&settings).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(!store.path.exists());
    }

    #[test]
    fn future_schema_is_never_overwritten_by_this_older_binary() {
        let store = temporary_store("future-schema");
        fs::write(
            &store.path,
            br#"{"schemaVersion":5,"soundEnabled":true,"futureField":"keep-me"}"#,
        )
        .unwrap();
        let before = fs::read(&store.path).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.future_schema_version, Some(5));

        let error = store.save(&loaded).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(fs::read(&store.path).unwrap(), before);
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn v1_settings_are_loaded_as_an_explicit_pending_v4_anchor_migration() {
        let store = temporary_store("v1-migration");
        fs::write(
            &store.path,
            br#"{"schemaVersion":1,"scale":"large","soundEnabled":true,"monitorId":"legacy","normalizedX":0.42,"futureField":{"ignored":true}}"#,
        )
        .unwrap();

        let loaded = store.load_with_recovery().unwrap();
        assert_eq!(loaded.recovery, SettingsRecovery::MigratedLegacy);
        assert_eq!(loaded.settings.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(
            loaded
                .settings
                .legacy_window_position
                .as_ref()
                .and_then(|legacy| legacy.monitor_id.as_deref()),
            Some("legacy")
        );
        assert_eq!(
            loaded
                .settings
                .legacy_window_position
                .as_ref()
                .unwrap()
                .normalized_x,
            0.42
        );
        assert_eq!(loaded.settings.scale, PetScale::Large);
        assert!(loaded.settings.sound_enabled);
        let serialized = serde_json::to_value(&loaded.settings).unwrap();
        assert!(serialized.get("monitorId").is_none());
        assert!(serialized.get("normalizedX").is_none());
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn invalid_individual_values_are_normalized_without_losing_valid_fields() {
        let store = temporary_store("invalid-values");
        fs::write(
            &store.path,
            br#"{"schemaVersion":3,"scale":"enormous","soundEnabled":true,"safePosition":{"monitorId":"  ","normalizedX":4.0,"normalizedY":-2.0,"footingPreference":"desktopWorkArea"},"speechFrequency":"often"}"#,
        )
        .unwrap();

        let loaded = store.load_with_recovery().unwrap();
        assert_eq!(loaded.recovery, SettingsRecovery::MigratedLegacy);
        assert_eq!(loaded.settings.scale, PetScale::Medium);
        assert!(loaded.settings.sound_enabled);
        assert_eq!(loaded.settings.home_anchor.monitor_id, None);
        assert!(loaded.settings.legacy_window_position.is_some());
        assert_eq!(
            loaded.settings.speech_frequency,
            crate::model::SpeechFrequency::Default
        );
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn corrupt_json_reports_recovery_without_exposing_a_path() {
        let store = temporary_store("corrupt-status");
        fs::write(&store.path, b"{broken").unwrap();
        let loaded = store.load_with_recovery().unwrap();
        assert_eq!(loaded.settings, PetSettings::default());
        assert_eq!(loaded.recovery, SettingsRecovery::RecoveredCorrupt);
        assert!(!format!("{:?}", loaded.recovery)
            .contains(std::env::temp_dir().to_string_lossy().as_ref()));
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn unreadable_settings_path_degrades_to_defaults_instead_of_blocking_startup() {
        let store = temporary_store("unreadable");
        fs::create_dir(&store.path).unwrap();
        let loaded = store.load_with_recovery().unwrap();
        assert_eq!(loaded.settings, PetSettings::default());
        assert_eq!(loaded.recovery, SettingsRecovery::RecoveredUnreadable);
        fs::remove_dir(store.path).unwrap();
    }

    #[test]
    fn failed_atomic_replace_preserves_the_last_valid_settings() {
        let store = temporary_store("atomic-failure");
        let first = PetSettings::default();
        store.save(&first).unwrap();
        let mut second = first.clone();
        second.sound_enabled = true;

        let error = store
            .save_with_replacer(&second, |_source, _destination| {
                Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "injected replace failure",
                ))
            })
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert_eq!(store.load().unwrap(), first);
        assert!(!store.path.with_extension("json.tmp").exists());
        let _ = fs::remove_file(store.path);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_replaces_an_existing_settings_file_after_closing_the_temporary_writer() {
        let store = temporary_store("windows-atomic-replace");
        let first = PetSettings::default();
        store.save(&first).unwrap();
        let mut second = first.clone();
        second.sound_enabled = true;

        store.save(&second).unwrap();

        assert_eq!(store.load().unwrap(), second);
        assert!(!store.path.with_extension("json.tmp").exists());
        let _ = fs::remove_file(store.path);
    }
}
