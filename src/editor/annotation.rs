use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    None,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Pen,
    Highlighter,
    Mosaic,
    Text,
    StepNumber,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepStyle {
    #[default]
    FilledCircle,
    SolidCircle,
    OutlinedCircle,
    SolidSquare,
    Plain,
}

impl StepStyle {
    pub const ALL: [Self; 5] = [
        Self::FilledCircle,
        Self::SolidCircle,
        Self::OutlinedCircle,
        Self::SolidSquare,
        Self::Plain,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FilledCircle => "实心圆（带白边）",
            Self::SolidCircle => "纯色圆（无边框）",
            Self::OutlinedCircle => "空心圆",
            Self::SolidSquare => "圆角方块（无边框）",
            Self::Plain => "纯字符（无底无框）",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepKind {
    #[default]
    Number,
    UpperLetter,
    LowerLetter,
}

impl StepKind {
    pub const ALL: [Self; 3] = [Self::Number, Self::UpperLetter, Self::LowerLetter];

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Number => "1",
            Self::UpperLetter => "A",
            Self::LowerLetter => "a",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Number => "数字序号 (1, 2, 3)",
            Self::UpperLetter => "大写字母序号 (A, B, C)",
            Self::LowerLetter => "小写字母序号 (a, b, c)",
        }
    }

    pub const fn reset_label(self) -> &'static str {
        match self {
            Self::Number => "重置序号从 1 开始",
            Self::UpperLetter => "重置序号从 A 开始",
            Self::LowerLetter => "重置序号从 a 开始",
        }
    }
}

pub fn format_step_label(number: u32, kind: StepKind) -> String {
    match kind {
        StepKind::Number => number.to_string(),
        StepKind::UpperLetter => format_step_letters(number, b'A'),
        StepKind::LowerLetter => format_step_letters(number, b'a'),
    }
}

fn format_step_letters(mut n: u32, base: u8) -> String {
    if n == 0 {
        return (base as char).to_string();
    }
    let mut chars = Vec::new();
    while n > 0 {
        n -= 1;
        chars.push((base + (n % 26) as u8) as char);
        n /= 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorRgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

pub const PALETTE: [ColorRgba; 6] = [
    ColorRgba::new(0.95, 0.22, 0.22, 1.0), // Red
    ColorRgba::new(0.98, 0.62, 0.12, 1.0), // Orange
    ColorRgba::new(0.98, 0.86, 0.15, 1.0), // Yellow
    ColorRgba::new(0.18, 0.78, 0.35, 1.0), // Green
    ColorRgba::new(0.12, 0.56, 0.98, 1.0), // Blue
    ColorRgba::new(0.96, 0.96, 0.96, 1.0), // White
];

pub const STROKE_SIZES: [f32; 3] = [2.5, 5.0, 9.0];
pub const STROKE_MIN: f32 = 1.0;
pub const STROKE_MAX: f32 = 24.0;

#[derive(Debug, Clone, Copy)]
pub struct ToolSizeSpec {
    pub presets: [f32; 3],
    pub labels: [&'static str; 3],
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolWidths {
    pub stroke: f32,
    pub highlighter: f32,
    pub mosaic: f32,
    pub text: f32,
    pub step_number: f32,
    pub eraser: f32,
}

impl Default for ToolWidths {
    fn default() -> Self {
        Self {
            stroke: tool_size_spec(ToolKind::Pen).presets[1],
            highlighter: tool_size_spec(ToolKind::Highlighter).presets[1],
            mosaic: tool_size_spec(ToolKind::Mosaic).presets[1],
            text: tool_size_spec(ToolKind::Text).presets[1],
            step_number: tool_size_spec(ToolKind::StepNumber).presets[1],
            eraser: tool_size_spec(ToolKind::Eraser).presets[1],
        }
    }
}

impl ToolWidths {
    pub fn get(&self, tool: ToolKind) -> f32 {
        match tool {
            ToolKind::Highlighter => self.highlighter,
            ToolKind::Mosaic => self.mosaic,
            ToolKind::Text => self.text,
            ToolKind::StepNumber => self.step_number,
            ToolKind::Eraser => self.eraser,
            _ => self.stroke,
        }
    }

    pub fn set(&mut self, tool: ToolKind, width: f32) {
        let spec = tool_size_spec(tool);
        let clamped = width.clamp(spec.min, spec.max);
        match tool {
            ToolKind::Highlighter => self.highlighter = clamped,
            ToolKind::Mosaic => self.mosaic = clamped,
            ToolKind::Text => self.text = clamped,
            ToolKind::StepNumber => self.step_number = clamped,
            ToolKind::Eraser => self.eraser = clamped,
            _ => self.stroke = clamped,
        }
    }
}

fn matching_preset_idx(spec: ToolSizeSpec, width: f32) -> Option<usize> {
    spec.presets.iter().position(|&s| (s - width).abs() < 0.35)
}

pub const fn tool_size_spec(tool: ToolKind) -> ToolSizeSpec {
    match tool {
        ToolKind::Highlighter => ToolSizeSpec {
            presets: [4.0, 8.0, 14.0],
            labels: ["小号 (4px)", "中号 (8px)", "大号 (14px)"],
            min: 2.0,
            max: 36.0,
        },
        ToolKind::Mosaic => ToolSizeSpec {
            presets: [10.0, 18.0, 30.0],
            labels: ["小号 (10px)", "中号 (18px)", "大号 (30px)"],
            min: 6.0,
            max: 60.0,
        },
        ToolKind::Text => ToolSizeSpec {
            presets: [16.0, 24.0, 36.0],
            labels: ["小号 (16px)", "中号 (24px)", "大号 (36px)"],
            min: 12.0,
            max: 72.0,
        },
        ToolKind::StepNumber => ToolSizeSpec {
            presets: [20.0, 28.0, 40.0],
            labels: ["小号 (20px)", "中号 (28px)", "大号 (40px)"],
            min: 16.0,
            max: 64.0,
        },
        ToolKind::Eraser => ToolSizeSpec {
            presets: [10.0, 18.0, 30.0],
            labels: ["小号 (10px)", "中号 (18px)", "大号 (30px)"],
            min: 4.0,
            max: 60.0,
        },
        _ => ToolSizeSpec {
            presets: STROKE_SIZES,
            labels: ["小号 (2.5px)", "中号 (5px)", "大号 (9px)"],
            min: STROKE_MIN,
            max: STROKE_MAX,
        },
    }
}

pub fn hsv_to_rgba(h: f32, s: f32, v: f32) -> ColorRgba {
    let h = (h % 360.0 + 360.0) % 360.0;
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    ColorRgba::new(r1 + m, g1 + m, b1 + m, 1.0)
}

pub fn rgba_to_hsv(col: ColorRgba) -> (f32, f32, f32) {
    let max = col.r.max(col.g).max(col.b);
    let min = col.r.min(col.g).min(col.b);
    let d = max - min;
    let h = if d <= 1e-5 {
        0.0
    } else if (max - col.r).abs() <= 1e-5 {
        60.0 * (((col.g - col.b) / d) % 6.0)
    } else if (max - col.g).abs() <= 1e-5 {
        60.0 * ((col.b - col.r) / d + 2.0)
    } else {
        60.0 * ((col.r - col.g) / d + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max <= 1e-5 { 0.0 } else { d / max };
    (h, s, max)
}

/// All coordinates are stored in virtual-desktop absolute physical pixels so
/// resizing the selection border afterwards never shifts annotations.
#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    Freehand {
        points: Vec<(f32, f32)>,
        color: ColorRgba,
        width: f32,
        is_highlighter: bool,
    },
    Line {
        start: (f32, f32),
        end: (f32, f32),
        color: ColorRgba,
        width: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        color: ColorRgba,
        width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: ColorRgba,
        width: f32,
    },
    Rect {
        p1: (f32, f32),
        p2: (f32, f32),
        color: ColorRgba,
        width: f32,
    },
    Ellipse {
        p1: (f32, f32),
        p2: (f32, f32),
        color: ColorRgba,
        width: f32,
    },
    StepNumber {
        center: (f32, f32),
        number: u32,
        color: ColorRgba,
        radius: f32,
        style: StepStyle,
        kind: StepKind,
    },
    Text {
        pos: (f32, f32),
        text: String,
        color: ColorRgba,
        font_size: f32,
        measured_size: Option<(f32, f32)>,
    },
    Mosaic {
        points: Vec<(f32, f32)>,
        radius: f32,
        blur: bool,
    },
    EraseStroke {
        points: Vec<(f32, f32)>,
        width: f32,
    },
}

impl Annotation {
    pub fn hit_test(&self, x: f32, y: f32) -> bool {
        const TOL: f32 = 10.0;
        match self {
            Self::Freehand { points, width, .. } => {
                let r = (*width * 0.5).max(TOL);
                points.windows(2).any(|w| dist_point_seg(x, y, w[0], w[1]) <= r)
                    || points.first().is_some_and(|p| (p.0 - x).hypot(p.1 - y) <= r)
            }
            Self::Mosaic { points, radius, .. } => {
                let r = (*radius).max(TOL);
                points.windows(2).any(|w| dist_point_seg(x, y, w[0], w[1]) <= r)
                    || points.first().is_some_and(|p| (p.0 - x).hypot(p.1 - y) <= r)
            }
            Self::EraseStroke { .. } => false,
            Self::Line { start, end, width, .. } => {
                dist_point_seg(x, y, *start, *end) <= (*width * 0.5).max(TOL)
            }
            Self::Polyline { points, width, .. } => {
                let r = (*width * 0.5).max(TOL);
                points.windows(2).any(|w| dist_point_seg(x, y, w[0], w[1]) <= r)
                    || points.first().is_some_and(|p| (p.0 - x).hypot(p.1 - y) <= r)
            }
            Self::Arrow { start, end, width, .. } => {
                dist_point_seg(x, y, *start, *end) <= (*width * 2.0).max(TOL)
            }
            Self::Rect { p1, p2, width, .. } => {
                let l = p1.0.min(p2.0);
                let r = p1.0.max(p2.0);
                let t = p1.1.min(p2.1);
                let b = p1.1.max(p2.1);
                let pad = (*width * 0.5).max(TOL);
                let outer = x >= l - pad && x <= r + pad && y >= t - pad && y <= b + pad;
                let inner = x > l + pad && x < r - pad && y > t + pad && y < b - pad;
                outer && !inner
            }
            Self::Ellipse { p1, p2, width, .. } => {
                let cx = (p1.0 + p2.0) * 0.5;
                let cy = (p1.1 + p2.1) * 0.5;
                let rx = ((p2.0 - p1.0).abs() * 0.5).max(1.0);
                let ry = ((p2.1 - p1.1).abs() * 0.5).max(1.0);
                let norm = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
                let ring = ((*width * 0.5).max(TOL)) / rx.min(ry);
                (norm - 1.0).abs() <= ring.max(0.15)
            }
            Self::StepNumber { center, radius, .. } => {
                (x - center.0).hypot(y - center.1) <= *radius + 4.0
            }
            Self::Text { pos, text, font_size, measured_size, .. } => {
                let (w, h) = measured_size.unwrap_or_else(|| estimate_text_size(text, *font_size));
                x >= pos.0 - 6.0 && x <= pos.0 + w + 6.0 && y >= pos.1 - 6.0 && y <= pos.1 + h + 6.0
            }
        }
    }

    pub fn bounding_box(&self) -> (f32, f32, f32, f32) {
        match self {
            Self::Freehand { points, width, .. } => {
                let pad = width * 0.5 + 4.0;
                points_bbox(points, pad)
            }
            Self::Mosaic { points, radius, .. } => points_bbox(points, *radius + 4.0),
            Self::EraseStroke { points, width } => points_bbox(points, *width * 0.5 + 4.0),
            Self::Polyline { points, width, .. } => {
                let pad = width * 0.5 + 4.0;
                points_bbox(points, pad)
            }
            Self::Line { start, end, width, .. } => {
                let pad = width * 0.5 + 4.0;
                (
                    start.0.min(end.0) - pad,
                    start.1.min(end.1) - pad,
                    start.0.max(end.0) + pad,
                    start.1.max(end.1) + pad,
                )
            }
            Self::Arrow { start, end, .. } => (
                start.0.min(end.0) - 8.0,
                start.1.min(end.1) - 8.0,
                start.0.max(end.0) + 8.0,
                start.1.max(end.1) + 8.0,
            ),
            Self::Rect { p1, p2, .. } | Self::Ellipse { p1, p2, .. } => (
                p1.0.min(p2.0) - 4.0,
                p1.1.min(p2.1) - 4.0,
                p1.0.max(p2.0) + 4.0,
                p1.1.max(p2.1) + 4.0,
            ),
            Self::StepNumber { center, radius, .. } => (
                center.0 - radius - 4.0,
                center.1 - radius - 4.0,
                center.0 + radius + 4.0,
                center.1 + radius + 4.0,
            ),
            Self::Text { pos, text, font_size, measured_size, .. } => {
                let (w, h) = measured_size.unwrap_or_else(|| estimate_text_size(text, *font_size));
                (pos.0 - 4.0, pos.1 - 4.0, pos.0 + w + 4.0, pos.1 + h + 4.0)
            }
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Self::Freehand { points, .. }
            | Self::Polyline { points, .. }
            | Self::Mosaic { points, .. }
            | Self::EraseStroke { points, .. } => {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Self::Line { start, end, .. } | Self::Arrow { start, end, .. } => {
                start.0 += dx;
                start.1 += dy;
                end.0 += dx;
                end.1 += dy;
            }
            Self::Rect { p1, p2, .. } | Self::Ellipse { p1, p2, .. } => {
                p1.0 += dx;
                p1.1 += dy;
                p2.0 += dx;
                p2.1 += dy;
            }
            Self::StepNumber { center, .. } => {
                center.0 += dx;
                center.1 += dy;
            }
            Self::Text { pos, .. } => {
                pos.0 += dx;
                pos.1 += dy;
            }
        }
    }

    pub fn set_color(&mut self, new_color: ColorRgba) {
        match self {
            Self::Freehand { color, .. }
            | Self::Line { color, .. }
            | Self::Polyline { color, .. }
            | Self::Arrow { color, .. }
            | Self::Rect { color, .. }
            | Self::Ellipse { color, .. }
            | Self::StepNumber { color, .. }
            | Self::Text { color, .. } => *color = new_color,
            Self::Mosaic { .. } | Self::EraseStroke { .. } => {}
        }
    }

    pub fn control_points(&self) -> Vec<(f32, f32)> {
        match self {
            Self::Rect { p1, p2, .. } | Self::Ellipse { p1, p2, .. } => {
                vec![(p1.0, p1.1), (p2.0, p1.1), (p2.0, p2.1), (p1.0, p2.1)]
            }
            Self::Line { start, end, .. } | Self::Arrow { start, end, .. } => {
                vec![*start, *end]
            }
            Self::Polyline { points, .. } => points.clone(),
            _ => Vec::new(),
        }
    }

    pub fn hit_test_control_point(&self, x: f32, y: f32, radius: f32) -> Option<usize> {
        self.control_points()
            .into_iter()
            .enumerate()
            .filter_map(|(i, (px, py))| {
                let d = (x - px).hypot(y - py);
                (d <= radius).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    pub fn set_control_point(&mut self, handle_idx: usize, pt: (f32, f32), shift: bool) {
        match self {
            Self::Rect { p1, p2, .. } | Self::Ellipse { p1, p2, .. } => match handle_idx {
                0 => *p1 = pt,
                1 => {
                    p2.0 = pt.0;
                    p1.1 = pt.1;
                }
                2 => *p2 = pt,
                3 => {
                    p1.0 = pt.0;
                    p2.1 = pt.1;
                }
                _ => {}
            },
            Self::Line { start, end, .. } | Self::Arrow { start, end, .. } => match handle_idx {
                0 => *start = if shift { snap_angle_45(*end, pt) } else { pt },
                1 => *end = if shift { snap_angle_45(*start, pt) } else { pt },
                _ => {}
            },
            Self::Polyline { points, .. } => {
                if handle_idx < points.len() {
                    let next = if shift && points.len() >= 2 {
                        let anchor = if handle_idx > 0 {
                            points[handle_idx - 1]
                        } else {
                            points[1]
                        };
                        snap_angle_45(anchor, pt)
                    } else {
                        pt
                    };
                    points[handle_idx] = next;
                }
            }
            _ => {}
        }
    }
}

pub fn snap_angle_45(origin: (f32, f32), pt: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (pt.0 - origin.0, pt.1 - origin.1);
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return pt;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    (origin.0 + len * snapped.cos(), origin.1 + len * snapped.sin())
}

fn points_bbox(points: &[(f32, f32)], pad: f32) -> (f32, f32, f32, f32) {
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for &(x, y) in points {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if points.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (min_x - pad, min_y - pad, max_x + pad, max_y + pad)
}

fn dist_point_seg(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-4 {
        return (px - a.0).hypot(py - a.1);
    }
    let t = (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0);
    let proj_x = a.0 + t * dx;
    let proj_y = a.1 + t * dy;
    (px - proj_x).hypot(py - proj_y)
}

#[derive(Debug, Clone)]
pub enum UndoAction {
    Add(Annotation),
    Remove { index: usize, item: Annotation },
    Replace { index: usize, old: Annotation, new: Annotation },
}

#[derive(Debug, Clone)]
pub struct ActiveTextEdit {
    pub pos: (f32, f32),
    pub committed: String,
    pub preedit: String,
    pub color: ColorRgba,
    pub font_size: f32,
    pub editing_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum AnnotationEditMode {
    Move { last_pt: (f32, f32) },
    DragHandle { handle_idx: usize },
}

#[derive(Debug, Clone)]
pub struct SelectedAnnotationEdit {
    pub index: usize,
    pub original: Annotation,
    pub mode: AnnotationEditMode,
}

#[derive(Debug)]
pub struct AnnotationStore {
    pub items: Vec<Annotation>,
    pub undo_stack: Vec<UndoAction>,
    pub redo_stack: Vec<UndoAction>,
    pub selected_index: Option<usize>,
    pub active_tool: ToolKind,
    pub active_color_idx: Option<usize>,
    pub active_color: ColorRgba,
    pub custom_color: Option<ColorRgba>,
    pub picker_hsv: (f32, f32, f32),
    pub color_picker_open: bool,
    pub active_size_idx: Option<usize>,
    pub stroke_width: f32,
    pub tool_widths: ToolWidths,
    pub mosaic_blur: bool,
    pub eraser_object_mode: bool,
    pub step_style: StepStyle,
    pub step_kind: StepKind,
    pub next_step_number: u32,
    pub draft: Option<Annotation>,
    pub active_text: Option<ActiveTextEdit>,
    /// Active drag operation on a selected annotation (whole move or handle resize).
    pub editing_selected: Option<SelectedAnnotationEdit>,
}

impl Default for AnnotationStore {
    fn default() -> Self {
        Self::with_tool_widths(ToolWidths::default(), false)
    }
}

impl AnnotationStore {
    pub fn with_tool_widths(tool_widths: ToolWidths, mosaic_blur: bool) -> Self {
        let initial_color = PALETTE[0];
        let spec = tool_size_spec(ToolKind::None);
        let stroke_width = tool_widths.get(ToolKind::None).clamp(spec.min, spec.max);
        Self {
            items: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_index: None,
            active_tool: ToolKind::None,
            active_color_idx: Some(0),
            active_color: initial_color,
            custom_color: None,
            picker_hsv: rgba_to_hsv(initial_color),
            color_picker_open: false,
            active_size_idx: matching_preset_idx(spec, stroke_width),
            stroke_width,
            tool_widths,
            mosaic_blur,
            eraser_object_mode: false,
            step_style: StepStyle::default(),
            step_kind: StepKind::default(),
            next_step_number: 1,
            draft: None,
            active_text: None,
            editing_selected: None,
        }
    }

    pub fn current_color(&self) -> ColorRgba {
        self.active_color
    }

    pub fn current_stroke_width(&self) -> f32 {
        self.stroke_width
    }

    pub fn size_spec(&self) -> ToolSizeSpec {
        tool_size_spec(self.active_tool)
    }

    fn sync_active_tool_size(&mut self) {
        let spec = self.size_spec();
        let width = self.tool_widths.get(self.active_tool).clamp(spec.min, spec.max);
        self.stroke_width = width;
        self.active_size_idx = matching_preset_idx(spec, width);
    }

    pub fn select_tool(&mut self, kind: ToolKind) {
        self.active_tool = if self.active_tool == kind {
            ToolKind::None
        } else {
            kind
        };
        self.selected_index = None;
        if matches!(
            self.active_tool,
            ToolKind::None | ToolKind::Mosaic | ToolKind::Eraser
        ) {
            self.color_picker_open = false;
        }
        self.sync_active_tool_size();
    }

    pub fn set_preset_size(&mut self, idx: usize) {
        let spec = self.size_spec();
        let i = idx % spec.presets.len();
        let width = spec.presets[i];
        self.tool_widths.set(self.active_tool, width);
        self.active_size_idx = Some(i);
        self.stroke_width = width;
    }

    pub fn set_custom_stroke_width(&mut self, width: f32) {
        let spec = self.size_spec();
        let clamped = width.clamp(spec.min, spec.max);
        self.tool_widths.set(self.active_tool, clamped);
        self.stroke_width = clamped;
        self.active_size_idx = matching_preset_idx(spec, clamped);
    }

    pub fn set_preset_color(&mut self, idx: usize) {
        let i = idx % PALETTE.len();
        self.active_color_idx = Some(i);
        self.active_color = PALETTE[i];
        self.picker_hsv = rgba_to_hsv(self.active_color);
    }

    pub fn set_hsv_color(&mut self, h: f32, s: f32, v: f32) {
        self.picker_hsv = (h.clamp(0.0, 360.0), s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let color = hsv_to_rgba(self.picker_hsv.0, self.picker_hsv.1, self.picker_hsv.2);
        self.active_color = color;
        self.custom_color = Some(color);
        self.active_color_idx = None;
    }

    pub fn select_custom_color(&mut self) {
        if let Some(color) = self.custom_color {
            self.active_color_idx = None;
            self.active_color = color;
            self.picker_hsv = rgba_to_hsv(color);
        }
    }

    pub fn set_step_style(&mut self, next_style: StepStyle) {
        self.step_style = next_style;
        if let Some(idx) = self.selected_index
            && let Some(old) = self.items.get(idx).cloned()
            && let Some(Annotation::StepNumber { style, .. }) = self.items.get_mut(idx)
        {
            *style = next_style;
            self.commit_replace(idx, old);
        }
    }

    pub fn set_step_kind(&mut self, next_kind: StepKind) {
        self.step_kind = next_kind;
        if let Some(idx) = self.selected_index
            && let Some(old) = self.items.get(idx).cloned()
            && let Some(Annotation::StepNumber { kind, .. }) = self.items.get_mut(idx)
        {
            *kind = next_kind;
            self.commit_replace(idx, old);
        }
    }

    pub fn reset_step_number(&mut self) {
        self.next_step_number = 1;
    }

    pub fn push_add(&mut self, item: Annotation) {
        self.items.push(item.clone());
        self.undo_stack.push(UndoAction::Add(item));
        self.redo_stack.clear();
    }

    pub fn remove_at(&mut self, idx: usize) {
        if idx < self.items.len() {
            let item = self.items.remove(idx);
            self.undo_stack.push(UndoAction::Remove { index: idx, item });
            self.redo_stack.clear();
            if self.selected_index == Some(idx) {
                self.selected_index = None;
            }
        }
    }

    pub fn commit_replace(&mut self, idx: usize, old: Annotation) {
        if let Some(cur) = self.items.get(idx).cloned()
            && cur != old
        {
            self.undo_stack.push(UndoAction::Replace {
                index: idx,
                old,
                new: cur,
            });
            self.redo_stack.clear();
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(action) = self.undo_stack.pop() else {
            return false;
        };
        match action.clone() {
            UndoAction::Add(item) => {
                self.items.pop();
                if let Annotation::StepNumber { number, .. } = item {
                    self.next_step_number = number;
                }
            }
            UndoAction::Remove { index, item } => {
                let idx = index.min(self.items.len());
                self.items.insert(idx, item);
            }
            UndoAction::Replace { index, old, .. } => {
                if index < self.items.len() {
                    self.items[index] = old;
                }
            }
        }
        self.selected_index = None;
        self.redo_stack.push(action);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(action) = self.redo_stack.pop() else {
            return false;
        };
        match action.clone() {
            UndoAction::Add(item) => {
                if let Annotation::StepNumber { number, .. } = item {
                    self.next_step_number = number + 1;
                }
                self.items.push(item);
            }
            UndoAction::Remove { index, .. } => {
                if index < self.items.len() {
                    self.items.remove(index);
                }
            }
            UndoAction::Replace { index, new, .. } => {
                if index < self.items.len() {
                    self.items[index] = new;
                }
            }
        }
        self.selected_index = None;
        self.undo_stack.push(action);
        true
    }

    pub fn commit_active_polyline(&mut self, include_preview: bool) {
        if let Some(Annotation::Polyline { mut points, color, width }) = self.draft.take() {
            if include_preview {
                if points.len() >= 2 {
                    let a = points[points.len() - 2];
                    let b = points[points.len() - 1];
                    if (a.0 - b.0).hypot(a.1 - b.1) < 2.0 {
                        points.pop();
                    }
                }
            } else {
                points.pop();
            }
            if points.len() >= 2 {
                self.push_add(Annotation::Polyline { points, color, width });
            }
        }
    }

    pub fn commit_active_text(&mut self) {
        let Some(edit) = self.active_text.take() else {
            return;
        };
        let full = format!("{}{}", edit.committed, edit.preedit);
        if let Some(idx) = edit.editing_index {
            if full.trim().is_empty() {
                self.remove_at(idx);
            } else if let Some(old) = self.items.get(idx).cloned() {
                let preserved_size = match &old {
                    Annotation::Text { text, font_size, measured_size, .. }
                        if *text == full && (*font_size - edit.font_size).abs() < f32::EPSILON =>
                    {
                        *measured_size
                    }
                    _ => None,
                };
                self.items[idx] = Annotation::Text {
                    pos: edit.pos,
                    text: full,
                    color: edit.color,
                    font_size: edit.font_size,
                    measured_size: preserved_size,
                };
                self.commit_replace(idx, old);
            }
            return;
        }
        if !full.trim().is_empty() {
            self.push_add(Annotation::Text {
                pos: edit.pos,
                text: full,
                color: edit.color,
                font_size: edit.font_size,
                measured_size: None,
            });
        }
    }

    pub fn hit_test_topmost(&self, x: f32, y: f32) -> Option<usize> {
        self.items
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, item)| item.hit_test(x, y).then_some(i))
    }

    pub fn recolor_selected(&mut self, color: ColorRgba) {
        if let Some(idx) = self.selected_index
            && let Some(old) = self.items.get(idx).cloned()
        {
            self.items[idx].set_color(color);
            self.commit_replace(idx, old);
        }
    }
}

fn estimate_text_size(text: &str, font_size: f32) -> (f32, f32) {
    let lines = text.split('\n').count().max(1) as f32;
    let max_units = text
        .split('\n')
        .map(|l| {
            l.trim_end_matches('\r')
                .chars()
                .map(|c| if c.is_ascii() { 0.62 } else { 1.05 })
                .sum::<f32>()
        })
        .fold(0.0f32, f32::max);
    let w = (max_units * font_size).max(font_size * 0.8);
    let h = (lines * font_size * 1.35).max(font_size + 4.0);
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_text(text: &str) -> Annotation {
        Annotation::Text {
            pos: (100.0, 200.0),
            text: text.to_string(),
            color: PALETTE[0],
            font_size: 24.0,
            measured_size: None,
        }
    }

    #[test]
    fn reedit_existing_text_replaces_in_place_and_supports_undo_redo() {
        let mut store = AnnotationStore::default();
        store.push_add(sample_text("hello"));
        assert_eq!(store.items.len(), 1);
        assert_eq!(store.undo_stack.len(), 1);

        store.active_text = Some(ActiveTextEdit {
            pos: (100.0, 200.0),
            committed: "hello world".to_string(),
            preedit: String::new(),
            color: PALETTE[0],
            font_size: 24.0,
            editing_index: Some(0),
        });
        store.commit_active_text();

        assert_eq!(store.items.len(), 1);
        assert_eq!(store.items[0], sample_text("hello world"));
        assert_eq!(store.undo_stack.len(), 2);

        assert!(store.undo());
        assert_eq!(store.items[0], sample_text("hello"));

        assert!(store.redo());
        assert_eq!(store.items[0], sample_text("hello world"));
    }

    #[test]
    fn commit_polyline_right_click_cancels_last_segment_and_enter_keeps_it() {
        let mut store = AnnotationStore::default();
        store.draft = Some(Annotation::Polyline {
            points: vec![(0.0, 0.0), (50.0, 0.0), (80.0, 40.0)],
            color: PALETTE[0],
            width: 3.0,
        });
        store.commit_active_polyline(false);
        assert_eq!(
            store.items,
            vec![Annotation::Polyline {
                points: vec![(0.0, 0.0), (50.0, 0.0)],
                color: PALETTE[0],
                width: 3.0,
            }]
        );

        store.draft = Some(Annotation::Polyline {
            points: vec![(0.0, 0.0), (50.0, 0.0)],
            color: PALETTE[0],
            width: 3.0,
        });
        store.commit_active_polyline(false);
        assert_eq!(store.items.len(), 1);

        store.draft = Some(Annotation::Polyline {
            points: vec![(0.0, 0.0), (50.0, 0.0), (80.0, 40.0)],
            color: PALETTE[0],
            width: 3.0,
        });
        store.commit_active_polyline(true);
        assert_eq!(
            store.items.last(),
            Some(&Annotation::Polyline {
                points: vec![(0.0, 0.0), (50.0, 0.0), (80.0, 40.0)],
                color: PALETTE[0],
                width: 3.0,
            })
        );
    }

    #[test]
    fn reedit_unchanged_text_does_not_push_undo() {
        let mut store = AnnotationStore::default();
        store.push_add(sample_text("same"));
        assert_eq!(store.undo_stack.len(), 1);

        store.active_text = Some(ActiveTextEdit {
            pos: (100.0, 200.0),
            committed: "same".to_string(),
            preedit: String::new(),
            color: PALETTE[0],
            font_size: 24.0,
            editing_index: Some(0),
        });
        store.commit_active_text();

        assert_eq!(store.items.len(), 1);
        assert_eq!(store.undo_stack.len(), 1);
    }

    #[test]
    fn reedit_cleared_text_removes_annotation_and_can_undo() {
        let mut store = AnnotationStore::default();
        store.push_add(sample_text("remove me"));

        store.active_text = Some(ActiveTextEdit {
            pos: (100.0, 200.0),
            committed: "   ".to_string(),
            preedit: String::new(),
            color: PALETTE[0],
            font_size: 24.0,
            editing_index: Some(0),
        });
        store.commit_active_text();

        assert!(store.items.is_empty());
        assert!(store.undo());
        assert_eq!(store.items.len(), 1);
        assert_eq!(store.items[0], sample_text("remove me"));
    }

    #[test]
    fn switching_tools_preserves_independent_widths_in_both_directions() {
        let mut store = AnnotationStore::default();

        store.select_tool(ToolKind::Pen);
        store.set_custom_stroke_width(1.5);
        assert_eq!(store.current_stroke_width(), 1.5);
        assert_eq!(store.active_size_idx, None);

        store.select_tool(ToolKind::Highlighter);
        assert_eq!(store.current_stroke_width(), 8.0);
        assert_eq!(store.active_size_idx, Some(1));
        store.set_custom_stroke_width(11.0);
        assert_eq!(store.current_stroke_width(), 11.0);
        assert_eq!(store.active_size_idx, None);

        store.select_tool(ToolKind::Mosaic);
        assert_eq!(store.current_stroke_width(), 18.0);
        assert_eq!(store.active_size_idx, Some(1));
        store.set_custom_stroke_width(42.0);
        assert_eq!(store.current_stroke_width(), 42.0);

        // Toggle Mosaic off -> None -> back on should not clamp Mosaic to stroke max (24).
        store.select_tool(ToolKind::Mosaic);
        assert_eq!(store.active_tool, ToolKind::None);
        store.select_tool(ToolKind::Mosaic);
        assert_eq!(store.current_stroke_width(), 42.0);

        // Reverse switching restores each tool's own width.
        store.select_tool(ToolKind::Highlighter);
        assert_eq!(store.current_stroke_width(), 11.0);
        assert_eq!(store.active_size_idx, None);

        store.select_tool(ToolKind::Pen);
        assert_eq!(store.current_stroke_width(), 1.5);
        assert_eq!(store.active_size_idx, None);

        // Next capture session initialized with saved tool_widths inherits all values.
        let mut next = AnnotationStore::with_tool_widths(store.tool_widths, false);
        next.select_tool(ToolKind::Pen);
        assert_eq!(next.current_stroke_width(), 1.5);
        next.select_tool(ToolKind::Highlighter);
        assert_eq!(next.current_stroke_width(), 11.0);
        next.select_tool(ToolKind::Mosaic);
        assert_eq!(next.current_stroke_width(), 42.0);
    }

    #[test]
    fn format_step_label_supports_number_upper_and_lower() {
        assert_eq!(format_step_label(1, StepKind::Number), "1");
        assert_eq!(format_step_label(27, StepKind::Number), "27");
        assert_eq!(format_step_label(1, StepKind::UpperLetter), "A");
        assert_eq!(format_step_label(26, StepKind::UpperLetter), "Z");
        assert_eq!(format_step_label(27, StepKind::UpperLetter), "AA");
        assert_eq!(format_step_label(1, StepKind::LowerLetter), "a");
        assert_eq!(format_step_label(26, StepKind::LowerLetter), "z");
        assert_eq!(format_step_label(27, StepKind::LowerLetter), "aa");
    }
}
