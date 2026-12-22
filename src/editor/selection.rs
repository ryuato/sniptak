use crate::sys::window::CursorIcon;

use crate::capture::PhysRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitZone {
    None,
    Interior,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl HitZone {
    pub fn cursor_icon(self) -> CursorIcon {
        match self {
            Self::None | Self::Interior => CursorIcon::Crosshair,
            Self::TopLeft | Self::BottomRight => CursorIcon::NwseResize,
            Self::TopRight | Self::BottomLeft => CursorIcon::NeswResize,
            Self::Top | Self::Bottom => CursorIcon::NsResize,
            Self::Left | Self::Right => CursorIcon::EwResize,
        }
    }

    pub fn is_handle(self) -> bool {
        !matches!(self, Self::None | Self::Interior)
    }
}

/// Generous hit-testing for 8 anchors + 4 edges + interior.
pub fn hit_test_selection(rect: PhysRect, x: i32, y: i32) -> HitZone {
    if rect.is_empty() {
        return HitZone::None;
    }
    const CORNER_R: i32 = 9;
    const EDGE_R: i32 = 6;

    let near_l = (x - rect.left).abs() <= CORNER_R;
    let near_r = (x - rect.right).abs() <= CORNER_R;
    let near_t = (y - rect.top).abs() <= CORNER_R;
    let near_b = (y - rect.bottom).abs() <= CORNER_R;

    if near_l && near_t {
        return HitZone::TopLeft;
    }
    if near_r && near_t {
        return HitZone::TopRight;
    }
    if near_r && near_b {
        return HitZone::BottomRight;
    }
    if near_l && near_b {
        return HitZone::BottomLeft;
    }

    let in_x = x >= rect.left - EDGE_R && x <= rect.right + EDGE_R;
    let in_y = y >= rect.top - EDGE_R && y <= rect.bottom + EDGE_R;

    if in_x && (y - rect.top).abs() <= EDGE_R {
        return HitZone::Top;
    }
    if in_x && (y - rect.bottom).abs() <= EDGE_R {
        return HitZone::Bottom;
    }
    if in_y && (x - rect.left).abs() <= EDGE_R {
        return HitZone::Left;
    }
    if in_y && (x - rect.right).abs() <= EDGE_R {
        return HitZone::Right;
    }

    if rect.contains(x, y) {
        return HitZone::Interior;
    }
    HitZone::None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragKind {
    CreateNew,
    MoveInterior,
    Resize(HitZone),
}

/// Unified selection drag state combining mouse displacement, keyboard 1px nudges,
/// temporary Space-pan, Shift aspect/axis lock, Alt center-symmetry, and Ctrl edge snap.
#[derive(Debug, Clone)]
pub struct DragSession {
    pub kind: DragKind,
    pub initial_rect: PhysRect,
    pub start_mouse: (i32, i32),
    pub current_mouse: (i32, i32),
    /// Accumulated 1px keyboard nudges (arrows / WASD while holding mouse).
    pub nudge_offset: (i32, i32),
    /// Temporary Space-bar pan state (must ignore key repeat on press/release).
    pub space_pan_active: bool,
    pub space_pan_start_mouse: (i32, i32),
    pub space_pan_accum: (i32, i32),
}

impl DragSession {
    pub fn begin_create(x: i32, y: i32) -> Self {
        Self {
            kind: DragKind::CreateNew,
            initial_rect: PhysRect::new(x, y, x, y),
            start_mouse: (x, y),
            current_mouse: (x, y),
            nudge_offset: (0, 0),
            space_pan_active: false,
            space_pan_start_mouse: (x, y),
            space_pan_accum: (0, 0),
        }
    }

    pub fn begin_edit(kind: DragKind, initial_rect: PhysRect, x: i32, y: i32) -> Self {
        Self {
            kind,
            initial_rect,
            start_mouse: (x, y),
            current_mouse: (x, y),
            nudge_offset: (0, 0),
            space_pan_active: false,
            space_pan_start_mouse: (x, y),
            space_pan_accum: (0, 0),
        }
    }

    pub fn update_mouse(&mut self, x: i32, y: i32) {
        self.current_mouse = (x, y);
    }

    pub fn set_space_pan(&mut self, pressed: bool) {
        if pressed && !self.space_pan_active {
            self.space_pan_active = true;
            self.space_pan_start_mouse = self.current_mouse;
        } else if !pressed && self.space_pan_active {
            let dx = self.current_mouse.0 - self.space_pan_start_mouse.0;
            let dy = self.current_mouse.1 - self.space_pan_start_mouse.1;
            self.space_pan_accum.0 += dx;
            self.space_pan_accum.1 += dy;
            self.start_mouse.0 += dx;
            self.start_mouse.1 += dy;
            self.space_pan_active = false;
        }
    }

    /// Pure deterministic recomputation from initial state + mouse + nudge + modifiers.
    pub fn recompute(
        &self,
        shift: bool,
        alt: bool,
        ctrl_snap: bool,
        bounds: PhysRect,
        snap_targets: &[PhysRect],
    ) -> PhysRect {
        let (live_pan_x, live_pan_y) = if self.space_pan_active {
            (
                self.current_mouse.0 - self.space_pan_start_mouse.0,
                self.current_mouse.1 - self.space_pan_start_mouse.1,
            )
        } else {
            (0, 0)
        };
        let total_pan_x = self.space_pan_accum.0 + live_pan_x;
        let total_pan_y = self.space_pan_accum.1 + live_pan_y;

        let raw_dx = if self.space_pan_active {
            self.space_pan_start_mouse.0 - self.start_mouse.0
        } else {
            self.current_mouse.0 - self.start_mouse.0
        } + self.nudge_offset.0;

        let raw_dy = if self.space_pan_active {
            self.space_pan_start_mouse.1 - self.start_mouse.1
        } else {
            self.current_mouse.1 - self.start_mouse.1
        } + self.nudge_offset.1;

        let rect = match self.kind {
            DragKind::CreateNew => {
                let ax = self.start_mouse.0 + total_pan_x;
                let ay = self.start_mouse.1 + total_pan_y;
                let mut dx = raw_dx;
                let mut dy = raw_dy;
                if shift {
                    let side = dx.abs().max(dy.abs());
                    dx = if dx >= 0 { side } else { -side };
                    dy = if dy >= 0 { side } else { -side };
                }
                if alt {
                    PhysRect::from_points(ax - dx, ay - dy, ax + dx, ay + dy)
                } else {
                    PhysRect::from_points(ax, ay, ax + dx, ay + dy)
                }
            }
            DragKind::MoveInterior => {
                let mut dx = raw_dx + total_pan_x;
                let mut dy = raw_dy + total_pan_y;
                if shift {
                    if dx.abs() >= dy.abs() {
                        dy = 0;
                    } else {
                        dx = 0;
                    }
                }
                let shifted = PhysRect::new(
                    self.initial_rect.left + dx,
                    self.initial_rect.top + dy,
                    self.initial_rect.right + dx,
                    self.initial_rect.bottom + dy,
                );
                let snapped = if ctrl_snap {
                    snap_rect_move(shifted, bounds, snap_targets)
                } else {
                    shifted
                };
                return snapped.clamp_to(&bounds);
            }
            DragKind::Resize(zone) => {
                let base = PhysRect::new(
                    self.initial_rect.left + total_pan_x,
                    self.initial_rect.top + total_pan_y,
                    self.initial_rect.right + total_pan_x,
                    self.initial_rect.bottom + total_pan_y,
                );
                let (mut l, mut t, mut r, mut b) = (base.left, base.top, base.right, base.bottom);
                match zone {
                    HitZone::Left => {
                        l += raw_dx;
                        if alt {
                            r -= raw_dx;
                        }
                    }
                    HitZone::Right => {
                        r += raw_dx;
                        if alt {
                            l -= raw_dx;
                        }
                    }
                    HitZone::Top => {
                        t += raw_dy;
                        if alt {
                            b -= raw_dy;
                        }
                    }
                    HitZone::Bottom => {
                        b += raw_dy;
                        if alt {
                            t -= raw_dy;
                        }
                    }
                    HitZone::TopLeft => {
                        l += raw_dx;
                        t += raw_dy;
                        if alt {
                            r -= raw_dx;
                            b -= raw_dy;
                        }
                    }
                    HitZone::TopRight => {
                        r += raw_dx;
                        t += raw_dy;
                        if alt {
                            l -= raw_dx;
                            b -= raw_dy;
                        }
                    }
                    HitZone::BottomRight => {
                        r += raw_dx;
                        b += raw_dy;
                        if alt {
                            l -= raw_dx;
                            t -= raw_dy;
                        }
                    }
                    HitZone::BottomLeft => {
                        l += raw_dx;
                        b += raw_dy;
                        if alt {
                            r -= raw_dx;
                            t -= raw_dy;
                        }
                    }
                    HitZone::Interior | HitZone::None => {}
                }

                // Shift aspect-ratio lock for corner handles.
                if shift
                    && matches!(
                        zone,
                        HitZone::TopLeft
                            | HitZone::TopRight
                            | HitZone::BottomRight
                            | HitZone::BottomLeft
                    )
                    && self.initial_rect.width() > 0
                    && self.initial_rect.height() > 0
                {
                    let aspect = (self.initial_rect.width() as f64) / (self.initial_rect.height() as f64);
                    let cur_w = (r - l).abs() as f64;
                    let cur_h = (b - t).abs() as f64;
                    if cur_w / aspect >= cur_h {
                        let new_h = (cur_w / aspect).round() as i32;
                        if matches!(zone, HitZone::TopLeft | HitZone::TopRight) {
                            t = if b >= t { b - new_h } else { b + new_h };
                        } else {
                            b = if b >= t { t + new_h } else { t - new_h };
                        }
                    } else {
                        let new_w = (cur_h * aspect).round() as i32;
                        if matches!(zone, HitZone::TopLeft | HitZone::BottomLeft) {
                            l = if r >= l { r - new_w } else { r + new_w };
                        } else {
                            r = if r >= l { l + new_w } else { l - new_w };
                        }
                    }
                }

                let mut res = PhysRect::from_points(l, t, r, b);
                if ctrl_snap {
                    res = snap_rect_edges(res, zone, bounds, snap_targets);
                }
                res
            }
        };

        rect.intersect(&bounds)
    }

    /// Physical coordinate that the 240Hz magnifier should lock onto while dragging.
    pub fn magnifier_focus(&self, rect: PhysRect) -> (i32, i32) {
        match self.kind {
            DragKind::CreateNew => (
                self.current_mouse.0 + self.nudge_offset.0,
                self.current_mouse.1 + self.nudge_offset.1,
            ),
            DragKind::MoveInterior => self.current_mouse,
            DragKind::Resize(zone) => match zone {
                HitZone::TopLeft => (rect.left, rect.top),
                HitZone::TopRight => (rect.right, rect.top),
                HitZone::BottomRight => (rect.right, rect.bottom),
                HitZone::BottomLeft => (rect.left, rect.bottom),
                HitZone::Left => (rect.left, (rect.top + rect.bottom) / 2),
                HitZone::Right => (rect.right, (rect.top + rect.bottom) / 2),
                HitZone::Top => ((rect.left + rect.right) / 2, rect.top),
                HitZone::Bottom => ((rect.left + rect.right) / 2, rect.bottom),
                _ => self.current_mouse,
            },
        }
    }
}

const SNAP_THRESHOLD: i32 = 8;

fn snap_value(val: i32, targets: impl Iterator<Item = i32>) -> i32 {
    let mut best = val;
    let mut best_dist = SNAP_THRESHOLD + 1;
    for t in targets {
        let d = (val - t).abs();
        if d < best_dist {
            best_dist = d;
            best = t;
        }
    }
    best
}

fn snap_rect_edges(
    mut r: PhysRect,
    zone: HitZone,
    bounds: PhysRect,
    targets: &[PhysRect],
) -> PhysRect {
    let xs = std::iter::once(bounds.left)
        .chain(std::iter::once(bounds.right))
        .chain(targets.iter().flat_map(|t| [t.left, t.right]));
    let ys = std::iter::once(bounds.top)
        .chain(std::iter::once(bounds.bottom))
        .chain(targets.iter().flat_map(|t| [t.top, t.bottom]));

    if matches!(zone, HitZone::Left | HitZone::TopLeft | HitZone::BottomLeft) {
        r.left = snap_value(r.left, xs.clone());
    }
    if matches!(zone, HitZone::Right | HitZone::TopRight | HitZone::BottomRight) {
        r.right = snap_value(r.right, xs);
    }
    if matches!(zone, HitZone::Top | HitZone::TopLeft | HitZone::TopRight) {
        r.top = snap_value(r.top, ys.clone());
    }
    if matches!(zone, HitZone::Bottom | HitZone::BottomLeft | HitZone::BottomRight) {
        r.bottom = snap_value(r.bottom, ys);
    }
    PhysRect::from_points(r.left, r.top, r.right, r.bottom)
}

fn snap_rect_move(r: PhysRect, bounds: PhysRect, targets: &[PhysRect]) -> PhysRect {
    let w = r.width();
    let h = r.height();
    let xs: Vec<i32> = std::iter::once(bounds.left)
        .chain(std::iter::once(bounds.right))
        .chain(targets.iter().flat_map(|t| [t.left, t.right]))
        .collect();
    let ys: Vec<i32> = std::iter::once(bounds.top)
        .chain(std::iter::once(bounds.bottom))
        .chain(targets.iter().flat_map(|t| [t.top, t.bottom]))
        .collect();

    let mut left = r.left;
    let snapped_l = snap_value(r.left, xs.iter().copied());
    let snapped_r = snap_value(r.right, xs.iter().copied()) - w;
    if (snapped_l - r.left).abs() <= (snapped_r - r.left).abs() && snapped_l != r.left {
        left = snapped_l;
    } else if snapped_r != r.left {
        left = snapped_r;
    }

    let mut top = r.top;
    let snapped_t = snap_value(r.top, ys.iter().copied());
    let snapped_b = snap_value(r.bottom, ys.iter().copied()) - h;
    if (snapped_t - r.top).abs() <= (snapped_b - r.top).abs() && snapped_t != r.top {
        top = snapped_t;
    } else if snapped_b != r.top {
        top = snapped_b;
    }

    PhysRect::new(left, top, left + w, top + h)
}
