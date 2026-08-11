#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleError {
    AutostartUnavailable,
}

pub trait AutostartPort {
    fn is_enabled(&mut self) -> Result<bool, ()>;
    fn set_enabled(&mut self, enabled: bool) -> Result<(), ()>;
}

pub fn apply_autostart(port: &mut impl AutostartPort, enabled: bool) -> Result<(), LifecycleError> {
    let currently_enabled = port
        .is_enabled()
        .map_err(|()| LifecycleError::AutostartUnavailable)?;
    if currently_enabled == enabled {
        return Ok(());
    }
    port.set_enabled(enabled)
        .map_err(|()| LifecycleError::AutostartUnavailable)
}

pub trait InstanceWindowPort {
    fn show_pet(&mut self) -> Result<(), ()>;
    fn focus_settings_if_open(&mut self) -> Result<(), ()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationStatus {
    Activated,
    Degraded,
}

pub fn activate_existing_instance(port: &mut impl InstanceWindowPort) -> ActivationStatus {
    let pet = port.show_pet();
    let settings = port.focus_settings_if_open();
    if pet.is_ok() && settings.is_ok() {
        ActivationStatus::Activated
    } else {
        ActivationStatus::Degraded
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceStatus {
    Ready,
    FallbackAssets,
}

pub fn startup_resource_status(required_assets_available: bool) -> ResourceStatus {
    if required_assets_available {
        ResourceStatus::Ready
    } else {
        ResourceStatus::FallbackAssets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeAutostart {
        fail: bool,
        enabled: bool,
        queries: usize,
        writes: usize,
    }

    impl AutostartPort for FakeAutostart {
        fn is_enabled(&mut self) -> Result<bool, ()> {
            self.queries += 1;
            if self.fail {
                Err(())
            } else {
                Ok(self.enabled)
            }
        }

        fn set_enabled(&mut self, enabled: bool) -> Result<(), ()> {
            self.writes += 1;
            if self.fail {
                Err(())
            } else {
                self.enabled = enabled;
                Ok(())
            }
        }
    }

    #[derive(Default)]
    struct FakeWindows {
        fail: bool,
        shown: usize,
        settings_focused: usize,
    }

    impl InstanceWindowPort for FakeWindows {
        fn show_pet(&mut self) -> Result<(), ()> {
            self.shown += 1;
            (!self.fail).then_some(()).ok_or(())
        }

        fn focus_settings_if_open(&mut self) -> Result<(), ()> {
            self.settings_focused += 1;
            (!self.fail).then_some(()).ok_or(())
        }
    }

    #[test]
    fn fake_autostart_success_and_failure_are_explicit() {
        let mut success = FakeAutostart::default();
        assert_eq!(apply_autostart(&mut success, true), Ok(()));
        assert!(success.enabled);
        assert_eq!((success.queries, success.writes), (1, 1));

        let mut failure = FakeAutostart {
            fail: true,
            ..Default::default()
        };
        assert_eq!(
            apply_autostart(&mut failure, true),
            Err(LifecycleError::AutostartUnavailable)
        );
        assert!(!failure.enabled);
    }

    #[test]
    fn disabled_autostart_that_is_already_absent_is_not_written_or_degraded() {
        let mut autostart = FakeAutostart::default();

        assert_eq!(apply_autostart(&mut autostart, false), Ok(()));
        assert_eq!((autostart.queries, autostart.writes), (1, 0));
    }

    #[test]
    fn autostart_reconciles_only_when_the_os_state_differs() {
        let mut disabled = FakeAutostart {
            enabled: true,
            ..Default::default()
        };
        assert_eq!(apply_autostart(&mut disabled, false), Ok(()));
        assert!(!disabled.enabled);
        assert_eq!((disabled.queries, disabled.writes), (1, 1));

        let mut enabled = FakeAutostart::default();
        assert_eq!(apply_autostart(&mut enabled, true), Ok(()));
        assert!(enabled.enabled);
        assert_eq!((enabled.queries, enabled.writes), (1, 1));
    }

    #[test]
    fn second_instance_activates_existing_windows_and_degrades_safely() {
        let mut success = FakeWindows::default();
        assert_eq!(
            activate_existing_instance(&mut success),
            ActivationStatus::Activated
        );
        assert_eq!((success.shown, success.settings_focused), (1, 1));

        let mut failure = FakeWindows {
            fail: true,
            ..Default::default()
        };
        assert_eq!(
            activate_existing_instance(&mut failure),
            ActivationStatus::Degraded
        );
        assert_eq!((failure.shown, failure.settings_focused), (1, 1));
    }

    #[test]
    fn resource_failure_selects_local_fallback_without_blocking_startup() {
        assert_eq!(startup_resource_status(true), ResourceStatus::Ready);
        assert_eq!(
            startup_resource_status(false),
            ResourceStatus::FallbackAssets
        );
    }
}
