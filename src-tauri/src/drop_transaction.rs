use crate::model::{PetSettings, WorldPoint};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DropPlacement {
    pub position: WorldPoint,
    pub pet_size_physical: u32,
}

pub(crate) trait DropTransactionPort {
    fn apply_placement(&mut self, placement: &DropPlacement) -> Result<(), ()>;
    fn persist(&mut self, settings: &PetSettings) -> Result<(), ()>;
    fn hide(&mut self) -> Result<(), ()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropFailure {
    ApplyTarget,
    Persist,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DropTransactionOutcome {
    Committed(WorldPoint),
    Recovered {
        position: WorldPoint,
        failure: DropFailure,
    },
    Hidden(DropFailure),
    Unrecoverable(DropFailure),
}

pub(crate) fn execute_fixed_drop(
    port: &mut impl DropTransactionPort,
    candidate: &PetSettings,
    target: &DropPlacement,
    origin: &DropPlacement,
) -> DropTransactionOutcome {
    if port.apply_placement(target).is_err() {
        return recover(port, origin, DropFailure::ApplyTarget);
    }
    if port.persist(candidate).is_err() {
        return recover(port, origin, DropFailure::Persist);
    }
    DropTransactionOutcome::Committed(target.position.clone())
}

pub(crate) fn execute_transient_drop(
    port: &mut impl DropTransactionPort,
    target: &DropPlacement,
    origin: &DropPlacement,
) -> DropTransactionOutcome {
    if port.apply_placement(target).is_ok() {
        DropTransactionOutcome::Committed(target.position.clone())
    } else {
        recover(port, origin, DropFailure::ApplyTarget)
    }
}

fn recover(
    port: &mut impl DropTransactionPort,
    origin: &DropPlacement,
    failure: DropFailure,
) -> DropTransactionOutcome {
    if port.apply_placement(origin).is_ok() {
        DropTransactionOutcome::Recovered {
            position: origin.position.clone(),
            failure,
        }
    } else if port.hide().is_ok() {
        DropTransactionOutcome::Hidden(failure)
    } else {
        DropTransactionOutcome::Unrecoverable(failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakePort {
        apply_results: Vec<Result<(), ()>>,
        persist_result: Result<(), ()>,
        hide_result: Result<(), ()>,
        calls: Vec<&'static str>,
        placements: Vec<DropPlacement>,
    }

    impl DropTransactionPort for FakePort {
        fn apply_placement(&mut self, placement: &DropPlacement) -> Result<(), ()> {
            self.calls.push("apply");
            self.placements.push(placement.clone());
            self.apply_results.remove(0)
        }

        fn persist(&mut self, _settings: &PetSettings) -> Result<(), ()> {
            self.calls.push("persist");
            self.persist_result
        }

        fn hide(&mut self) -> Result<(), ()> {
            self.calls.push("hide");
            self.hide_result
        }
    }

    fn point(x: f64) -> WorldPoint {
        WorldPoint::new("primary", x, 400.0)
    }

    fn placement(x: f64, size: u32) -> DropPlacement {
        DropPlacement {
            position: point(x),
            pet_size_physical: size,
        }
    }

    #[test]
    fn file_replace_is_the_commit_point_between_provisional_and_committed_home() {
        let mut port = FakePort {
            apply_results: vec![Ok(())],
            persist_result: Ok(()),
            hide_result: Ok(()),
            calls: Vec::new(),
            placements: Vec::new(),
        };
        let outcome = execute_fixed_drop(
            &mut port,
            &PetSettings::default(),
            &placement(180.0, 270),
            &placement(100.0, 180),
        );

        assert_eq!(outcome, DropTransactionOutcome::Committed(point(180.0)));
        assert_eq!(port.calls, ["apply", "persist"]);
        assert_eq!(port.placements[0].pet_size_physical, 270);
    }

    #[test]
    fn persistence_failure_compensates_to_origin_without_committing_memory() {
        let mut port = FakePort {
            apply_results: vec![Ok(()), Ok(())],
            persist_result: Err(()),
            hide_result: Ok(()),
            calls: Vec::new(),
            placements: Vec::new(),
        };
        let outcome = execute_fixed_drop(
            &mut port,
            &PetSettings::default(),
            &placement(180.0, 270),
            &placement(100.0, 180),
        );

        assert_eq!(
            outcome,
            DropTransactionOutcome::Recovered {
                position: point(100.0),
                failure: DropFailure::Persist,
            }
        );
        assert_eq!(port.calls, ["apply", "persist", "apply"]);
        assert_eq!(port.placements[1].pet_size_physical, 180);
    }

    #[test]
    fn failed_persistence_compensation_requires_confirmed_hide() {
        let mut port = FakePort {
            apply_results: vec![Ok(()), Err(())],
            persist_result: Err(()),
            hide_result: Ok(()),
            calls: Vec::new(),
            placements: Vec::new(),
        };
        assert_eq!(
            execute_fixed_drop(
                &mut port,
                &PetSettings::default(),
                &placement(180.0, 270),
                &placement(100.0, 180),
            ),
            DropTransactionOutcome::Hidden(DropFailure::Persist)
        );
        assert_eq!(port.calls, ["apply", "persist", "apply", "hide"]);
    }

    #[test]
    fn target_failure_never_attempts_persistence() {
        let mut port = FakePort {
            apply_results: vec![Err(()), Ok(())],
            persist_result: Ok(()),
            hide_result: Ok(()),
            calls: Vec::new(),
            placements: Vec::new(),
        };
        assert_eq!(
            execute_fixed_drop(
                &mut port,
                &PetSettings::default(),
                &placement(180.0, 270),
                &placement(100.0, 180),
            ),
            DropTransactionOutcome::Recovered {
                position: point(100.0),
                failure: DropFailure::ApplyTarget,
            }
        );
        assert_eq!(port.calls, ["apply", "apply"]);
    }

    #[test]
    fn follow_drop_applies_position_without_persisting_home() {
        let mut port = FakePort {
            apply_results: vec![Ok(())],
            persist_result: Err(()),
            hide_result: Ok(()),
            calls: Vec::new(),
            placements: Vec::new(),
        };
        assert_eq!(
            execute_transient_drop(&mut port, &placement(180.0, 270), &placement(100.0, 180),),
            DropTransactionOutcome::Committed(point(180.0))
        );
        assert_eq!(port.calls, ["apply"]);
    }

    #[test]
    fn shared_fixture_drives_the_drop_commit_and_compensation_reducer() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m4-productization.json"
        ))
        .expect("M4 fixture parses");

        for case in fixture["dropTransactionCases"]
            .as_array()
            .expect("drop transaction cases")
        {
            let booleans = case["applyResults"]
                .as_array()
                .expect("apply results")
                .iter()
                .map(|value| value.as_bool().expect("boolean apply result"))
                .map(|success| success.then_some(()).ok_or(()))
                .collect();
            let mut port = FakePort {
                apply_results: booleans,
                persist_result: case["persistResult"]
                    .as_bool()
                    .expect("persist result")
                    .then_some(())
                    .ok_or(()),
                hide_result: case["hideResult"]
                    .as_bool()
                    .expect("hide result")
                    .then_some(())
                    .ok_or(()),
                calls: Vec::new(),
                placements: Vec::new(),
            };
            let outcome = execute_fixed_drop(
                &mut port,
                &PetSettings::default(),
                &placement(180.0, 270),
                &placement(100.0, 180),
            );
            let outcome_name = match outcome {
                DropTransactionOutcome::Committed(_) => "committed",
                DropTransactionOutcome::Recovered {
                    failure: DropFailure::Persist,
                    ..
                } => "recoveredPersist",
                DropTransactionOutcome::Recovered {
                    failure: DropFailure::ApplyTarget,
                    ..
                } => "recoveredApplyTarget",
                DropTransactionOutcome::Hidden(DropFailure::Persist) => "hiddenPersist",
                DropTransactionOutcome::Hidden(DropFailure::ApplyTarget) => "hiddenApplyTarget",
                DropTransactionOutcome::Unrecoverable(DropFailure::Persist) => {
                    "unrecoverablePersist"
                }
                DropTransactionOutcome::Unrecoverable(DropFailure::ApplyTarget) => {
                    "unrecoverableApplyTarget"
                }
            };
            assert_eq!(outcome_name, case["expectedOutcome"], "{}", case["name"]);
            let expected_calls = case["expectedCalls"]
                .as_array()
                .expect("expected calls")
                .iter()
                .map(|value| value.as_str().expect("call name"))
                .collect::<Vec<_>>();
            assert_eq!(port.calls, expected_calls, "{}", case["name"]);
        }
    }
}
