use crate::model::{HomeAnchor, LegacyWindowPosition, WorldPoint};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HomeGeometry {
    pub work_width_physical: u32,
    pub work_height_physical: u32,
    pub pet_size_physical: u32,
    pub scale_factor: f64,
}

impl HomeGeometry {
    fn valid(self) -> bool {
        self.work_width_physical > 0
            && self.work_height_physical > 0
            && self.pet_size_physical > 0
            && self.scale_factor.is_finite()
            && self.scale_factor > 0.0
    }
}

pub(crate) fn migrate_legacy_window_position(
    legacy: &LegacyWindowPosition,
    geometry: HomeGeometry,
    now_ms: u64,
) -> Option<HomeAnchor> {
    if !geometry.valid() {
        return None;
    }
    let width = f64::from(geometry.work_width_physical);
    let height = f64::from(geometry.work_height_physical);
    let pet = f64::from(geometry.pet_size_physical);
    let left = (width - pet).max(0.0) * legacy.normalized_x.clamp(0.0, 1.0);
    let top = (height - pet).max(0.0) * legacy.normalized_y.clamp(0.0, 1.0);
    Some(HomeAnchor {
        monitor_id: legacy.monitor_id.clone(),
        normalized_anchor_x: ((left + pet / 2.0) / width).clamp(0.0, 1.0),
        normalized_anchor_y: ((top + pet) / height).clamp(0.0, 1.0),
        last_known_good_at_ms: now_ms,
        ..HomeAnchor::default()
    })
}

pub(crate) fn home_window_position(
    monitor_id: impl Into<String>,
    anchor: &HomeAnchor,
    geometry: HomeGeometry,
) -> Option<WorldPoint> {
    if !geometry.valid() {
        return None;
    }
    let logical_width = f64::from(geometry.work_width_physical) / geometry.scale_factor;
    let logical_height = f64::from(geometry.work_height_physical) / geometry.scale_factor;
    let pet_logical = f64::from(geometry.pet_size_physical) / geometry.scale_factor;
    Some(WorldPoint::new(
        monitor_id,
        (logical_width * anchor.normalized_anchor_x - pet_logical / 2.0)
            .clamp(0.0, (logical_width - pet_logical).max(0.0)),
        (logical_height * anchor.normalized_anchor_y - pet_logical)
            .clamp(0.0, (logical_height - pet_logical).max(0.0)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v3_top_left_migrates_to_bottom_center_without_dpi_or_scale_drift() {
        for (pet, dpi) in [(120, 1.0), (180, 1.0), (260, 1.0), (270, 1.5)] {
            let legacy = LegacyWindowPosition {
                monitor_id: Some("negative-secondary".into()),
                normalized_x: 0.5,
                normalized_y: 0.75,
            };
            let geometry = HomeGeometry {
                work_width_physical: 1920,
                work_height_physical: 1040,
                pet_size_physical: pet,
                scale_factor: dpi,
            };
            let anchor = migrate_legacy_window_position(&legacy, geometry, 42).unwrap();
            let restored = home_window_position("negative-secondary", &anchor, geometry).unwrap();
            let expected_x = (f64::from(1920 - pet) * 0.5) / dpi;
            let expected_y = (f64::from(1040 - pet) * 0.75) / dpi;
            assert!((restored.x_logical - expected_x).abs() < 0.001);
            assert!((restored.y_logical - expected_y).abs() < 0.001);
            assert_eq!(anchor.monitor_id.as_deref(), Some("negative-secondary"));
        }
    }

    #[test]
    fn invalid_geometry_does_not_guess_a_migration() {
        let legacy = LegacyWindowPosition {
            monitor_id: None,
            normalized_x: 0.5,
            normalized_y: 1.0,
        };
        assert!(migrate_legacy_window_position(
            &legacy,
            HomeGeometry {
                work_width_physical: 0,
                work_height_physical: 1080,
                pet_size_physical: 180,
                scale_factor: 1.0,
            },
            1,
        )
        .is_none());
    }
}
