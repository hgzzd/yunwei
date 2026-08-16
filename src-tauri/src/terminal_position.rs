use crate::model::WorldPoint;

pub(crate) trait TerminalPositionPort {
    fn apply(&mut self, position: &WorldPoint) -> Result<(), ()>;
    fn hide(&mut self) -> Result<(), ()>;
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TerminalPositionOutcome {
    Applied(WorldPoint),
    Recovered(WorldPoint),
    Hidden,
    Unrecoverable,
}

pub(crate) fn settle_terminal_position(
    port: &mut impl TerminalPositionPort,
    target: &WorldPoint,
    origin: &WorldPoint,
) -> TerminalPositionOutcome {
    if port.apply(target).is_ok() {
        TerminalPositionOutcome::Applied(target.clone())
    } else if port.apply(origin).is_ok() {
        TerminalPositionOutcome::Recovered(origin.clone())
    } else if port.hide().is_ok() {
        TerminalPositionOutcome::Hidden
    } else {
        TerminalPositionOutcome::Unrecoverable
    }
}

#[cfg(test)]
mod tests {
    use super::{settle_terminal_position, TerminalPositionOutcome, TerminalPositionPort};
    use crate::model::WorldPoint;

    struct FakePort {
        results: Vec<Result<(), ()>>,
        applied: Vec<WorldPoint>,
        hide_result: Result<(), ()>,
        hide_attempted: bool,
    }

    impl TerminalPositionPort for FakePort {
        fn apply(&mut self, position: &WorldPoint) -> Result<(), ()> {
            self.applied.push(position.clone());
            self.results.remove(0)
        }

        fn hide(&mut self) -> Result<(), ()> {
            self.hide_attempted = true;
            self.hide_result
        }
    }

    fn result(value: &serde_json::Value) -> Result<(), ()> {
        (value == "applied").then_some(()).ok_or(())
    }

    fn fixture_case(name: &str) -> serde_json::Value {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/activity-interaction-v3.json"
        ))
        .unwrap();
        fixture["pointerSession"]["adversarialCases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == name)
            .unwrap()
            .clone()
    }

    fn points(case: &serde_json::Value) -> (WorldPoint, WorldPoint) {
        let old = case["oldPosition"].as_array().unwrap();
        let provisional = case["provisionalPosition"].as_array().unwrap();
        (
            WorldPoint::new(
                "primary",
                old[0].as_f64().unwrap(),
                old[1].as_f64().unwrap(),
            ),
            WorldPoint::new(
                "primary",
                provisional[0].as_f64().unwrap(),
                provisional[1].as_f64().unwrap(),
            ),
        )
    }

    #[test]
    fn fixture_drives_failed_target_and_successful_origin_compensation() {
        let case = fixture_case("terminal-window-failure");
        let (origin, target) = points(&case);
        let mut port = FakePort {
            results: vec![
                result(&case["targetResult"]),
                result(&case["compensationResult"]),
            ],
            applied: Vec::new(),
            hide_result: result(&case["hideResult"]),
            hide_attempted: false,
        };

        let outcome = settle_terminal_position(&mut port, &target, &origin);

        assert_eq!(outcome, TerminalPositionOutcome::Recovered(origin.clone()));
        assert_eq!(port.applied, vec![target, origin]);
        assert_eq!(case["expectedPersist"], false);
        assert_eq!(port.hide_attempted, case["expectedHiddenClaim"] == true);
    }

    #[test]
    fn fixture_drives_failed_compensation_to_confirmed_hide() {
        let case = fixture_case("terminal-compensation-failure");
        let (origin, target) = points(&case);
        let mut port = FakePort {
            results: vec![
                result(&case["targetResult"]),
                result(&case["compensationResult"]),
            ],
            applied: Vec::new(),
            hide_result: result(&case["hideResult"]),
            hide_attempted: false,
        };

        assert_eq!(
            settle_terminal_position(&mut port, &target, &origin),
            TerminalPositionOutcome::Hidden
        );
        assert_eq!(port.applied, vec![target, origin]);
        assert_eq!(port.hide_attempted, case["expectedHiddenClaim"] == true);
    }

    #[test]
    fn fixture_drives_hide_failure_without_false_hidden_claim() {
        let case = fixture_case("terminal-hide-failure");
        let (origin, target) = points(&case);
        let mut port = FakePort {
            results: vec![
                result(&case["targetResult"]),
                result(&case["compensationResult"]),
            ],
            applied: Vec::new(),
            hide_result: result(&case["hideResult"]),
            hide_attempted: false,
        };

        assert_eq!(
            settle_terminal_position(&mut port, &target, &origin),
            TerminalPositionOutcome::Unrecoverable
        );
        assert!(port.hide_attempted);
        assert_eq!(case["expectedHiddenClaim"], false);
    }
}
