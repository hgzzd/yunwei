use serde::Deserialize;

pub(crate) const HIT_REGION_PROTOCOL_VERSION: u8 = crate::model::PROTOCOL_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitTestMode {
    Smart,
    ClickThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AlphaRowSpan {
    pub y: u16,
    pub start_x: u16,
    pub end_x: u16,
}

/// Versioned, quantized normalized alpha facts produced from the pet canvas.
/// Coordinates are relative to `width` and `height`; this keeps
/// platform window policy independent of the renderer's physical pixel size.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HitRegionFacts {
    pub protocol_version: u8,
    pub sequence: u64,
    pub width: u16,
    pub height: u16,
    pub rows: Vec<AlphaRowSpan>,
}

impl HitRegionFacts {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.protocol_version != HIT_REGION_PROTOCOL_VERSION
            || self.sequence == 0
            || self.width == 0
            || self.height == 0
            || self.width > 512
            || self.height > 512
            || self.rows.len() > 4_096
        {
            return Err("invalid hit-region envelope");
        }

        let mut previous: Option<AlphaRowSpan> = None;
        for span in &self.rows {
            if span.y >= self.height || span.start_x > span.end_x || span.end_x >= self.width {
                return Err("invalid alpha span");
            }
            if previous.is_some_and(|prior| {
                span.y < prior.y || (span.y == prior.y && span.start_x <= prior.end_x)
            }) {
                return Err("alpha spans must be sorted and disjoint");
            }
            previous = Some(*span);
        }
        Ok(())
    }

    fn contains(&self, normalized_x: f64, normalized_y: f64) -> bool {
        let x = normalized_unit(normalized_x, self.width);
        let y = normalized_unit(normalized_y, self.height);
        self.rows
            .iter()
            .any(|span| span.y == y && span.start_x <= x && x <= span.end_x)
    }
}

fn normalized_unit(value: f64, units: u16) -> u16 {
    let last = units.saturating_sub(1);
    (value.clamp(0.0, 1.0) * f64::from(last)).round() as u16
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitTestCommand {
    SetIgnoreCursorEvents(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitTestReason {
    ClickThrough,
    OpaqueRegion,
    TransparentRegion,
    SafeFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HitTestDecision {
    pub command: HitTestCommand,
    pub reason: HitTestReason,
}

/// Decides the native input policy. Missing or malformed renderer facts make
/// the small pet window interactable, which avoids an unrecoverable pet while
/// still never requiring a screen-sized input surface.
pub(crate) fn decide_hit_test(
    mode: HitTestMode,
    facts: Option<&HitRegionFacts>,
    normalized_x: f64,
    normalized_y: f64,
) -> HitTestDecision {
    if mode == HitTestMode::ClickThrough {
        return HitTestDecision {
            command: HitTestCommand::SetIgnoreCursorEvents(true),
            reason: HitTestReason::ClickThrough,
        };
    }
    let Some(facts) = facts.filter(|facts| facts.validate().is_ok()) else {
        return safe_hit_test_fallback();
    };
    if !normalized_x.is_finite()
        || !normalized_y.is_finite()
        || !(0.0..=1.0).contains(&normalized_x)
        || !(0.0..=1.0).contains(&normalized_y)
    {
        return safe_hit_test_fallback();
    }
    let opaque = facts.contains(normalized_x, normalized_y);
    HitTestDecision {
        command: HitTestCommand::SetIgnoreCursorEvents(!opaque),
        reason: if opaque {
            HitTestReason::OpaqueRegion
        } else {
            HitTestReason::TransparentRegion
        },
    }
}

fn safe_hit_test_fallback() -> HitTestDecision {
    HitTestDecision {
        command: HitTestCommand::SetIgnoreCursorEvents(false),
        reason: HitTestReason::SafeFallback,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonitorWorkArea {
    pub id: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

impl MonitorWorkArea {
    pub(crate) fn new(
        id: impl Into<String>,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        is_primary: bool,
    ) -> Self {
        Self {
            id: id.into(),
            left,
            top,
            width,
            height,
            is_primary,
        }
    }

    fn is_valid(&self) -> bool {
        !self.id.trim().is_empty() && self.width > 0 && self.height > 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SavedWindowPosition {
    pub monitor_id: Option<String>,
    pub normalized_x: f64,
    pub normalized_y: f64,
}

impl Default for SavedWindowPosition {
    fn default() -> Self {
        Self {
            monitor_id: None,
            normalized_x: 1.0,
            normalized_y: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BubblePlacement {
    pub x_physical: i32,
    pub y_physical: i32,
}

/// Pick a whole-screen-safe bubble location around the small pet window.
/// The bubble remains a separate window; this is geometry only, not an input
/// surface. Prefer above, then below, then either side. If a monitor is too
/// small for the ideal choice, clamp it and minimise overlap with the pet.
pub(crate) fn resolve_bubble_placement(
    area: &MonitorWorkArea,
    pet_x: i32,
    pet_y: i32,
    pet: WindowSize,
    bubble: WindowSize,
) -> BubblePlacement {
    let right = area
        .left
        .saturating_add(area.width.min(i32::MAX as u32) as i32);
    let bottom = area
        .top
        .saturating_add(area.height.min(i32::MAX as u32) as i32);
    let bubble_width = bubble.width.min(i32::MAX as u32) as i32;
    let bubble_height = bubble.height.min(i32::MAX as u32) as i32;
    let pet_width = pet.width.min(i32::MAX as u32) as i32;
    let pet_height = pet.height.min(i32::MAX as u32) as i32;
    let gap = 8;
    let candidates = [
        (
            pet_x + (pet_width - bubble_width) / 2,
            pet_y - gap - bubble_height,
        ),
        (
            pet_x + (pet_width - bubble_width) / 2,
            pet_y + pet_height + gap,
        ),
        (
            pet_x + pet_width + gap,
            pet_y + (pet_height - bubble_height) / 2,
        ),
        (
            pet_x - gap - bubble_width,
            pet_y + (pet_height - bubble_height) / 2,
        ),
    ];
    if let Some((x, y)) = candidates.into_iter().find(|(x, y)| {
        *x >= area.left
            && *y >= area.top
            && x.saturating_add(bubble_width) <= right
            && y.saturating_add(bubble_height) <= bottom
    }) {
        return BubblePlacement {
            x_physical: x,
            y_physical: y,
        };
    }

    let max_x = right.saturating_sub(bubble_width).max(area.left);
    let max_y = bottom.saturating_sub(bubble_height).max(area.top);
    candidates
        .into_iter()
        .map(|(x, y)| (x.clamp(area.left, max_x), y.clamp(area.top, max_y)))
        .min_by_key(|(x, y)| {
            overlap_area(
                *x,
                *y,
                bubble_width,
                bubble_height,
                pet_x,
                pet_y,
                pet_width,
                pet_height,
            )
        })
        .map(|(x_physical, y_physical)| BubblePlacement {
            x_physical,
            y_physical,
        })
        .unwrap_or(BubblePlacement {
            x_physical: area.left,
            y_physical: area.top,
        })
}

fn overlap_area(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    pet_x: i32,
    pet_y: i32,
    pet_width: i32,
    pet_height: i32,
) -> i64 {
    let horizontal =
        (x.saturating_add(width).min(pet_x.saturating_add(pet_width)) - x.max(pet_x)).max(0);
    let vertical = (y
        .saturating_add(height)
        .min(pet_y.saturating_add(pet_height))
        - y.max(pet_y))
    .max(0);
    i64::from(horizontal) * i64::from(vertical)
}

impl WindowSize {
    pub(crate) const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PositionRecovery {
    Restored,
    Recovered,
    MonitorUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacementDecision {
    pub monitor_id: Option<String>,
    pub x_physical: i32,
    pub y_physical: i32,
    pub recovery: PositionRecovery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlacementCommand {
    Place {
        monitor_id: String,
        x_physical: i32,
        y_physical: i32,
    },
    HideMonitorUnavailable,
}

impl PlacementDecision {
    pub(crate) fn command(&self) -> PlacementCommand {
        match &self.monitor_id {
            Some(monitor_id) => PlacementCommand::Place {
                monitor_id: monitor_id.clone(),
                x_physical: self.x_physical,
                y_physical: self.y_physical,
            },
            None => PlacementCommand::HideMonitorUnavailable,
        }
    }
}

pub(crate) fn resolve_safe_placement(
    monitors: &[MonitorWorkArea],
    saved: &SavedWindowPosition,
    window: WindowSize,
) -> PlacementDecision {
    let valid_monitors: Vec<_> = monitors
        .iter()
        .filter(|monitor| monitor.is_valid())
        .collect();
    let selected = saved
        .monitor_id
        .as_deref()
        .and_then(|id| {
            valid_monitors
                .iter()
                .copied()
                .find(|monitor| monitor.id == id)
        })
        .or_else(|| {
            valid_monitors
                .iter()
                .copied()
                .find(|monitor| monitor.is_primary)
        })
        .or_else(|| valid_monitors.first().copied());
    let Some(monitor) = selected else {
        return PlacementDecision {
            monitor_id: None,
            x_physical: 0,
            y_physical: 0,
            recovery: PositionRecovery::MonitorUnavailable,
        };
    };

    let monitor_matches = saved.monitor_id.as_deref() == Some(monitor.id.as_str());
    let normalized_valid = saved.normalized_x.is_finite()
        && saved.normalized_y.is_finite()
        && (0.0..=1.0).contains(&saved.normalized_x)
        && (0.0..=1.0).contains(&saved.normalized_y);
    let size_fits = window.width > 0
        && window.height > 0
        && window.width <= monitor.width
        && window.height <= monitor.height;
    let restored = monitor_matches && normalized_valid && size_fits;
    let normalized_x = if normalized_valid {
        saved.normalized_x
    } else {
        1.0
    };
    let normalized_y = if normalized_valid {
        saved.normalized_y
    } else {
        1.0
    };
    let available_width = monitor.width.saturating_sub(window.width);
    let available_height = monitor.height.saturating_sub(window.height);
    let x_offset = (normalized_x * f64::from(available_width)).round() as i64;
    let y_offset = (normalized_y * f64::from(available_height)).round() as i64;

    PlacementDecision {
        monitor_id: Some(monitor.id.clone()),
        x_physical: saturating_i32(i64::from(monitor.left) + x_offset),
        y_physical: saturating_i32(i64::from(monitor.top) + y_offset),
        recovery: if restored {
            PositionRecovery::Restored
        } else {
            PositionRecovery::Recovered
        },
    }
}

fn saturating_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit_facts() -> HitRegionFacts {
        HitRegionFacts {
            protocol_version: HIT_REGION_PROTOCOL_VERSION,
            sequence: 7,
            width: 100,
            height: 100,
            rows: vec![AlphaRowSpan {
                y: 50,
                start_x: 25,
                end_x: 75,
            }],
        }
    }

    #[test]
    fn click_through_always_ignores_cursor_input() {
        let decision = decide_hit_test(HitTestMode::ClickThrough, Some(&hit_facts()), 0.5, 0.5);
        assert_eq!(
            decision.command,
            HitTestCommand::SetIgnoreCursorEvents(true)
        );
    }

    #[test]
    fn smart_hit_only_interacts_with_reported_alpha_span() {
        let facts = hit_facts();
        let opaque = decide_hit_test(HitTestMode::Smart, Some(&facts), 0.5, 0.5);
        let transparent = decide_hit_test(HitTestMode::Smart, Some(&facts), 0.1, 0.5);
        assert_eq!(opaque.command, HitTestCommand::SetIgnoreCursorEvents(false));
        assert_eq!(
            transparent.command,
            HitTestCommand::SetIgnoreCursorEvents(true)
        );
    }

    #[test]
    fn smart_hit_falls_back_to_interactable_for_missing_or_invalid_facts() {
        let mut invalid = hit_facts();
        invalid.rows[0].end_x = 101;
        for facts in [None, Some(&invalid)] {
            let decision = decide_hit_test(HitTestMode::Smart, facts, 0.1, 0.5);
            assert_eq!(
                decision.command,
                HitTestCommand::SetIgnoreCursorEvents(false)
            );
            assert_eq!(decision.reason, HitTestReason::SafeFallback);
        }
    }

    fn monitors() -> Vec<MonitorWorkArea> {
        vec![
            MonitorWorkArea::new("secondary", -1280, 0, 1280, 1024, false),
            MonitorWorkArea::new("primary", 0, 0, 1920, 1040, true),
        ]
    }

    #[test]
    fn missing_monitor_recovers_to_primary_and_clamps_onscreen() {
        let saved = SavedWindowPosition {
            monitor_id: Some("disconnected".into()),
            normalized_x: 4.0,
            normalized_y: f64::NAN,
        };
        let decision = resolve_safe_placement(&monitors(), &saved, WindowSize::new(256, 256));
        assert_eq!(decision.monitor_id.as_deref(), Some("primary"));
        assert_eq!((decision.x_physical, decision.y_physical), (1664, 784));
        assert_eq!(decision.recovery, PositionRecovery::Recovered);
    }

    #[test]
    fn saved_position_on_available_monitor_is_restored_deterministically() {
        let saved = SavedWindowPosition {
            monitor_id: Some("secondary".into()),
            normalized_x: 0.25,
            normalized_y: 0.5,
        };
        let decision = resolve_safe_placement(&monitors(), &saved, WindowSize::new(256, 256));
        assert_eq!(decision.monitor_id.as_deref(), Some("secondary"));
        assert_eq!((decision.x_physical, decision.y_physical), (-1024, 384));
        assert_eq!(decision.recovery, PositionRecovery::Restored);
    }

    #[test]
    fn bubble_at_the_top_of_a_monitor_moves_below_the_pet_without_overlap() {
        let area = MonitorWorkArea::new("primary", 0, 0, 800, 600, true);
        let placement = resolve_bubble_placement(
            &area,
            300,
            0,
            WindowSize::new(160, 120),
            WindowSize::new(180, 72),
        );

        assert!(placement.y_physical >= 128);
        assert!(placement.x_physical >= 0);
        assert!(placement.x_physical + 180 <= 800);
    }

    #[test]
    fn no_monitors_yields_hide_command_instead_of_invalid_coordinates() {
        let decision = resolve_safe_placement(
            &[],
            &SavedWindowPosition::default(),
            WindowSize::new(256, 256),
        );
        assert_eq!(decision.command(), PlacementCommand::HideMonitorUnavailable);
    }
}
