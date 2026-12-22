use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES1, ID2D1DeviceContext,
    ID2D1SolidColorBrush, ID2D1StrokeStyle1,
};
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use crate::editor::annotation::{ColorRgba, PALETTE, hsv_to_rgba};
use crate::editor::toolbar::ButtonIcon;
use crate::gpu::GpuContext;

use super::{ell, pt2, rect_f, rr, solid_brush};

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_button_icon(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    icon: ButtonIcon,
    cx: f32,
    cy: f32,
    active: bool,
    active_color: ColorRgba,
    custom_color: Option<ColorRgba>,
    step_letters: bool,
    fg: &ID2D1SolidColorBrush,
    s: f32,
) -> Result<()> {
    let sw = 1.55 * s;
    let style = round_stroke(gpu)?;
    let p = |dx: f32, dy: f32| pt2(cx + dx * s, cy + dy * s);

    unsafe {
        match icon {
            ButtonIcon::Rect => {
                ctx.DrawRectangle(&rect_f(cx - 6.5 * s, cy - 5.2 * s, cx + 6.5 * s, cy + 5.2 * s), fg, sw, None);
            }
            ButtonIcon::Ellipse => {
                ctx.DrawEllipse(&ell(cx, cy, 6.6 * s, 5.4 * s), fg, sw, None);
            }
            ButtonIcon::Line => {
                let (p0, p1) = (p(-6.0, 5.5), p(6.0, -5.5));
                ctx.DrawLine(p0, p1, fg, 1.8 * s, &style);
                ctx.FillEllipse(&ell(p0.x, p0.y, 1.8 * s, 1.8 * s), fg);
                ctx.FillEllipse(&ell(p1.x, p1.y, 1.8 * s, 1.8 * s), fg);
            }
            ButtonIcon::Arrow => {
                ctx.DrawLine(p(-6.0, 5.8), p(5.6, -5.8), fg, 1.7 * s, &style);
                stroke_path(gpu, ctx, &[p(0.6, -5.8), p(5.8, -5.8), p(5.8, -0.6)], false, fg, 1.7 * s, &style)?;
            }
            ButtonIcon::Polyline => {
                let pts = [p(-6.5, 4.5), p(-2.0, -4.0), p(2.2, 2.8), p(6.5, -4.8)];
                stroke_path(gpu, ctx, &pts, false, fg, 1.6 * s, &style)?;
                for pt in pts {
                    ctx.FillEllipse(&ell(pt.x, pt.y, 1.6 * s, 1.6 * s), fg);
                }
            }
            ButtonIcon::Pen => {
                let body = [p(-6.4, 6.4), p(-5.0, 1.2), p(2.4, -6.2), p(6.4, -2.2), p(-1.0, 5.2)];
                stroke_path(gpu, ctx, &body, true, fg, 1.75 * s, &style)?;
                ctx.DrawLine(p(0.2, -4.0), p(4.2, 0.0), fg, 1.5 * s, &style);
                ctx.DrawLine(p(-4.6, 1.6), p(-1.4, 4.8), fg, 1.3 * s, &style);
            }
            ButtonIcon::Highlighter => {
                // Thick angled handle
                let handle = [p(-0.8, 0.4), p(3.8, -6.0), p(6.8, -3.6), p(2.2, 2.8)];
                stroke_path(gpu, ctx, &handle, true, fg, 1.75 * s, &style)?;
                // Curved calligraphy/brush tip (no bottom underline)
                let tip = gpu.d2d_factory.CreatePathGeometry()?;
                let sink = tip.Open()?;
                sink.BeginFigure(p(-0.8, 0.4), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: p(-4.4, 1.4),
                    point2: p(-5.0, 4.6),
                    point3: p(-6.8, 6.2),
                });
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: p(-2.6, 6.6),
                    point2: p(1.0, 5.2),
                    point3: p(2.2, 2.8),
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                ctx.FillGeometry(&tip, fg, None);
            }
            ButtonIcon::MosaicBrush => draw_mosaic_brush_icon(ctx, cx, cy, fg, s)?,
            ButtonIcon::Text => {
                ctx.DrawLine(p(-5.5, -5.8), p(5.5, -5.8), fg, 1.8 * s, &style);
                ctx.DrawLine(p(0.0, -5.8), p(0.0, 6.0), fg, 1.8 * s, &style);
                ctx.DrawLine(p(-2.5, 6.0), p(2.5, 6.0), fg, 1.6 * s, &style);
            }
            ButtonIcon::StepNumber => {
                ctx.DrawEllipse(&ell(cx, cy, 6.8 * s, 6.8 * s), fg, sw, None);
                stroke_path(gpu, ctx, &[p(-1.6, -2.0), p(0.4, -3.6), p(0.4, 3.6)], false, fg, 1.5 * s, &style)?;
                ctx.DrawLine(p(-1.8, 3.6), p(2.4, 3.6), fg, 1.4 * s, &style);
            }
            ButtonIcon::Eraser => {
                let mut prev = Matrix3x2::identity();
                ctx.GetTransform(&mut prev);
                let rot = Matrix3x2::translation(-cx, -cy)
                    * Matrix3x2::rotation(-42.0)
                    * Matrix3x2::translation(cx, cy);
                ctx.SetTransform(&(rot * prev));
                let body = rr(rect_f(cx - 6.6 * s, cy - 3.6 * s, cx + 6.6 * s, cy + 3.6 * s), 2.2 * s);
                ctx.DrawRoundedRectangle(&body, fg, sw, None);
                ctx.DrawLine(pt2(cx - 0.8 * s, cy - 3.5 * s), pt2(cx - 0.8 * s, cy + 3.5 * s), fg, 1.35 * s, &style);
                ctx.SetTransform(&prev);
                ctx.DrawLine(p(-1.2, 6.0), p(6.4, 6.0), fg, 1.5 * s, &style);
            }
            ButtonIcon::Trash => {
                ctx.DrawLine(p(-6.0, -4.4), p(6.0, -4.4), fg, sw, &style);
                stroke_path(gpu, ctx, &[p(-2.2, -4.4), p(-2.2, -6.2), p(2.2, -6.2), p(2.2, -4.4)], false, fg, 1.4 * s, &style)?;
                stroke_path(gpu, ctx, &[p(-4.6, -4.4), p(-3.8, 6.2), p(3.8, 6.2), p(4.6, -4.4)], false, fg, sw, &style)?;
                ctx.DrawLine(p(-1.5, -1.6), p(-1.3, 3.6), fg, 1.3 * s, &style);
                ctx.DrawLine(p(1.5, -1.6), p(1.3, 3.6), fg, 1.3 * s, &style);
            }
            ButtonIcon::Undo | ButtonIcon::Redo => {
                let d = if matches!(icon, ButtonIcon::Undo) { 1.0f32 } else { -1.0f32 };
                stroke_path(gpu, ctx, &[p(-2.4 * d, -5.6), p(-6.2 * d, -2.2), p(-2.4 * d, 1.2)], false, fg, sw, &style)?;
                let geo = gpu.d2d_factory.CreatePathGeometry()?;
                let sink = geo.Open()?;
                sink.BeginFigure(p(-5.8 * d, -2.2), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(p(1.6 * d, -2.2));
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: p(6.4 * d, -2.2),
                    point2: p(6.4 * d, 5.2),
                    point3: p(1.4 * d, 5.2),
                });
                sink.AddLine(p(-2.5 * d, 5.2));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                ctx.DrawGeometry(&geo, fg, sw, &style);
            }
            ButtonIcon::Cursor => {
                let ptr = [p(-4.2, -6.2), p(-4.2, 5.2), p(-1.2, 2.4), p(1.4, 6.4), p(3.4, 5.2), p(0.8, 1.2), p(4.6, 1.2)];
                stroke_path(gpu, ctx, &ptr, true, fg, 1.45 * s, &style)?;
            }
            ButtonIcon::Ocr => {
                for &(sx, sy) in &[(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    stroke_path(
                        gpu,
                        ctx,
                        &[p(sx * 6.4, sy * 3.0), p(sx * 6.4, sy * 6.0), p(sx * 3.2, sy * 6.0)],
                        false,
                        fg,
                        1.5 * s,
                        &style,
                    )?;
                }
                ctx.DrawLine(p(-3.6, -1.8), p(3.6, -1.8), fg, 1.5 * s, &style);
                ctx.DrawLine(p(-3.6, 1.8), p(2.0, 1.8), fg, 1.5 * s, &style);
            }
            ButtonIcon::Pin => {
                stroke_path(gpu, ctx, &[p(1.4, -6.2), p(6.2, -1.4), p(4.6, 0.2), p(2.6, -0.4), p(-0.2, 2.4), p(-2.4, 0.2), p(0.4, -2.6), p(-0.2, -4.6)], true, fg, 1.4 * s, &style)?;
                ctx.DrawLine(p(-1.3, 1.3), p(-6.0, 6.0), fg, 1.7 * s, &style);
            }
            ButtonIcon::Save => {
                let outer = [p(-5.8, -6.0), p(3.2, -6.0), p(5.8, -3.4), p(5.8, 6.0), p(-5.8, 6.0)];
                stroke_path(gpu, ctx, &outer, true, fg, sw, &style)?;
                stroke_path(gpu, ctx, &[p(-3.2, -6.0), p(-3.2, -1.8), p(2.2, -1.8), p(2.2, -6.0)], false, fg, 1.3 * s, &style)?;
                ctx.DrawRectangle(&rect_f(cx - 3.4 * s, cy + 1.4 * s, cx + 3.4 * s, cy + 6.0 * s), fg, 1.3 * s, None);
            }
            ButtonIcon::Close => {
                ctx.DrawLine(p(-5.2, -5.2), p(5.2, 5.2), fg, 1.8 * s, &style);
                ctx.DrawLine(p(5.2, -5.2), p(-5.2, 5.2), fg, 1.8 * s, &style);
            }
            ButtonIcon::Copy => {
                ctx.DrawRoundedRectangle(&rr(rect_f(cx - 2.4 * s, cy - 2.4 * s, cx + 6.0 * s, cy + 6.2 * s), 1.3 * s), fg, sw, None);
                stroke_path(
                    gpu,
                    ctx,
                    &[p(-2.4, 2.6), p(-5.8, 2.6), p(-5.8, -6.0), p(2.6, -6.0), p(2.6, -2.4)],
                    false,
                    fg,
                    sw,
                    &style,
                )?;
            }
            ButtonIcon::Swatch(cidx) => {
                draw_swatch_icon(ctx, cx, cy, PALETTE[cidx % PALETTE.len()], active, fg, s)?;
            }
            ButtonIcon::CustomSwatch => {
                draw_swatch_icon(ctx, cx, cy, custom_color.unwrap_or(active_color), active, fg, s)?;
            }
            ButtonIcon::DotSize(sidx) => {
                const DOT_RADII: [f32; 3] = [3.2, 5.0, 7.2];
                let rad = DOT_RADII[sidx % DOT_RADII.len()] * s;
                ctx.FillEllipse(&ell(cx, cy, rad, rad), fg);
            }
            ButtonIcon::MosaicPixel => draw_mosaic_pixel_icon(ctx, cx, cy, fg, s)?,
            ButtonIcon::MosaicBlur => draw_mosaic_blur_icon(gpu, ctx, cx, cy, fg, s)?,
            ButtonIcon::PaletteWheel => draw_palette_wheel_icon(ctx, cx, cy, active_color, s)?,
            ButtonIcon::StepStyle(step_style) => {
                super::draw_step_badge(gpu, ctx, cx, cy, 1, active_color, 7.6 * s, step_style, step_letters, 1.0)?;
            }
            ButtonIcon::StepLettersMode => {
                let fmt = super::create_text_format(gpu, "Microsoft YaHei UI", 11.5 * s, true, true)?;
                let txt = if step_letters { "A" } else { "1" };
                super::draw_text_str(ctx, txt, &fmt, &rect_f(cx - 10.0 * s, cy - 10.0 * s, cx + 10.0 * s, cy + 10.0 * s), fg);
            }
            ButtonIcon::StepReset => {
                // Counter-clockwise reset arrow with a tiny "1"/"A" hint
                let r = 5.4 * s;
                let geo = gpu.d2d_factory.CreatePathGeometry()?;
                let sink = geo.Open()?;
                let start = pt2(cx - r * 0.72, cy - r * 0.68);
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                for deg in [225i32, 270, 315, 360, 405, 450, 495] {
                    let rad = (deg as f32).to_radians();
                    sink.AddLine(pt2(cx + r * rad.cos(), cy + r * rad.sin()));
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                ctx.DrawGeometry(&geo, fg, 1.5 * s, &style);
                stroke_path(
                    gpu,
                    ctx,
                    &[
                        pt2(start.x - 0.6 * s, start.y - 3.0 * s),
                        start,
                        pt2(start.x + 3.0 * s, start.y + 0.3 * s),
                    ],
                    false,
                    fg,
                    1.5 * s,
                    &style,
                )?;
            }
        }
    }
    Ok(())
}

fn round_stroke(gpu: &GpuContext) -> Result<ID2D1StrokeStyle1> {
    let props = D2D1_STROKE_STYLE_PROPERTIES1 {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        ..Default::default()
    };
    unsafe { gpu.d2d_factory.CreateStrokeStyle(&props, None) }
}

unsafe fn stroke_path(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    pts: &[Vector2],
    closed: bool,
    brush: &ID2D1SolidColorBrush,
    width: f32,
    style: &ID2D1StrokeStyle1,
) -> Result<()> {
    if pts.len() < 2 {
        return Ok(());
    }
    unsafe {
        let geo = gpu.d2d_factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLines(&pts[1..]);
        sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        sink.Close()?;
        ctx.DrawGeometry(&geo, brush, width, style);
    }
    Ok(())
}

unsafe fn draw_mosaic_brush_icon(ctx: &ID2D1DeviceContext, cx: f32, cy: f32, fg: &ID2D1SolidColorBrush, s: f32) -> Result<()> {
    unsafe {
        ctx.DrawLine(pt2(cx + 6.4 * s, cy - 6.4 * s), pt2(cx - 0.4 * s, cy + 0.4 * s), fg, 3.8 * s, None);
        ctx.DrawLine(pt2(cx - 2.6 * s, cy - 1.6 * s), pt2(cx + 1.6 * s, cy + 2.6 * s), fg, 1.6 * s, None);
        let (cell, tip_x, tip_y) = (2.4 * s, cx - 7.4 * s, cy + 0.4 * s);
        let dim = solid_brush(ctx, 0.96, 0.97, 0.98, 0.42)?;
        for row in 0..3 {
            for col in 0..3 {
                let (bx, by) = (tip_x + col as f32 * cell, tip_y + row as f32 * cell);
                let br = rect_f(bx, by, bx + cell - 0.4, by + cell - 0.4);
                ctx.FillRectangle(&br, if (row + col) % 2 == 0 { fg } else { &dim });
            }
        }
    }
    Ok(())
}

unsafe fn draw_mosaic_pixel_icon(ctx: &ID2D1DeviceContext, cx: f32, cy: f32, fg: &ID2D1SolidColorBrush, s: f32) -> Result<()> {
    let (cell, grid) = (3.8 * s, 3.8 * s * 3.0);
    let (x0, y0) = (cx - grid * 0.5, cy - grid * 0.5);
    unsafe {
        let dim = solid_brush(ctx, 0.96, 0.97, 0.98, 0.32)?;
        for row in 0..3 {
            for col in 0..3 {
                let (bx, by) = (x0 + col as f32 * cell, y0 + row as f32 * cell);
                let br = rect_f(bx + 0.3 * s, by + 0.3 * s, bx + cell - 0.3 * s, by + cell - 0.3 * s);
                ctx.FillRectangle(&br, if (row + col) % 2 == 0 { fg } else { &dim });
            }
        }
        ctx.DrawRectangle(&rect_f(x0 - 0.5 * s, y0 - 0.5 * s, x0 + grid + 0.5 * s, y0 + grid + 0.5 * s), &dim, 1.0 * s, None);
    }
    Ok(())
}

unsafe fn draw_mosaic_blur_icon(gpu: &GpuContext, ctx: &ID2D1DeviceContext, cx: f32, cy: f32, fg: &ID2D1SolidColorBrush, s: f32) -> Result<()> {
    let (top_y, bot_y, half_w, belly_y) = (cy - 7.0 * s, cy + 6.4 * s, 5.2 * s, cy + 2.2 * s);
    unsafe {
        let geo = gpu.d2d_factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        sink.BeginFigure(pt2(cx, top_y), D2D1_FIGURE_BEGIN_FILLED);
        for seg in [
            D2D1_BEZIER_SEGMENT { point1: pt2(cx + half_w * 0.45, cy - 2.0 * s), point2: pt2(cx + half_w, belly_y - 1.2 * s), point3: pt2(cx + half_w, belly_y) },
            D2D1_BEZIER_SEGMENT { point1: pt2(cx + half_w, bot_y), point2: pt2(cx + half_w * 0.55, bot_y), point3: pt2(cx, bot_y) },
            D2D1_BEZIER_SEGMENT { point1: pt2(cx - half_w * 0.55, bot_y), point2: pt2(cx - half_w, bot_y), point3: pt2(cx - half_w, belly_y) },
            D2D1_BEZIER_SEGMENT { point1: pt2(cx - half_w, belly_y - 1.2 * s), point2: pt2(cx - half_w * 0.45, cy - 2.0 * s), point3: pt2(cx, top_y) },
        ] {
            sink.AddBezier(&seg);
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let soft_fill = solid_brush(ctx, 0.96, 0.97, 0.98, 0.28)?;
        let inner_glow = solid_brush(ctx, 0.96, 0.97, 0.98, 0.60)?;
        ctx.FillGeometry(&geo, &soft_fill, None);
        ctx.FillEllipse(&ell(cx, belly_y + 0.6 * s, 2.6 * s, 2.6 * s), &inner_glow);
        ctx.DrawGeometry(&geo, fg, 1.4 * s, None);
    }
    Ok(())
}

unsafe fn draw_swatch_icon(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    color: ColorRgba,
    active: bool,
    fg: &ID2D1SolidColorBrush,
    s: f32,
) -> Result<()> {
    let rad = 7.0 * s;
    unsafe {
        let sw_b = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
        let edge_b = solid_brush(ctx, 1.0, 1.0, 1.0, 0.28)?;
        ctx.FillEllipse(&ell(cx, cy, rad, rad), &sw_b);
        ctx.DrawEllipse(&ell(cx, cy, rad, rad), &edge_b, 1.0, None);
        if active {
            ctx.DrawEllipse(&ell(cx, cy, rad + 2.2 * s, rad + 2.2 * s), fg, 1.6 * s, None);
        }
    }
    Ok(())
}

unsafe fn draw_palette_wheel_icon(ctx: &ID2D1DeviceContext, cx: f32, cy: f32, active_color: ColorRgba, s: f32) -> Result<()> {
    let (ring_r, dot_r) = (7.2 * s, 2.1 * s);
    unsafe {
        for i in 0..6 {
            let ang = (i as f32) * std::f32::consts::TAU / 6.0;
            let col = hsv_to_rgba((i as f32) * 60.0, 0.9, 1.0);
            let b = ctx.CreateSolidColorBrush(&col.to_d2d(), None)?;
            ctx.FillEllipse(&ell(cx + ang.cos() * ring_r * 0.72, cy + ang.sin() * ring_r * 0.72, dot_r, dot_r), &b);
        }
        let center_b = ctx.CreateSolidColorBrush(&active_color.to_d2d(), None)?;
        ctx.FillEllipse(&ell(cx, cy, 3.2 * s, 3.2 * s), &center_b);
    }
    Ok(())
}
