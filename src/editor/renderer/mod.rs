mod annotations;
mod chrome;
mod icons;

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_LAYER_OPTIONS1_NONE,
    D2D1_LAYER_PARAMETERS1, D2D1_MAP_OPTIONS_READ, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Geometry,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::capture::{DesktopCapture, PhysRect};
use crate::editor::annotation::{AnnotationStore, ColorRgba, StepKind, StepStyle, format_step_label};
use crate::editor::toolbar::ToolbarLayout;
use crate::gpu::GpuContext;
use crate::io::ocr::OcrWordBox;

pub use annotations::measure_text_size;
pub use annotations::draw_all_annotations;

#[inline]
pub(super) const fn pt2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

#[inline]
pub(super) const fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

#[inline]
pub(super) const fn rr(rect: D2D_RECT_F, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r }
}

#[inline]
pub(super) const fn ell(x: f32, y: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: pt2(x, y), radiusX: rx, radiusY: ry }
}

#[inline]
pub(super) const fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

#[inline]
pub(super) unsafe fn solid_brush(
    ctx: &ID2D1DeviceContext,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Result<ID2D1SolidColorBrush> {
    unsafe { ctx.CreateSolidColorBrush(&rgba(r, g, b, a), None) }
}

pub(super) unsafe fn draw_text_str(
    ctx: &ID2D1DeviceContext,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: &D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        ctx.DrawText(
            &wide,
            fmt,
            rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub(super) unsafe fn with_geometry_mask(
    ctx: &ID2D1DeviceContext,
    mask: ID2D1Geometry,
    draw: impl FnOnce(),
) {
    let mut params = D2D1_LAYER_PARAMETERS1 {
        contentBounds: rect_f(-1e6, -1e6, 1e6, 1e6),
        geometricMask: ManuallyDrop::new(Some(mask)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity: 1.0,
        opacityBrush: ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
    };
    unsafe {
        ctx.PushLayer(&params, None);
        draw();
        ctx.PopLayer();
        ManuallyDrop::drop(&mut params.geometricMask);
        ManuallyDrop::drop(&mut params.opacityBrush);
    }
}

pub fn phys_to_d2d(r: PhysRect) -> D2D_RECT_F {
    rect_f(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
}

#[derive(Debug, Clone)]
pub struct OcrOverlayState {
    pub origin: (i32, i32),
    pub words: Vec<OcrWordBox>,
    pub selected: Vec<bool>,
    pub anchor_word: Option<usize>,
    pub banner_text: String,
    pub loading: bool,
}

impl OcrOverlayState {
    pub fn word_screen_rect(&self, w: &OcrWordBox) -> D2D_RECT_F {
        let (ox, oy) = (self.origin.0 as f32, self.origin.1 as f32);
        rect_f(ox + w.x, oy + w.y, ox + w.x + w.w, oy + w.y + w.h)
    }
}

pub struct EditorRenderParams<'a> {
    pub monitor_rect: PhysRect,
    pub bg_bitmap: &'a ID2D1Bitmap1,
    pub mosaic_bitmap: Option<&'a ID2D1Bitmap1>,
    pub cursor_bitmap: Option<(&'a ID2D1Bitmap1, PhysRect)>,
    pub desktop: &'a DesktopCapture,
    pub selection: PhysRect,
    pub hover_rect: Option<PhysRect>,
    pub annotations: &'a AnnotationStore,
    pub hovered_annotation: Option<usize>,
    pub toolbar: &'a ToolbarLayout,
    pub hovered_toolbar_btn: Option<usize>,
    pub ocr_overlay: Option<&'a OcrOverlayState>,
    pub cursor_hint: Option<(i32, i32, &'a str)>,
    pub brush_cursor: Option<(i32, i32, f32)>,
    pub magnifier_pos: Option<(i32, i32)>,
    pub magnifier_rgb_mode: bool,
    pub magnifier_coords_only: bool,
    pub scale_factor: f64,
    pub show_handles: bool,
}

pub fn render_editor_frame(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    p: &EditorRenderParams<'_>,
) -> Result<()> {
    let dst_full = rect_f(0.0, 0.0, p.monitor_rect.width() as f32, p.monitor_rect.height() as f32);
    unsafe {
        ctx.BeginDraw();
        ctx.SetTransform(&Matrix3x2::identity());
        ctx.Clear(Some(&rgba(0.0, 0.0, 0.0, 1.0)));
        ctx.DrawBitmap(p.bg_bitmap, Some(&dst_full), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);

        ctx.SetTransform(&Matrix3x2::translation(-(p.monitor_rect.left as f32), -(p.monitor_rect.top as f32)));

        if let Some((cur_bmp, cur_rect)) = p.cursor_bitmap {
            let r = phys_to_d2d(cur_rect);
            ctx.DrawBitmap(cur_bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        }

        if !p.selection.is_empty() {
            ctx.PushAxisAlignedClip(&phys_to_d2d(p.selection), D2D1_ANTIALIAS_MODE_ALIASED);
            draw_all_annotations(gpu, ctx, p.annotations, p.bg_bitmap, p.mosaic_bitmap, p.monitor_rect)?;
            ctx.PopAxisAlignedClip();
        }

        let active_rect = if !p.selection.is_empty() {
            p.selection
        } else {
            p.hover_rect.unwrap_or_default()
        };

        let dim = solid_brush(ctx, 0.0, 0.0, 0.0, 0.46)?;
        if active_rect.is_empty() {
            ctx.FillRectangle(&phys_to_d2d(p.monitor_rect), &dim);
        } else {
            let (m, s) = (p.monitor_rect, active_rect);
            let bands = [
                (s.top > m.top, rect_f(m.left as f32, m.top as f32, m.right as f32, s.top as f32)),
                (s.bottom < m.bottom, rect_f(m.left as f32, s.bottom as f32, m.right as f32, m.bottom as f32)),
                (s.left > m.left, rect_f(m.left as f32, s.top as f32, s.left as f32, s.bottom as f32)),
                (s.right < m.right, rect_f(s.right as f32, s.top as f32, m.right as f32, s.bottom as f32)),
            ];
            for (cond, r) in bands {
                if cond {
                    ctx.FillRectangle(&r, &dim);
                }
            }
        }

        if !active_rect.is_empty() {
            let accent = solid_brush(ctx, 0.0, 0.68, 1.0, 1.0)?;
            let border = rect_f(
                active_rect.left as f32 + 0.5,
                active_rect.top as f32 + 0.5,
                active_rect.right as f32 - 0.5,
                active_rect.bottom as f32 - 0.5,
            );
            ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            ctx.DrawRectangle(&border, &accent, 1.0, None);
            ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            if p.show_handles && !p.selection.is_empty() && p.ocr_overlay.is_none() {
                draw_selection_handles(ctx, p.selection, &accent, p.scale_factor)?;
            }
            draw_size_badge(gpu, ctx, active_rect, p.monitor_rect, p.scale_factor)?;
        }

        if let Some(ocr) = p.ocr_overlay
            && !p.selection.is_empty()
        {
            chrome::draw_ocr_overlay(gpu, ctx, ocr, p.selection, p.monitor_rect, p.scale_factor)?;
        }

        if !p.selection.is_empty()
            && let Some(idx) = p.hovered_annotation
            && let Some(item) = p.annotations.items.get(idx)
        {
            let hover_brush = solid_brush(ctx, 0.25, 0.85, 1.0, 0.6)?;
            let dash_props = D2D1_STROKE_STYLE_PROPERTIES1 {
                dashStyle: D2D1_DASH_STYLE_DASH,
                ..Default::default()
            };
            let dash_style = gpu.d2d_factory.CreateStrokeStyle(&dash_props, None)?;
            let (l, t, r, b) = item.bounding_box();
            ctx.DrawRectangle(
                &rect_f(l + 0.5, t + 0.5, r - 0.5, b - 0.5),
                &hover_brush,
                1.0,
                &dash_style,
            );
        }

        if !p.selection.is_empty()
            && let Some(idx) = p.annotations.selected_index
            && let Some(item) = p.annotations.items.get(idx)
        {
            let sel_brush = solid_brush(ctx, 0.25, 0.85, 1.0, 0.95)?;
            let handles = item.control_points();
            if handles.is_empty()
                || matches!(
                    item,
                    crate::editor::annotation::Annotation::Rect { .. }
                        | crate::editor::annotation::Annotation::Ellipse { .. }
                )
            {
                let (l, t, r, b) = item.bounding_box();
                ctx.DrawRectangle(&rect_f(l + 0.5, t + 0.5, r - 0.5, b - 0.5), &sel_brush, 1.0, None);
            }
            if !handles.is_empty() {
                let hr = (4.0 * p.scale_factor.clamp(1.0, 2.5)) as f32;
                let white = solid_brush(ctx, 1.0, 1.0, 1.0, 1.0)?;
                for (hx, hy) in handles {
                    let e = ell(hx, hy, hr, hr);
                    ctx.FillEllipse(&e, &white);
                    ctx.DrawEllipse(&e, &sel_brush, 1.5, None);
                }
            }
        }

        if !p.toolbar.main_bar.is_empty() && !p.toolbar.main_bar.intersect(&p.monitor_rect).is_empty() {
            chrome::draw_toolbar(gpu, ctx, p.toolbar, p.annotations, p.hovered_toolbar_btn, p.monitor_rect, p.scale_factor)?;
        }

        if let Some((mx, my)) = p.magnifier_pos
            && p.monitor_rect.contains(mx, my)
        {
            draw_magnifier(gpu, ctx, p.desktop, mx, my, p.monitor_rect, p.magnifier_rgb_mode, p.magnifier_coords_only, p.scale_factor)?;
        }

        if let Some((cx, cy, text)) = p.cursor_hint
            && p.monitor_rect.contains(cx, cy)
        {
            chrome::draw_cursor_hint(gpu, ctx, cx, cy, text, p.monitor_rect, p.scale_factor)?;
        }

        if let Some((cx, cy, radius)) = p.brush_cursor
            && p.monitor_rect.contains(cx, cy)
        {
            draw_brush_cursor(ctx, cx, cy, radius)?;
        }

        ctx.SetTransform(&Matrix3x2::identity());
        ctx.EndDraw(None, None)
    }
}

fn draw_selection_handles(
    ctx: &ID2D1DeviceContext,
    sel: PhysRect,
    accent: &ID2D1SolidColorBrush,
    scale: f64,
) -> Result<()> {
    let r = (3.5 * scale.clamp(1.0, 2.5)) as f32;
    let (l, t, ri, b) = (sel.left as f32, sel.top as f32, sel.right as f32, sel.bottom as f32);
    let (mx, my) = ((l + ri) * 0.5, (t + b) * 0.5);
    unsafe {
        let white = solid_brush(ctx, 1.0, 1.0, 1.0, 1.0)?;
        for (x, y) in [(l, t), (mx, t), (ri, t), (ri, my), (ri, b), (mx, b), (l, b), (l, my)] {
            let e = ell(x, y, r, r);
            ctx.FillEllipse(&e, &white);
            ctx.DrawEllipse(&e, accent, 1.5, None);
        }
    }
    Ok(())
}

fn draw_size_badge(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    sel: PhysRect,
    mon: PhysRect,
    scale: f64,
) -> Result<()> {
    let s = scale.clamp(1.0, 2.5) as f32;
    let text = format!("{} × {}", sel.width(), sel.height());
    let w = (88.0 * s).max((text.len() as f32) * 8.5 * s + 16.0 * s);
    let h = 24.0 * s;
    let x = (sel.left as f32).clamp(mon.left as f32 + 4.0, (mon.right as f32 - w - 4.0).max(mon.left as f32 + 4.0));
    let mut y = sel.top as f32 - h - 6.0 * s;
    if y < mon.top as f32 + 4.0 {
        y = sel.top as f32 + 6.0 * s;
    }
    unsafe {
        let bg = solid_brush(ctx, 0.08, 0.09, 0.11, 0.84)?;
        let fg = solid_brush(ctx, 1.0, 1.0, 1.0, 0.95)?;
        let box_rr = rr(rect_f(x, y, x + w, y + h), 5.0 * s);
        ctx.FillRoundedRectangle(&box_rr, &bg);
        let fmt = create_text_format(gpu, "Segoe UI", 12.0 * s, false, true)?;
        draw_text_str(ctx, &text, &fmt, &box_rr.rect, &fg);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_magnifier(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    desktop: &DesktopCapture,
    cx: i32,
    cy: i32,
    mon: PhysRect,
    rgb_mode: bool,
    coords_only: bool,
    scale: f64,
) -> Result<()> {
    const GRID: i32 = 15;
    const HALF: i32 = GRID / 2;

    let s = scale.clamp(1.0, 2.5) as f32;
    let cell = (10.0 * s).round();
    let img_sz = cell * (GRID as f32);
    let info_h = if coords_only { (24.0 * s).round() } else { (52.0 * s).round() };
    let box_h = img_sz + info_h;
    let offset = (20.0 * s).round();

    let mut left = cx as f32 + offset;
    let mut top = cy as f32 + offset;
    if left + img_sz > mon.right as f32 - 8.0 {
        left = cx as f32 - offset - img_sz;
    }
    if top + box_h > mon.bottom as f32 - 8.0 {
        top = cy as f32 - offset - box_h;
    }
    left = left.max(mon.left as f32 + 4.0);
    top = top.max(mon.top as f32 + 4.0);

    let mut patch = vec![0u8; (GRID * GRID * 4) as usize];
    for dy in -HALF..=HALF {
        for dx in -HALF..=HALF {
            let px = desktop.sample_pixel(cx + dx, cy + dy).unwrap_or([0, 0, 0, 255]);
            let i = (((dy + HALF) * GRID + (dx + HALF)) * 4) as usize;
            patch[i..i + 4].copy_from_slice(&px);
        }
    }
    let center_px = desktop.sample_pixel(cx, cy).unwrap_or([0, 0, 0, 255]);

    unsafe {
        let patch_bmp = gpu.create_premultiplied_bitmap(ctx, GRID as u32, GRID as u32, &patch)?;
        let img_r = rect_f(left, top, left + img_sz, top + img_sz);
        ctx.DrawBitmap(&patch_bmp, Some(&img_r), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);

        let accent = solid_brush(ctx, 0.0, 0.72, 1.0, 0.95)?;
        let bg = solid_brush(ctx, 0.08, 0.09, 0.11, 0.92)?;
        let fg = solid_brush(ctx, 0.95, 0.96, 0.98, 1.0)?;
        let mid_l = left + (HALF as f32) * cell;
        let mid_t = top + (HALF as f32) * cell;
        let info_r = rect_f(left, top + img_sz, left + img_sz, top + box_h);

        ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        ctx.DrawRectangle(&rect_f(mid_l + 0.5, mid_t + 0.5, mid_l + cell - 0.5, mid_t + cell - 0.5), &accent, 1.5, None);
        ctx.FillRectangle(&info_r, &bg);
        ctx.DrawRectangle(&rect_f(left + 0.5, top + 0.5, left + img_sz - 0.5, top + box_h - 0.5), &accent, 1.0, None);
        ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let fmt = create_text_format(gpu, "Consolas", 10.0 * s, false, coords_only)?;
        let label = if coords_only {
            format!("({cx}, {cy})")
        } else {
            let color_str = if rgb_mode {
                format!("RGB({}, {}, {})", center_px[2], center_px[1], center_px[0])
            } else {
                format!("#{:02X}{:02X}{:02X}", center_px[2], center_px[1], center_px[0])
            };
            format!("({cx}, {cy})\n{color_str}\nShift 切换 · C 复制色号")
        };
        let text_r = if coords_only {
            info_r
        } else {
            rect_f(info_r.left + 6.0 * s, info_r.top + 4.0 * s, info_r.right - 4.0 * s, info_r.bottom - 2.0 * s)
        };
        draw_text_str(ctx, &label, &fmt, &text_r, &fg);
    }
    Ok(())
}

fn draw_brush_cursor(ctx: &ID2D1DeviceContext, cx: i32, cy: i32, radius: f32) -> Result<()> {
    let (x, y, r) = (cx as f32 + 0.5, cy as f32 + 0.5, radius.max(2.0));
    unsafe {
        let dark = solid_brush(ctx, 0.0, 0.0, 0.0, 0.85)?;
        let white = solid_brush(ctx, 1.0, 1.0, 1.0, 0.98)?;
        let tint = solid_brush(ctx, 1.0, 1.0, 1.0, 0.08)?;
        ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        ctx.FillEllipse(&ell(x, y, r, r), &tint);
        ctx.DrawEllipse(&ell(x, y, r + 0.75, r + 0.75), &dark, 1.5, None);
        ctx.DrawEllipse(&ell(x, y, r, r), &white, 1.2, None);
        if r >= 8.0 {
            ctx.FillEllipse(&ell(x, y, 1.0, 1.0), &dark);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_step_badge(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    number: u32,
    color: ColorRgba,
    radius: f32,
    style: StepStyle,
    kind: StepKind,
    alpha: f32,
) -> Result<()> {
    let r = radius.max(5.0);
    let label = format_step_label(number, kind);
    let font_scale = match (style == StepStyle::Plain, label.len()) {
        (true, 0..=1) => 1.55,
        (true, 2) => 1.25,
        (true, _) => 0.98,
        (false, 0..=1) => 1.15,
        (false, 2) => 0.92,
        (false, _) => 0.72,
    };
    let fmt = create_text_format(gpu, "Microsoft YaHei UI", (r * font_scale).max(7.0), true, true)?;
    let box_r = if style == StepStyle::Plain { r * 1.4 } else { r };
    let text_rect = rect_f(cx - box_r, cy - box_r, cx + box_r, cy + box_r);
    let stroke_w = (r * 0.12).clamp(1.2, 2.5);

    unsafe {
        let mut col = color.to_d2d();
        col.a *= alpha;
        let primary = ctx.CreateSolidColorBrush(&col, None)?;
        let white = solid_brush(ctx, 1.0, 1.0, 1.0, alpha)?;
        ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        match style {
            StepStyle::FilledCircle => {
                let e = ell(cx, cy, r, r);
                ctx.FillEllipse(&e, &primary);
                ctx.DrawEllipse(&e, &white, stroke_w, None);
                draw_text_str(ctx, &label, &fmt, &text_rect, &white);
            }
            StepStyle::SolidCircle => {
                let e = ell(cx, cy, r, r);
                ctx.FillEllipse(&e, &primary);
                draw_text_str(ctx, &label, &fmt, &text_rect, &white);
            }
            StepStyle::OutlinedCircle => {
                let e = ell(cx, cy, r, r);
                let back = solid_brush(ctx, 1.0, 1.0, 1.0, 0.88 * alpha)?;
                ctx.FillEllipse(&e, &back);
                ctx.DrawEllipse(&e, &primary, (r * 0.16).clamp(1.5, 3.2), None);
                draw_text_str(ctx, &label, &fmt, &text_rect, &primary);
            }
            StepStyle::SolidSquare => {
                let box_rr = rr(rect_f(cx - r, cy - r, cx + r, cy + r), (r * 0.36).max(2.5));
                ctx.FillRoundedRectangle(&box_rr, &primary);
                draw_text_str(ctx, &label, &fmt, &text_rect, &white);
            }
            StepStyle::Plain => {
                let shadow = solid_brush(ctx, 0.0, 0.0, 0.0, 0.55 * alpha)?;
                let sh_rect = rect_f(text_rect.left + 1.0, text_rect.top + 1.0, text_rect.right + 1.0, text_rect.bottom + 1.0);
                draw_text_str(ctx, &label, &fmt, &sh_rect, &shadow);
                draw_text_str(ctx, &label, &fmt, &text_rect, &primary);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_step_cursor(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    cx: i32,
    cy: i32,
    number: u32,
    color: ColorRgba,
    radius: f32,
    style: StepStyle,
    kind: StepKind,
) -> Result<()> {
    let (x, y) = (cx as f32 + 0.5, cy as f32 + 0.5);
    let r = radius.max(6.0);
    if style != StepStyle::Plain {
        unsafe {
            let halo = solid_brush(ctx, 0.0, 0.0, 0.0, 0.32)?;
            ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            if style == StepStyle::SolidSquare {
                let hr = r + 0.75;
                ctx.DrawRoundedRectangle(&rr(rect_f(x - hr, y - hr, x + hr, y + hr), (hr * 0.36).max(2.5)), &halo, 1.0, None);
            } else {
                ctx.DrawEllipse(&ell(x, y, r + 0.75, r + 0.75), &halo, 1.0, None);
            }
        }
    }
    draw_step_badge(gpu, ctx, x, y, number, color, r, style, kind, 0.82)
}

/// Renders the step-number preview badge into an offscreen premultiplied BGRA sprite
/// for use as a zero-latency native hardware cursor. Returns `(size, hotspot, pbgra)`.
pub fn render_step_cursor_bgra(
    gpu: &GpuContext,
    number: u32,
    color: ColorRgba,
    radius: f32,
    style: StepStyle,
    kind: StepKind,
) -> Result<(u32, u32, Vec<u8>)> {
    let r = radius.max(6.0);
    let pad = if style == StepStyle::Plain { (r * 0.6).ceil() } else { 4.0 };
    let half = (r + pad).ceil() as u32;
    let size = (half * 2 + 1).max(16);

    let ctx = gpu.create_device_context()?;
    let target = create_target_bitmap(&ctx, size, size)?;
    unsafe {
        ctx.SetTarget(&target);
        ctx.BeginDraw();
        ctx.SetTransform(&Matrix3x2::identity());
        ctx.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
        draw_step_cursor(gpu, &ctx, half as i32, half as i32, number, color, r, style, kind)?;
        ctx.EndDraw(None, None)?;
    }
    let pixels = readback_bitmap(&ctx, &target, size, size)?;
    Ok((size, half, pixels))
}

/// Builds a downscaled (1/6) box-averaged pixelation bitmap for crisp mosaic rendering.
pub fn build_mosaic_bitmap(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Result<ID2D1Bitmap1> {
    const BLOCK: u32 = 6;
    let (sw, sh) = (width.div_ceil(BLOCK).max(1), height.div_ceil(BLOCK).max(1));
    let mut small = vec![0u8; (sw * sh * 4) as usize];
    let w_u = width as usize;

    for sy in 0..sh {
        let (y0, y1) = (sy * BLOCK, (sy * BLOCK + BLOCK).min(height));
        for sx in 0..sw {
            let (x0, x1) = (sx * BLOCK, (sx * BLOCK + BLOCK).min(width));
            let (mut sb, mut sg, mut sr, mut n) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = (y as usize) * w_u;
                for x in x0..x1 {
                    let si = (row + x as usize) * 4;
                    sb += bgra[si] as u32;
                    sg += bgra[si + 1] as u32;
                    sr += bgra[si + 2] as u32;
                    n += 1;
                }
            }
            if n > 0 {
                let di = ((sy * sw + sx) * 4) as usize;
                small[di..di + 4].copy_from_slice(&[(sb / n) as u8, (sg / n) as u8, (sr / n) as u8, 255]);
            }
        }
    }
    gpu.create_premultiplied_bitmap(ctx, sw, sh, &small)
}

/// High-DPI offscreen composite export using the exact same annotation renderer.
pub fn render_export_bgra(
    gpu: &GpuContext,
    desktop: &DesktopCapture,
    selection: PhysRect,
    annotations: &AnnotationStore,
    show_cursor: bool,
) -> std::result::Result<(u32, u32, Vec<u8>), String> {
    let (w, h) = (selection.width().max(1) as u32, selection.height().max(1) as u32);
    let raw_crop = desktop.crop_bgra(selection);

    let ctx = gpu.create_device_context().map_err(|e| format!("创建离屏 D2D 上下文失败: {e}"))?;
    let src_bmp = gpu.create_premultiplied_bitmap(&ctx, w, h, &raw_crop).map_err(|e| format!("创建离屏底图失败: {e}"))?;
    let mos_bmp = build_mosaic_bitmap(gpu, &ctx, w, h, &raw_crop).ok();
    let target = create_target_bitmap(&ctx, w, h).map_err(|e| format!("创建离屏目标位图失败: {e}"))?;

    unsafe {
        ctx.SetTarget(&target);
        ctx.BeginDraw();
        ctx.SetTransform(&Matrix3x2::identity());
        ctx.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
        ctx.DrawBitmap(&src_bmp, Some(&rect_f(0.0, 0.0, w as f32, h as f32)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);

        ctx.SetTransform(&Matrix3x2::translation(-(selection.left as f32), -(selection.top as f32)));
        if show_cursor
            && let Some(ref cur) = desktop.cursor
            && !cur.rect.intersect(&selection).is_empty()
            && let Ok(cbmp) = gpu.create_premultiplied_bitmap(&ctx, cur.rect.width() as u32, cur.rect.height() as u32, &cur.bgra_patch)
        {
            ctx.DrawBitmap(&cbmp, Some(&phys_to_d2d(cur.rect)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        }

        let _ = draw_all_annotations(gpu, &ctx, annotations, &src_bmp, mos_bmp.as_ref(), selection);
        ctx.SetTransform(&Matrix3x2::identity());
        ctx.EndDraw(None, None).map_err(|e| format!("离屏合成 EndDraw 失败: {e}"))?;
    }

    let pixels = readback_bitmap(&ctx, &target, w, h).map_err(|e| format!("回读离屏像素失败: {e}"))?;
    Ok((w, h, pixels))
}

fn create_target_bitmap(ctx: &ID2D1DeviceContext, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    unsafe { ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &props) }
}

fn readback_bitmap(ctx: &ID2D1DeviceContext, src: &ID2D1Bitmap1, w: u32, h: u32) -> Result<Vec<u8>> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        ..Default::default()
    };
    unsafe {
        let cpu_bmp = ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &props)?;
        cpu_bmp.CopyFromBitmap(None, src, None)?;
        let mapped = cpu_bmp.Map(D2D1_MAP_OPTIONS_READ)?;
        let (pitch, row_bytes) = (mapped.pitch as usize, (w as usize) * 4);
        let mut out = vec![0u8; row_bytes * (h as usize)];
        for y in 0..h as usize {
            let src_row = std::slice::from_raw_parts(mapped.bits.add(y * pitch), row_bytes);
            out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
        }
        cpu_bmp.Unmap()?;
        Ok(out)
    }
}

pub fn create_text_format(
    gpu: &GpuContext,
    family: &str,
    size: f32,
    bold: bool,
    centered: bool,
) -> Result<IDWriteTextFormat> {
    let fam_h = windows::core::HSTRING::from(family);
    let weight = if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
    unsafe {
        let fmt = gpu.dwrite_factory.CreateTextFormat(
            &fam_h,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("zh-CN"),
        )?;
        if centered {
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        } else {
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        }
        Ok(fmt)
    }
}
