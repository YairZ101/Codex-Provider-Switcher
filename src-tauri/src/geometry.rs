//! Outer window rectangles in physical desktop pixels. Work areas exclude the taskbar.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.w)
    }

    fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.h)
    }

    fn overlap(self, other: Self) -> i64 {
        let w = self.right().min(other.right()) - i64::from(self.x.max(other.x));
        let h = self.bottom().min(other.bottom()) - i64::from(self.y.max(other.y));
        w.max(0) * h.max(0)
    }

    fn place(self, x: i64, y: i64, w: i32, h: i32, snap: i64) -> Self {
        let w = w.clamp(1, self.w.max(1));
        let h = h.clamp(1, self.h.max(1));
        Self {
            x: fit_axis(x, self.x, self.right() - i64::from(w), snap),
            y: fit_axis(y, self.y, self.bottom() - i64::from(h), snap),
            w,
            h,
        }
    }
}

fn pixels(logical: f64, scale: f64) -> i64 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (logical * scale).round() as i64
}

fn fit_axis(request: i64, start: i32, end: i64, snap: i64) -> i32 {
    let lo = i64::from(start);
    let hi = end.clamp(lo, i64::from(i32::MAX));
    let pos = request.clamp(lo, hi);
    // When both edges are within range, use the closer one.
    let near = if pos - lo <= hi - pos { lo } else { hi };
    if (pos - near).abs() <= snap {
        near as i32
    } else {
        pos as i32
    }
}

/// Clamp even with magnetism off. The rail itself supplies its visible edge inset.
pub fn dock(area: Rect, proposed: Rect, scale: f64, snap: bool) -> Rect {
    area.place(
        i64::from(proposed.x),
        i64::from(proposed.y),
        proposed.w,
        proposed.h,
        if snap { pixels(14.0, scale) } else { 0 },
    )
}

/// Open toward the larger free space. True means the panel opens to the right.
/// The two 10-DIP transparent shadow margins overlap, leaving a 10-DIP visual gap.
pub fn flyout(area: Rect, rail: Rect, w: i32, h: i32, scale: f64) -> (Rect, bool) {
    let w = w.clamp(1, area.w.max(1));
    let h = h.clamp(1, area.h.max(1));
    let left = i64::from(rail.x) - i64::from(area.x);
    let right = area.right() - rail.right();
    let to_right = right > left;
    let gap = pixels(10.0, scale);
    let x = if to_right {
        rail.right() - gap
    } else {
        i64::from(rail.x) - i64::from(w) + gap
    };
    let mut y = i64::from(rail.y) + (i64::from(rail.h) - i64::from(h)) / 2;
    // A small status window can still avoid the rail on a narrow portrait display.
    if left.max(right) < i64::from(w) - gap {
        let above = i64::from(rail.y) - i64::from(area.y);
        let below = area.bottom() - rail.bottom();
        if below.max(above) >= i64::from(h) - gap {
            y = if below > above {
                rail.bottom() - gap
            } else {
                i64::from(rail.y) - i64::from(h) + gap
            };
        }
    }
    (area.place(x, y, w, h, 0), to_right)
}

/// Pass the primary monitor first. Keep a saved position on the monitor with
/// the largest remaining intersection, or recenter at the primary right edge.
pub fn restored(areas: &[Rect], saved: Option<(i32, i32)>, w: i32, h: i32, scale: f64) -> Rect {
    let mut valid = areas.iter().copied().filter(|a| a.w > 0 && a.h > 0);
    let Some(primary) = valid.next() else {
        // A transient display enumeration failure should not resurrect a stale location.
        return Rect {
            x: 0,
            y: 0,
            w: w.max(1),
            h: h.max(1),
        };
    };
    if let Some((x, y)) = saved {
        let rail = Rect { x, y, w, h };
        let mut best = primary;
        let mut score = best.overlap(rail);
        for area in valid {
            let overlap = area.overlap(rail);
            if overlap > score {
                best = area;
                score = overlap;
            }
        }
        if score > 0 {
            // Preserve a deliberate near-edge placement when snapping is disabled.
            return dock(best, rail, scale, false);
        }
    }
    primary.place(
        primary.right() - i64::from(w),
        i64::from(primary.y) + (i64::from(primary.h) - i64::from(h)) / 2,
        w,
        h,
        0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1040,
    };
    const LEFT: Rect = Rect {
        x: -1600,
        y: -160,
        w: 1600,
        h: 900,
    };

    fn rail(x: i32, y: i32) -> Rect {
        Rect {
            x,
            y,
            w: 110,
            h: 255,
        }
    }

    #[test]
    fn clamps_to_negative_monitor_and_excludes_bottom_taskbar() {
        assert_eq!(dock(LEFT, rail(-1700, -180), 1.0, false), rail(-1600, -160));
        assert_eq!(dock(PRIMARY, rail(2000, 900), 1.0, false), rail(1810, 785));
    }

    #[test]
    fn magnetism_uses_monitor_scale_and_respects_disabled_setting() {
        let p = rail(1791, 21);
        assert_eq!(dock(PRIMARY, p, 1.0, true), p);
        assert_eq!(dock(PRIMARY, p, 1.5, true), rail(1810, 0));
        assert_eq!(dock(PRIMARY, p, 1.5, false), p);
    }

    #[test]
    fn flips_and_aligns_panels_without_moving_the_rail() {
        let (panel, right) = flyout(LEFT, rail(-1600, 100), 338, 408, 1.0);
        assert!(right);
        assert_eq!((panel.x, panel.y), (-1500, 24));
        let (panel, right) = flyout(PRIMARY, rail(1810, 785), 338, 408, 1.5);
        assert!(!right);
        assert_eq!((panel.x, panel.y), (1487, 632));
    }

    #[test]
    fn narrow_area_keeps_controls_visible_and_uses_vertical_space() {
        let area = Rect {
            x: -320,
            y: 35,
            w: 320,
            h: 830,
        };
        let (status, _) = flyout(area, rail(-115, 40), 302, 126, 1.0);
        assert_eq!((status.x, status.y), (-320, 285));
        let (panel, _) = flyout(area, rail(-115, 215), 338, 408, 1.0);
        assert_eq!(panel.w, 320);
        assert_eq!(panel.x, -320);
        assert!(panel.y >= area.y && panel.bottom() <= area.bottom());
    }

    #[test]
    fn restore_keeps_largest_overlap_and_respects_nonzero_origin() {
        let monitors = [PRIMARY, LEFT];
        assert_eq!(
            restored(&monitors, Some((-82, 55)), 110, 255, 1.0),
            rail(-110, 55)
        );
        assert_eq!(
            restored(&monitors, Some((5, 65)), 110, 255, 1.0),
            rail(5, 65)
        );
        assert_eq!(restored(&[LEFT], None, 110, 255, 1.0), rail(-110, 162));
    }

    #[test]
    fn unplugged_monitor_or_empty_enumeration_is_safe() {
        assert_eq!(
            restored(&[PRIMARY], Some((-1200, 450)), 110, 255, 1.0),
            rail(1810, 392)
        );
        assert_eq!(restored(&[], Some((-1200, 450)), 110, 255, 1.0), rail(0, 0));
    }
}
