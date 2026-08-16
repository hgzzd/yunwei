use crate::{
    model::WorldPoint,
    runtime_core::{RuntimeEffect, RuntimeEvent},
};

pub(crate) trait WindowMotionPort {
    type Error;

    fn apply_position(&mut self, position: &WorldPoint) -> Result<WorldPoint, Self::Error>;
}

pub(crate) fn execute_window_motion<P: WindowMotionPort>(
    port: &mut P,
    effect: RuntimeEffect,
) -> RuntimeEvent {
    let RuntimeEffect::ApplyWindowPosition {
        operation_id,
        plan_sequence,
        position,
        ..
    } = effect;
    match port.apply_position(&position) {
        Ok(applied_position) => RuntimeEvent::WindowPositionApplied {
            operation_id,
            plan_sequence,
            position: applied_position,
        },
        Err(_) => RuntimeEvent::WindowPositionFailed {
            operation_id,
            plan_sequence,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{execute_window_motion, WindowMotionPort};
    use crate::{
        model::WorldPoint,
        runtime_core::{RuntimeEffect, RuntimeEvent},
    };

    #[derive(Default)]
    struct FakeWindowMotionPort {
        applied: Vec<WorldPoint>,
    }

    impl WindowMotionPort for FakeWindowMotionPort {
        type Error = &'static str;

        fn apply_position(&mut self, position: &WorldPoint) -> Result<WorldPoint, Self::Error> {
            self.applied.push(position.clone());
            Ok(position.clone())
        }
    }

    #[test]
    fn midpoint_effect_is_applied_by_the_native_window_adapter() {
        let midpoint = WorldPoint::new("primary", 150.0, 400.0);
        let effect = RuntimeEffect::ApplyWindowPosition {
            operation_id: 9,
            plan_id: 4,
            plan_sequence: 7,
            motion_kind: crate::model::MotionKind::Walk,
            terminal: false,
            position: midpoint.clone(),
        };
        let mut port = FakeWindowMotionPort::default();

        let result = execute_window_motion(&mut port, effect);

        assert_eq!(port.applied, vec![midpoint.clone()]);
        assert_eq!(
            result,
            RuntimeEvent::WindowPositionApplied {
                operation_id: 9,
                plan_sequence: 7,
                position: midpoint,
            }
        );
    }
}
