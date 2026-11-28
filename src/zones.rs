//! Zone geometry for the ZONES editor: which zone a point is in, and dragging zone edges
//! within limits. Pure logic on Config; drawing lives in panel.rs.
use crate::state_machine::Config;

/// Each zone's size limits, as a fraction of the touchpad.
pub const MIN: f32 = 0.03;
pub const MAX: f32 = 0.40;
/// Minimum gap between the two top-strip dividers.
pub const SPLIT_GAP: f32 = 0.10;
const STEP: f32 = 0.005;
/// entry_* (re-touch corridor) follows active_* at this ratio.
const ENTRY_RATIO: f32 = 0.65;

/// A draggable edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    LeftEdge,    // inner side of the left slider
    RightEdge,   // inner side of the right slider
    StripBottom, // bottom of the top strip
    Split1,      // left|middle divider
    Split2,      // middle|right divider
    CornerL,     // bottom-inner corner of the top-left corner zone
    CornerR,     // bottom-inner corner of the top-right corner zone
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    LeftEdge,
    RightEdge,
    HoldL,
    HoldM,
    HoldR,
    CornerL,
    CornerR,
}

fn round(v: f32) -> f32 {
    (v / STEP).round() * STEP
}

/// Rounded to the step, then clamped, so a limit is never exceeded by rounding.
fn size(v: f32) -> f32 {
    round(v).clamp(MIN, MAX)
}

/// Moves `handle` to the normalized point (x, y), applying the limits.
pub fn apply_drag(c: &mut Config, handle: Handle, x: f32, y: f32) {
    // With each edge at most 40% wide, LEFT (<= 0.40) and RIGHT (>= 0.60) can never overlap.
    match handle {
        Handle::LeftEdge => {
            let w = size(x);
            c.active_left_max_x = w;
            c.entry_left_max_x = round(w * ENTRY_RATIO);
        }
        Handle::RightEdge => {
            let w = size(1.0 - x);
            c.active_right_min_x = round(1.0 - w);
            c.entry_right_min_x = round(1.0 - w * ENTRY_RATIO);
        }
        Handle::StripBottom => c.top_strip_max_y = size(y),
        // max/min, not clamp: clamp panics if the bounds cross, and a panic in the panel's
        // window procedure aborts the app.
        Handle::Split1 => c.top_split_1 = round(x).min(c.top_split_2 - SPLIT_GAP).max(SPLIT_GAP),
        Handle::Split2 => c.top_split_2 = round(x).max(c.top_split_1 + SPLIT_GAP).min(1.0 - SPLIT_GAP),
        Handle::CornerL => {
            c.corner_left_max_x = size(x);
            c.corner_max_y = size(y);
        }
        Handle::CornerR => {
            c.corner_right_min_x = round(1.0 - size(1.0 - x));
            c.corner_max_y = size(y);
        }
    }
}

/// Forces hand-edited zone values back inside the limits (bad numbers, NaN, crossed splits).
pub fn sanitize(c: &mut Config) {
    let d = Config::default();
    let ok = |v: f32, def: f32| if v.is_finite() { v } else { def };
    c.active_left_max_x = ok(c.active_left_max_x, d.active_left_max_x).clamp(MIN, MAX);
    c.entry_left_max_x = ok(c.entry_left_max_x, d.entry_left_max_x).clamp(0.0, c.active_left_max_x);
    c.active_right_min_x = ok(c.active_right_min_x, d.active_right_min_x).clamp(1.0 - MAX, 1.0 - MIN);
    c.entry_right_min_x = ok(c.entry_right_min_x, d.entry_right_min_x).clamp(c.active_right_min_x, 1.0);
    c.corner_left_max_x = ok(c.corner_left_max_x, d.corner_left_max_x).clamp(MIN, MAX);
    c.corner_right_min_x = ok(c.corner_right_min_x, d.corner_right_min_x).clamp(1.0 - MAX, 1.0 - MIN);
    c.corner_max_y = ok(c.corner_max_y, d.corner_max_y).clamp(MIN, MAX);
    c.top_strip_max_y = ok(c.top_strip_max_y, d.top_strip_max_y).clamp(MIN, MAX);
    let s1 = ok(c.top_split_1, d.top_split_1);
    let s2 = ok(c.top_split_2, d.top_split_2);
    let valid = s1 >= SPLIT_GAP && s2 <= 1.0 - SPLIT_GAP && s2 - s1 >= SPLIT_GAP - 1e-4;
    (c.top_split_1, c.top_split_2) = if valid { (s1, s2) } else { (d.top_split_1, d.top_split_2) };
}

/// Puts every zone back to its default, keeping actions and timings.
pub fn reset(c: &mut Config) {
    let d = Config::default();
    c.entry_left_max_x = d.entry_left_max_x;
    c.entry_right_min_x = d.entry_right_min_x;
    c.active_left_max_x = d.active_left_max_x;
    c.active_right_min_x = d.active_right_min_x;
    c.corner_left_max_x = d.corner_left_max_x;
    c.corner_right_min_x = d.corner_right_min_x;
    c.corner_max_y = d.corner_max_y;
    c.top_strip_max_y = d.top_strip_max_y;
    c.top_split_1 = d.top_split_1;
    c.top_split_2 = d.top_split_2;
}

/// The zone at a normalized point, in the gesture engine's priority: corners, then the top
/// strip's thirds, then the edges.
pub fn zone_at(c: &Config, x: f32, y: f32) -> Option<Zone> {
    if y <= c.corner_max_y {
        if x <= c.corner_left_max_x {
            return Some(Zone::CornerL);
        }
        if x >= c.corner_right_min_x {
            return Some(Zone::CornerR);
        }
    }
    if y <= c.top_strip_max_y {
        return Some(if x < c.top_split_1 {
            Zone::HoldL
        } else if x < c.top_split_2 {
            Zone::HoldM
        } else {
            Zone::HoldR
        });
    }
    if x <= c.active_left_max_x {
        return Some(Zone::LeftEdge);
    }
    if x >= c.active_right_min_x {
        return Some(Zone::RightEdge);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn edge_width_is_limited_and_entry_follows() {
        let mut c = Config::default();
        apply_drag(&mut c, Handle::LeftEdge, 0.9, 0.5);
        assert!(close(c.active_left_max_x, MAX), "max 40%");
        apply_drag(&mut c, Handle::LeftEdge, 0.0, 0.5);
        assert!(close(c.active_left_max_x, MIN), "min 3%");
        apply_drag(&mut c, Handle::LeftEdge, 0.2013, 0.5);
        assert!(close(c.active_left_max_x, 0.20), "rounded to 0.005");
        assert!(close(c.entry_left_max_x, 0.13), "entry = 65% of active");

        apply_drag(&mut c, Handle::RightEdge, 0.0, 0.5);
        assert!(close(c.active_right_min_x, 1.0 - MAX));
        assert!(c.active_left_max_x < c.active_right_min_x, "edges never overlap");
        apply_drag(&mut c, Handle::RightEdge, 0.88, 0.5);
        assert!(close(c.active_right_min_x, 0.88));
        assert!(close(c.entry_right_min_x, 1.0 - 0.12 * 0.65) || close(c.entry_right_min_x, 0.92));
    }

    #[test]
    fn strip_and_corner_limits() {
        let mut c = Config::default();
        apply_drag(&mut c, Handle::StripBottom, 0.5, 0.01);
        assert!(close(c.top_strip_max_y, MIN));
        apply_drag(&mut c, Handle::StripBottom, 0.5, 0.95);
        assert!(close(c.top_strip_max_y, MAX));
        apply_drag(&mut c, Handle::CornerL, 0.5, 0.5);
        assert!(close(c.corner_left_max_x, MAX) && close(c.corner_max_y, MAX));
        apply_drag(&mut c, Handle::CornerR, 0.99, 0.0);
        assert!(close(c.corner_right_min_x, 1.0 - MIN) && close(c.corner_max_y, MIN));
    }

    #[test]
    fn splits_keep_their_gap() {
        let mut c = Config::default();
        apply_drag(&mut c, Handle::Split1, 0.95, 0.0);
        assert!(c.top_split_2 - c.top_split_1 >= SPLIT_GAP - 1e-4, "gap kept");
        apply_drag(&mut c, Handle::Split1, 0.0, 0.0);
        assert!(close(c.top_split_1, SPLIT_GAP));
        apply_drag(&mut c, Handle::Split2, 0.0, 0.0);
        assert!(c.top_split_2 - c.top_split_1 >= SPLIT_GAP - 1e-4);
        apply_drag(&mut c, Handle::Split2, 1.0, 0.0);
        assert!(close(c.top_split_2, 1.0 - SPLIT_GAP));
    }

    #[test]
    fn crossed_or_bad_values_never_panic() {
        let mut c = Config::default();
        c.top_split_1 = 0.85;
        c.top_split_2 = 0.15;
        apply_drag(&mut c, Handle::Split1, 0.5, 0.0); // bounds crossed: must not panic
        apply_drag(&mut c, Handle::Split2, 0.5, 0.0);
        c.top_split_1 = f32::NAN;
        c.active_left_max_x = 7.0;
        sanitize(&mut c);
        assert_eq!(c.top_split_1, Config::default().top_split_1);
        assert!(close(c.active_left_max_x, MAX));
    }

    #[test]
    fn zone_lookup_follows_engine_priority() {
        let c = Config::default();
        assert_eq!(zone_at(&c, 0.02, 0.05), Some(Zone::CornerL));
        assert_eq!(zone_at(&c, 0.98, 0.15), Some(Zone::CornerR));
        assert_eq!(zone_at(&c, 0.20, 0.05), Some(Zone::HoldL));
        assert_eq!(zone_at(&c, 0.50, 0.05), Some(Zone::HoldM));
        assert_eq!(zone_at(&c, 0.80, 0.05), Some(Zone::HoldR));
        assert_eq!(zone_at(&c, 0.05, 0.60), Some(Zone::LeftEdge));
        assert_eq!(zone_at(&c, 0.95, 0.60), Some(Zone::RightEdge));
        assert_eq!(zone_at(&c, 0.50, 0.60), None);
    }

    #[test]
    fn reset_restores_zones_only() {
        let mut c = Config::default();
        c.armed_timeout_ms = 4000;
        apply_drag(&mut c, Handle::Split1, 0.2, 0.0);
        apply_drag(&mut c, Handle::LeftEdge, 0.3, 0.0);
        reset(&mut c);
        let d = Config::default();
        assert_eq!(c.top_split_1, d.top_split_1);
        assert_eq!(c.active_left_max_x, d.active_left_max_x);
        assert_eq!(c.armed_timeout_ms, 4000, "timings kept");
    }
}
