use crate::model::{Footing, WorldPoint};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FollowOffset {
    pub footing_epoch: u64,
    pub transient_footing: Footing,
    pub dx_logical: f64,
    pub dy_logical: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FollowPositionState {
    authoritative_footing: Option<Footing>,
    footing_epoch: u64,
    offset: Option<FollowOffset>,
}

impl FollowPositionState {
    pub(crate) fn observe_authoritative_footing(&mut self, footing: &Footing) -> bool {
        if self.authoritative_footing.as_ref() == Some(footing) {
            return false;
        }
        self.authoritative_footing = Some(footing.clone());
        self.footing_epoch = self.footing_epoch.wrapping_add(1).max(1);
        self.offset = None;
        true
    }

    pub(crate) fn commit_drop(&mut self, footing: Footing, position: WorldPoint) {
        let reference_x = (footing.min_x_logical + footing.max_x_logical) / 2.0;
        self.offset = Some(FollowOffset {
            footing_epoch: self.footing_epoch,
            dx_logical: position.x_logical - reference_x,
            dy_logical: position.y_logical - footing.top_y_logical,
            transient_footing: footing,
        });
    }

    pub(crate) fn active_offset(&self) -> Option<&FollowOffset> {
        self.offset
            .as_ref()
            .filter(|offset| offset.footing_epoch == self.footing_epoch)
    }

    pub(crate) fn resolve_position(&self) -> Option<WorldPoint> {
        let offset = self.active_offset()?;
        let footing = &offset.transient_footing;
        let reference_x = (footing.min_x_logical + footing.max_x_logical) / 2.0;
        Some(WorldPoint::new(
            footing.monitor_id.clone(),
            (reference_x + offset.dx_logical).clamp(footing.min_x_logical, footing.max_x_logical),
            footing.top_y_logical + offset.dy_logical,
        ))
    }

    pub(crate) fn clear(&mut self) {
        self.offset = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FootingSource;

    fn footing(id: &str, top: f64) -> Footing {
        Footing {
            id: id.into(),
            monitor_id: "primary".into(),
            top_y_logical: top,
            min_x_logical: 0.0,
            max_x_logical: 500.0,
            source: FootingSource::DesktopWorkArea,
        }
    }

    #[test]
    fn identical_environment_poll_preserves_transient_follow_drop() {
        let authoritative = footing("desktop", 400.0);
        let mut state = FollowPositionState::default();
        state.observe_authoritative_footing(&authoritative);
        state.commit_drop(
            footing("temporary", 300.0),
            WorldPoint::new("primary", 200.0, 300.0),
        );

        assert!(!state.observe_authoritative_footing(&authoritative));
        assert_eq!(state.resolve_position().unwrap().y_logical, 300.0);
    }

    #[test]
    fn semantic_footing_change_expires_transient_follow_drop() {
        let mut state = FollowPositionState::default();
        state.observe_authoritative_footing(&footing("desktop", 400.0));
        state.commit_drop(
            footing("temporary", 300.0),
            WorldPoint::new("primary", 200.0, 300.0),
        );

        assert!(state.observe_authoritative_footing(&footing("window", 250.0)));
        assert!(state.active_offset().is_none());
    }

    #[test]
    fn relative_offset_is_reapplied_when_the_transient_footing_geometry_moves() {
        let mut state = FollowPositionState::default();
        state.observe_authoritative_footing(&footing("desktop", 400.0));
        state.commit_drop(
            footing("temporary", 300.0),
            WorldPoint::new("primary", 200.0, 315.0),
        );
        let offset = state.offset.as_mut().unwrap();
        offset.transient_footing.min_x_logical = 100.0;
        offset.transient_footing.max_x_logical = 600.0;
        offset.transient_footing.top_y_logical = 350.0;

        let resolved = state.resolve_position().unwrap();
        assert_eq!(resolved.x_logical, 300.0);
        assert_eq!(resolved.y_logical, 365.0);
    }

    #[test]
    fn shared_fixture_drives_follow_offset_epoch_semantics() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m4-productization.json"
        ))
        .expect("M4 fixture parses");
        for case in fixture["positionSemanticsCases"]
            .as_array()
            .expect("position semantics")
            .iter()
            .filter(|case| case["name"].as_str().unwrap().contains("footing-epoch"))
        {
            let mut initial = footing(case["initialFootingId"].as_str().unwrap(), 400.0);
            initial.id = case["initialFootingId"].as_str().unwrap().into();
            let mut next = initial.clone();
            next.id = case["nextFootingId"].as_str().unwrap().into();
            if next.id.contains("foreground") {
                next.top_y_logical = 250.0;
            }
            let mut state = FollowPositionState::default();
            state.observe_authoritative_footing(&initial);
            state.commit_drop(
                footing("temporary", 300.0),
                WorldPoint::new("primary", 200.0, 300.0),
            );

            state.observe_authoritative_footing(&next);

            assert_eq!(
                state.active_offset().is_some(),
                case["expectedOffsetActive"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
}
