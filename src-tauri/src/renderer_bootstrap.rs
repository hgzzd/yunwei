pub(crate) trait RendererBootstrapPort {
    type Placement;

    fn suppress_input(&mut self) -> Result<(), ()>;
    fn show_without_focus(&mut self) -> Result<(), ()>;
    fn restore_authoritative(&mut self, placement: &Self::Placement) -> Result<(), ()>;
    fn apply_input_policy(&mut self) -> Result<(), ()>;
    fn hide(&mut self) -> Result<(), ()>;
}

pub(crate) fn activate_transparent_renderer<P: RendererBootstrapPort>(
    port: &mut P,
    placement: &P::Placement,
) -> Result<(), ()> {
    let result = port
        .suppress_input()
        .and_then(|()| port.restore_authoritative(placement))
        .and_then(|()| port.show_without_focus());
    if result.is_err() {
        let _ = port.hide();
    }
    result
}

pub(crate) fn commit_renderer_ready<P: RendererBootstrapPort>(
    port: &mut P,
    placement: &P::Placement,
) -> Result<(), ()> {
    let result = port
        .restore_authoritative(placement)
        .and_then(|()| port.apply_input_policy());
    if result.is_err() {
        let _ = port.hide();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakePort {
        calls: Vec<&'static str>,
        fail: Option<&'static str>,
    }

    impl FakePort {
        fn call(&mut self, name: &'static str) -> Result<(), ()> {
            self.calls.push(name);
            (self.fail != Some(name)).then_some(()).ok_or(())
        }
    }

    impl RendererBootstrapPort for FakePort {
        type Placement = u64;

        fn suppress_input(&mut self) -> Result<(), ()> {
            self.call("suppress")
        }
        fn show_without_focus(&mut self) -> Result<(), ()> {
            self.call("show")
        }
        fn restore_authoritative(&mut self, _placement: &Self::Placement) -> Result<(), ()> {
            self.call("restore")
        }
        fn apply_input_policy(&mut self) -> Result<(), ()> {
            self.call("inputPolicy")
        }
        fn hide(&mut self) -> Result<(), ()> {
            self.call("hide")
        }
    }

    #[test]
    fn transparent_renderer_is_activated_at_authoritative_position_without_accepting_input() {
        let mut port = FakePort::default();

        assert_eq!(activate_transparent_renderer(&mut port, &7), Ok(()));
        assert_eq!(port.calls, ["suppress", "restore", "show"]);
    }

    #[test]
    fn renderer_is_restored_before_its_input_policy_and_failure_hides_it() {
        let mut success = FakePort::default();
        assert_eq!(commit_renderer_ready(&mut success, &7), Ok(()));
        assert_eq!(success.calls, ["restore", "inputPolicy"]);

        let mut failed = FakePort {
            fail: Some("restore"),
            ..FakePort::default()
        };
        assert_eq!(commit_renderer_ready(&mut failed, &7), Err(()));
        assert_eq!(failed.calls, ["restore", "hide"]);
    }
}
