use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_LINE_JOIN_ROUND, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_STROKE_STYLE_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext,
    ID2D1Geometry, ID2D1PathGeometry1, ID2D1StrokeStyle1,
};
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

use crate::capture::PhysRect;
use crate::editor::annotation::{ActiveTextEdit, Annotation, AnnotationStore};
use crate::gpu::GpuContext;

use super::{
    create_text_format, draw_text_str, ell, phys_to_d2d, pt2, rect_f, rgba, solid_brush,
    with_geometry_mask,
};

pub fn draw_all_annotations(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    store: &AnnotationStore,
    bg_bitmap: &ID2D1Bitmap1,
    mosaic_bitmap: Option<&ID2D1Bitmap1>,
    bg_origin: PhysRect,
) -> Result<()> {
    let editing_idx = store.active_text.as_ref().and_then(|e| e.editing_index);
    for (i, item) in store.items.iter().enumerate() {
        if editing_idx == Some(i) {
            continue;
        }
        draw_single_annotation(gpu, ctx, item, bg_bitmap, mosaic_bitmap, bg_origin)?;
    }
    if let Some(ref draft) = store.draft {
        draw_single_annotation(gpu, ctx, draft, bg_bitmap, mosaic_bitmap, bg_origin)?;
    }
    if let Some(ref edit) = store.active_text {
        draw_active_text_edit(gpu, ctx, edit)?;
    }
    Ok(())
}

fn draw_single_annotation(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    item: &Annotation,
    bg_bitmap: &ID2D1Bitmap1,
    mosaic_bitmap: Option<&ID2D1Bitmap1>,
    bg_origin: PhysRect,
) -> Result<()> {
    unsafe {
        match item {
            Annotation::Freehand { points, color, width, is_highlighter } => {
                if points.is_empty() {
                    return Ok(());
                }
                let style = create_round_stroke_style(gpu)?;
                let c = if *is_highlighter { rgba(color.r, color.g, color.b, 0.48) } else { color.to_d2d() };
                let brush = ctx.CreateSolidColorBrush(&c, None)?;
                if points.len() == 1 {
                    ctx.FillEllipse(&ell(points[0].0, points[0].1, *width * 0.5, *width * 0.5), &brush);
                } else {
                    let geo = build_smooth_path(gpu, points)?;
                    ctx.DrawGeometry(&geo, &brush, *width, &style);
                }
            }
            Annotation::Line { start, end, color, width } => {
                let style = create_round_stroke_style(gpu)?;
                let brush = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                ctx.DrawLine(pt2(start.0, start.1), pt2(end.0, end.1), &brush, *width, &style);
            }
            Annotation::Polyline { points, color, width } => {
                if points.is_empty() {
                    return Ok(());
                }
                let style = create_round_stroke_style(gpu)?;
                let brush = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                if points.len() == 1 {
                    ctx.FillEllipse(&ell(points[0].0, points[0].1, *width * 0.5, *width * 0.5), &brush);
                } else {
                    let geo = gpu.d2d_factory.CreatePathGeometry()?;
                    let sink = geo.Open()?;
                    sink.BeginFigure(pt2(points[0].0, points[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
                    let rest: Vec<Vector2> = points[1..].iter().map(|p| pt2(p.0, p.1)).collect();
                    sink.AddLines(&rest);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.Close()?;
                    ctx.DrawGeometry(&geo, &brush, *width, &style);
                }
            }
            Annotation::Arrow { start, end, color, width } => {
                let (dx, dy) = (end.0 - start.0, end.1 - start.1);
                let len = dx.hypot(dy);
                if len < 2.0 {
                    return Ok(());
                }
                let (ux, uy) = (dx / len, dy / len);
                let (px, py) = (-uy, ux);
                let head_len = (width * 4.5).min(len * 0.65).max(4.0);
                let (head_half, neck_half, tail_half) = (width * 2.1, width * 0.72, width * 0.25);
                let (nx, ny) = (end.0 - ux * head_len, end.1 - uy * head_len);

                let geo = gpu.d2d_factory.CreatePathGeometry()?;
                let sink = geo.Open()?;
                sink.BeginFigure(pt2(start.0 + px * tail_half, start.1 + py * tail_half), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[
                    pt2(nx + px * neck_half, ny + py * neck_half),
                    pt2(nx + px * head_half, ny + py * head_half),
                    pt2(end.0, end.1),
                    pt2(nx - px * head_half, ny - py * head_half),
                    pt2(nx - px * neck_half, ny - py * neck_half),
                    pt2(start.0 - px * tail_half, start.1 - py * tail_half),
                ]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                let brush = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                ctx.FillGeometry(&geo, &brush, None);
            }
            Annotation::Rect { p1, p2, color, width } => {
                let brush = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                let r = rect_f(p1.0.min(p2.0), p1.1.min(p2.1), p1.0.max(p2.0), p1.1.max(p2.1));
                ctx.DrawRectangle(&r, &brush, *width, None);
            }
            Annotation::Ellipse { p1, p2, color, width } => {
                let brush = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                let e = ell((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5, (p2.0 - p1.0).abs() * 0.5, (p2.1 - p1.1).abs() * 0.5);
                ctx.DrawEllipse(&e, &brush, *width, None);
            }
            Annotation::StepNumber { center, number, color, radius } => {
                let fill = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                let white = solid_brush(ctx, 1.0, 1.0, 1.0, 1.0)?;
                let e = ell(center.0, center.1, *radius, *radius);
                ctx.FillEllipse(&e, &fill);
                ctx.DrawEllipse(&e, &white, 1.5, None);
                let fmt = create_text_format(gpu, "Microsoft YaHei UI", radius * 1.15, true, true)?;
                draw_text_str(ctx, &number.to_string(), &fmt, &rect_f(center.0 - radius, center.1 - radius, center.0 + radius, center.1 + radius), &white);
            }
            Annotation::Text { pos, text, color, font_size, .. } => {
                let fmt = create_text_format(gpu, "Microsoft YaHei UI", *font_size, true, false)?;
                let shadow = solid_brush(ctx, 0.0, 0.0, 0.0, 0.65)?;
                let fg = ctx.CreateSolidColorBrush(&color.to_d2d(), None)?;
                draw_text_str(ctx, text, &fmt, &rect_f(pos.0 + 1.0, pos.1 + 1.0, pos.0 + 2000.0, pos.1 + 2000.0), &shadow);
                draw_text_str(ctx, text, &fmt, &rect_f(pos.0, pos.1, pos.0 + 2000.0, pos.1 + 2000.0), &fg);
            }
            Annotation::Mosaic { points, radius, blur } => {
                if points.is_empty() {
                    return Ok(());
                }
                let mask: ID2D1Geometry = build_mosaic_mask_geometry(gpu, points, *radius)?.cast()?;
                let dst = phys_to_d2d(bg_origin);
                with_geometry_mask(ctx, mask, || {
                    if *blur {
                        if let Ok(fx) = ctx.CreateEffect(&CLSID_D2D1GaussianBlur) {
                            fx.SetInput(0, bg_bitmap, true);
                            let sigma: f32 = 8.0;
                            let _ = fx.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes());
                            if let Ok(out_img) = fx.GetOutput() {
                                ctx.DrawImage(&out_img, Some(&pt2(dst.left, dst.top)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                            }
                        }
                    } else if let Some(mos_bmp) = mosaic_bitmap {
                        ctx.DrawBitmap(mos_bmp, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
                    }
                });
            }
            Annotation::EraseStroke { points, width } => {
                if points.is_empty() {
                    return Ok(());
                }
                let mask: ID2D1Geometry = build_mosaic_mask_geometry(gpu, points, (*width * 0.5).max(1.0))?.cast()?;
                let dst = phys_to_d2d(bg_origin);
                with_geometry_mask(ctx, mask, || {
                    ctx.DrawBitmap(bg_bitmap, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
                });
            }
        }
        Ok(())
    }
}

fn draw_active_text_edit(gpu: &GpuContext, ctx: &ID2D1DeviceContext, edit: &ActiveTextEdit) -> Result<()> {
    unsafe {
        let full = format!("{}{}", edit.committed, edit.preedit);
        let fmt = create_text_format(gpu, "Microsoft YaHei UI", edit.font_size, true, false)?;
        let wide_full: Vec<u16> = full.encode_utf16().collect();
        let layout = gpu.dwrite_factory.CreateTextLayout(&wide_full, &fmt, 1200.0, 800.0)?;
        let mut metrics = Default::default();
        layout.GetMetrics(&mut metrics)?;

        let box_w = metrics.widthIncludingTrailingWhitespace.max(60.0) + 16.0;
        let box_h = metrics.height.max(edit.font_size * 1.4) + 10.0;
        let bg_r = rect_f(edit.pos.0 - 6.0, edit.pos.1 - 4.0, edit.pos.0 + box_w, edit.pos.1 + box_h);
        let bg_brush = solid_brush(ctx, 0.08, 0.08, 0.1, 0.55)?;
        let border_brush = solid_brush(ctx, 0.2, 0.72, 1.0, 0.95)?;
        ctx.FillRectangle(&bg_r, &bg_brush);
        ctx.DrawRectangle(&bg_r, &border_brush, 1.0, None);

        let fg = ctx.CreateSolidColorBrush(&edit.color.to_d2d(), None)?;
        ctx.DrawTextLayout(pt2(edit.pos.0, edit.pos.1), &layout, &fg, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);

        if !edit.preedit.is_empty() {
            let committed_len = edit.committed.encode_utf16().count() as u32;
            let pre_len = edit.preedit.encode_utf16().count() as u32;
            let (mut x1, mut y1, mut m1) = (0.0, 0.0, Default::default());
            let (mut x2, mut y2, mut m2) = (0.0, 0.0, Default::default());
            let _ = layout.HitTestTextPosition(committed_len, false, &mut x1, &mut y1, &mut m1);
            let _ = layout.HitTestTextPosition(committed_len + pre_len, false, &mut x2, &mut y2, &mut m2);
            let uy = edit.pos.1 + y1 + m1.height - 1.5;
            ctx.DrawLine(pt2(edit.pos.0 + x1, uy), pt2(edit.pos.0 + x2.max(x1 + 8.0), uy), &border_brush, 2.0, None);
        }

        let (caret_rel_x, caret_top, caret_bottom) =
            measure_text_caret(&layout, wide_full.len() as u32, edit.font_size)?;
        let caret_x = edit.pos.0 + caret_rel_x + 1.0;
        ctx.DrawLine(
            pt2(caret_x, edit.pos.1 + caret_top),
            pt2(caret_x, edit.pos.1 + caret_bottom),
            &fg,
            1.5,
            None,
        );
        Ok(())
    }
}

pub fn measure_text_size(gpu: &GpuContext, text: &str, font_size: f32) -> Option<(f32, f32)> {
    unsafe {
        let fmt = create_text_format(gpu, "Microsoft YaHei UI", font_size, true, false).ok()?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = gpu.dwrite_factory.CreateTextLayout(&wide, &fmt, 2000.0, 2000.0).ok()?;
        let mut metrics = Default::default();
        layout.GetMetrics(&mut metrics).ok()?;
        let w = metrics.widthIncludingTrailingWhitespace.max(metrics.width).max(1.0) + 1.0;
        let h = metrics.height.max(font_size).max(1.0) + 1.0;
        Some((w, h))
    }
}

fn measure_text_caret(layout: &IDWriteTextLayout, utf16_len: u32, font_size: f32) -> Result<(f32, f32, f32)> {
    unsafe {
        let (mut rel_x, mut rel_y, mut metrics) = (0.0, 0.0, Default::default());
        layout.HitTestTextPosition(utf16_len, false, &mut rel_x, &mut rel_y, &mut metrics)?;
        let line_h = metrics.height.max(font_size * 1.2);
        let top = rel_y + 2.0;
        let bottom = (rel_y + line_h - 2.0).max(top + 4.0);
        Ok((rel_x, top, bottom))
    }
}

fn build_smooth_path(gpu: &GpuContext, points: &[(f32, f32)]) -> Result<ID2D1PathGeometry1> {
    unsafe {
        let geo = gpu.d2d_factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        sink.BeginFigure(pt2(points[0].0, points[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
        if points.len() == 2 {
            sink.AddLine(pt2(points[1].0, points[1].1));
        } else {
            for i in 1..points.len() - 1 {
                let mid = pt2((points[i].0 + points[i + 1].0) * 0.5, (points[i].1 + points[i + 1].1) * 0.5);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt2(points[i].0, points[i].1), point2: mid });
            }
            let last = *points.last().unwrap();
            sink.AddLine(pt2(last.0, last.1));
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(geo)
    }
}

fn build_mosaic_mask_geometry(gpu: &GpuContext, points: &[(f32, f32)], radius: f32) -> Result<ID2D1PathGeometry1> {
    unsafe {
        let path = build_smooth_path(gpu, points)?;
        let style = create_round_stroke_style(gpu)?;
        let widened = gpu.d2d_factory.CreatePathGeometry()?;
        let sink = widened.Open()?;
        path.Widen(radius * 2.0, &style, None, 0.5, &sink)?;
        sink.Close()?;
        Ok(widened)
    }
}

fn create_round_stroke_style(gpu: &GpuContext) -> Result<ID2D1StrokeStyle1> {
    let props = D2D1_STROKE_STYLE_PROPERTIES1 {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        ..Default::default()
    };
    unsafe { gpu.d2d_factory.CreateStrokeStyle(&props, None) }
}

#[cfg(test)]
mod tests {
    use super::measure_text_caret;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_BOLD, DWriteCreateFactory, IDWriteFactory,
    };
    use windows::core::w;

    fn caret_for(text: &str, font_size: f32) -> (f32, f32, f32) {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let fmt = factory
                .CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size,
                    w!("zh-CN"),
                )
                .unwrap();
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout = factory.CreateTextLayout(&wide, &fmt, 1200.0, 800.0).unwrap();
            measure_text_caret(&layout, wide.len() as u32, font_size).unwrap()
        }
    }

    #[test]
    fn caret_follows_newline_and_multiline_text() {
        let font_size = 24.0;
        let (x_empty, top_empty, bottom_empty) = caret_for("", font_size);
        assert_eq!(x_empty, 0.0);
        assert!(bottom_empty > top_empty);

        let (x_line1, top_line1, _) = caret_for("hello", font_size);
        assert!(x_line1 > 10.0);
        assert_eq!(top_line1, top_empty);

        let (x_after_nl, top_after_nl, _) = caret_for("hello\n", font_size);
        assert_eq!(x_after_nl, 0.0, "caret x should reset to line start after newline");
        assert!(top_after_nl > top_line1 + font_size * 0.8, "caret y should move to next line after newline");

        let (x_after_2nl, top_after_2nl, _) = caret_for("hello\n\n", font_size);
        assert_eq!(x_after_2nl, 0.0);
        assert!(top_after_2nl > top_after_nl + font_size * 0.8);

        let (x_line2_short, top_line2_short, _) = caret_for("hello world\na", font_size);
        assert!(x_line2_short > 0.0 && x_line2_short < x_line1);
        assert_eq!(top_line2_short, top_after_nl);
    }
}
