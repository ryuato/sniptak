use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_INTERPOLATION_MODE_LINEAR, ID2D1DeviceContext, ID2D1SolidColorBrush,
};
use windows::core::Result;

use crate::capture::PhysRect;
use crate::editor::annotation::{Annotation, AnnotationStore, ToolKind, hsv_to_rgba};
use crate::editor::toolbar::{ButtonIcon, ColorPickerLayout, ToolbarAction, ToolbarLayout};
use crate::gpu::GpuContext;

use super::{
    OcrOverlayState, create_text_format, draw_text_str, ell, icons, phys_to_d2d, rect_f, rr,
    solid_brush,
};

pub(super) fn draw_toolbar(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    tb: &ToolbarLayout,
    store: &AnnotationStore,
    hovered_idx: Option<usize>,
    mon: PhysRect,
    scale: f64,
) -> Result<()> {
    let s = scale.clamp(1.0, 2.5) as f32;
    unsafe {
        let panel_bg = solid_brush(ctx, 0.11, 0.12, 0.14, 0.94)?;
        let panel_border = solid_brush(ctx, 1.0, 1.0, 1.0, 0.14)?;
        let hover_bg = solid_brush(ctx, 1.0, 1.0, 1.0, 0.14)?;
        let active_bg = solid_brush(ctx, 0.0, 0.52, 0.95, 0.85)?;
        let accent_bg = solid_brush(ctx, 0.12, 0.68, 0.36, 0.92)?;
        let fg = solid_brush(ctx, 0.96, 0.97, 0.98, 1.0)?;

        let draw_panel = |rect: PhysRect| {
            let p = rr(phys_to_d2d(rect), 8.0 * s);
            ctx.FillRoundedRectangle(&p, &panel_bg);
            ctx.DrawRoundedRectangle(&p, &panel_border, 1.0, None);
        };
        draw_panel(tb.main_bar);
        if let Some(st) = tb.style_bar {
            draw_panel(st);
        }
        if let Some(grp) = tb.step_kind_group {
            let seg_bg = solid_brush(ctx, 1.0, 1.0, 1.0, 0.08)?;
            let g = rr(phys_to_d2d(grp), 5.0 * s);
            ctx.FillRoundedRectangle(&g, &seg_bg);
            ctx.DrawRoundedRectangle(&g, &panel_border, 1.0, None);
        }

        let active_step_kind = if store.active_tool == ToolKind::StepNumber {
            store.step_kind
        } else {
            store
                .selected_index
                .and_then(|i| store.items.get(i))
                .and_then(|a| match a {
                    Annotation::StepNumber { kind, .. } => Some(*kind),
                    _ => None,
                })
                .unwrap_or(store.step_kind)
        };

        for (idx, btn) in tb.buttons.iter().enumerate() {
            let r = phys_to_d2d(btn.rect);
            let brr = rr(r, 5.0 * s);
            let is_swatch = matches!(btn.icon, ButtonIcon::Swatch(_) | ButtonIcon::CustomSwatch);
            if btn.accent {
                ctx.FillRoundedRectangle(&brr, &accent_bg);
            } else if btn.active && !is_swatch {
                ctx.FillRoundedRectangle(&brr, &active_bg);
            } else if hovered_idx == Some(idx) {
                ctx.FillRoundedRectangle(&brr, &hover_bg);
            }

            let (cx, cy) = ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
            icons::draw_button_icon(
                gpu,
                ctx,
                btn.icon,
                cx,
                cy,
                btn.active,
                store.active_color,
                store.custom_color,
                active_step_kind,
                &fg,
                s,
            )?;
        }

        if let Some(sl) = tb.size_slider {
            let sr = phys_to_d2d(sl);
            let cy = (sr.top + sr.bottom) * 0.5;
            let (track_l, track_r) = (sr.left + 4.0 * s, sr.right - 26.0 * s);
            let spec = store.size_spec();
            let norm = ((store.stroke_width - spec.min) / (spec.max - spec.min)).clamp(0.0, 1.0);
            let kx = track_l + (track_r - track_l).max(16.0) * norm;
            let track_bg = solid_brush(ctx, 1.0, 1.0, 1.0, 0.22)?;
            let th = 3.0 * s;
            ctx.FillRoundedRectangle(&rr(rect_f(track_l, cy - th * 0.5, track_r, cy + th * 0.5), th * 0.5), &track_bg);
            ctx.FillRoundedRectangle(&rr(rect_f(track_l, cy - th * 0.5, kx, cy + th * 0.5), th * 0.5), &active_bg);
            ctx.FillEllipse(&ell(kx, cy, 5.0 * s, 5.0 * s), &fg);
            let val_fmt = create_text_format(gpu, "Segoe UI", 10.5 * s, false, true)?;
            draw_text_str(ctx, &format!("{}", store.stroke_width.round() as i32), &val_fmt, &rect_f(track_r + 2.0 * s, sr.top, sr.right, sr.bottom), &fg);
        }

        if let Some(ref cp) = tb.color_picker {
            draw_color_picker_popover(gpu, ctx, cp, store, &panel_bg, &panel_border, &fg, s)?;
        }

        if let Some(hidx) = hovered_idx
            && let Some(btn) = tb.buttons.get(hidx)
            && !btn.tooltip.is_empty()
        {
            let step_preview = match btn.action {
                ToolbarAction::SelectStepStyle(st) => Some((st, active_step_kind)),
                ToolbarAction::SelectStepKind(kind) => Some((store.step_style, kind)),
                _ => None,
            };
            if let Some((preview_style, preview_kind)) = step_preview {
                let preview_r = (store.current_stroke_width() * 0.5).clamp(8.0, 32.0);
                let pad_x = 10.0 * s;
                let pad_y = 7.0 * s;
                let gap_x = 8.0 * s;
                let (label_w, label_h) = measure_tooltip_size(btn.tooltip, s);
                let badge_d = preview_r * 2.0;
                let card_w = pad_x * 2.0 + badge_d + gap_x + (label_w - 14.0 * s).max(40.0 * s);
                let card_h = badge_d.max(label_h) + pad_y * 2.0;
                let cx = (btn.rect.left + btn.rect.right) as f32 * 0.5;
                let tx = (cx - card_w * 0.5).clamp(mon.left as f32 + 4.0, (mon.right as f32 - card_w - 4.0).max(mon.left as f32 + 4.0));
                let mut ty = btn.rect.bottom as f32 + 6.0 * s;
                if ty + card_h > mon.bottom as f32 - 4.0 {
                    ty = (btn.rect.top as f32 - card_h - 6.0 * s).max(mon.top as f32 + 4.0);
                }
                let card_rr = rr(rect_f(tx, ty, tx + card_w, ty + card_h), 7.0 * s);
                ctx.FillRoundedRectangle(&card_rr, &panel_bg);
                ctx.DrawRoundedRectangle(&card_rr, &panel_border, 1.0, None);
                super::draw_step_badge(
                    gpu,
                    ctx,
                    tx + pad_x + preview_r,
                    ty + card_h * 0.5,
                    store.next_step_number,
                    store.current_color(),
                    preview_r,
                    preview_style,
                    preview_kind,
                    1.0,
                )?;
                let tip_fmt = create_text_format(gpu, "Microsoft YaHei UI", 11.5 * s, false, true)?;
                let lbl_rect = rect_f(tx + pad_x + badge_d + gap_x, ty, tx + card_w - pad_x * 0.6, ty + card_h);
                draw_text_str(ctx, btn.tooltip, &tip_fmt, &lbl_rect, &fg);
            } else {
                let (tip_w, tip_h) = measure_tooltip_size(btn.tooltip, s);
                let cx = (btn.rect.left + btn.rect.right) as f32 * 0.5;
                let tx = (cx - tip_w * 0.5).clamp(mon.left as f32 + 4.0, (mon.right as f32 - tip_w - 4.0).max(mon.left as f32 + 4.0));
                let mut ty = btn.rect.top as f32 - tip_h - 6.0 * s;
                if ty < mon.top as f32 + 4.0 {
                    ty = btn.rect.bottom as f32 + 6.0 * s;
                }
                draw_tooltip_pill(gpu, ctx, btn.tooltip, tx, ty, tip_w, tip_h, &panel_bg, &panel_border, &fg, s)?;
            }
        }
    }
    Ok(())
}

pub(super) fn draw_cursor_hint(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    cx: i32,
    cy: i32,
    text: &str,
    mon: PhysRect,
    scale: f64,
) -> Result<()> {
    let s = scale.clamp(1.0, 2.5) as f32;
    let (tip_w, tip_h) = measure_tooltip_size(text, s);
    let (offset_x, offset_y) = (14.0 * s, 18.0 * s);

    let mut tx = cx as f32 + offset_x;
    if tx + tip_w > mon.right as f32 - 4.0 {
        tx = cx as f32 - offset_x - tip_w;
    }
    tx = tx.clamp(mon.left as f32 + 4.0, (mon.right as f32 - tip_w - 4.0).max(mon.left as f32 + 4.0));

    let mut ty = cy as f32 + offset_y;
    if ty + tip_h > mon.bottom as f32 - 4.0 {
        ty = cy as f32 - offset_y - tip_h;
    }
    ty = ty.clamp(mon.top as f32 + 4.0, (mon.bottom as f32 - tip_h - 4.0).max(mon.top as f32 + 4.0));

    unsafe {
        let panel_bg = solid_brush(ctx, 0.11, 0.12, 0.14, 0.94)?;
        let panel_border = solid_brush(ctx, 1.0, 1.0, 1.0, 0.14)?;
        let fg = solid_brush(ctx, 0.96, 0.97, 0.98, 1.0)?;
        draw_tooltip_pill(gpu, ctx, text, tx, ty, tip_w, tip_h, &panel_bg, &panel_border, &fg, s)?;
    }
    Ok(())
}

fn measure_tooltip_size(text: &str, s: f32) -> (f32, f32) {
    let char_units: f32 = text.chars().map(|c| if c.is_ascii() { 0.62 } else { 1.05 }).sum();
    ((char_units * 11.5 * s + 18.0 * s).max(46.0 * s), 24.0 * s)
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_tooltip_pill(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    text: &str,
    tx: f32,
    ty: f32,
    tip_w: f32,
    tip_h: f32,
    panel_bg: &ID2D1SolidColorBrush,
    panel_border: &ID2D1SolidColorBrush,
    fg: &ID2D1SolidColorBrush,
    s: f32,
) -> Result<()> {
    let tip_fmt = create_text_format(gpu, "Microsoft YaHei UI", 11.5 * s, false, true)?;
    let tip_rr = rr(rect_f(tx, ty, tx + tip_w, ty + tip_h), 5.0 * s);
    unsafe {
        ctx.FillRoundedRectangle(&tip_rr, panel_bg);
        ctx.DrawRoundedRectangle(&tip_rr, panel_border, 1.0, None);
        draw_text_str(ctx, text, &tip_fmt, &tip_rr.rect, fg);
    }
    Ok(())
}

pub(super) fn draw_ocr_overlay(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    ocr: &OcrOverlayState,
    sel: PhysRect,
    mon: PhysRect,
    scale: f64,
) -> Result<()> {
    let s = scale.clamp(1.0, 2.5) as f32;
    unsafe {
        let word_bg = solid_brush(ctx, 1.0, 1.0, 1.0, 0.14)?;
        let word_border = solid_brush(ctx, 0.15, 0.78, 1.0, 0.55)?;
        let sel_bg = solid_brush(ctx, 0.0, 0.48, 0.98, 0.42)?;
        let sel_border = solid_brush(ctx, 0.25, 0.80, 1.0, 0.95)?;

        for (i, word) in ocr.words.iter().enumerate() {
            let box_rr = rr(ocr.word_screen_rect(word), 2.0);
            if ocr.selected.get(i).copied().unwrap_or(false) {
                ctx.FillRoundedRectangle(&box_rr, &sel_bg);
                ctx.DrawRoundedRectangle(&box_rr, &sel_border, 1.0, None);
            } else {
                ctx.FillRoundedRectangle(&box_rr, &word_bg);
                ctx.DrawRoundedRectangle(&box_rr, &word_border, 0.5, None);
            }
        }

        if !ocr.banner_text.is_empty() {
            let char_units: f32 = ocr.banner_text.chars().map(|c| if c.is_ascii() { 0.62 } else { 1.05 }).sum();
            let bw = (char_units * 12.0 * s + 24.0 * s).clamp(160.0 * s, (mon.width() as f32) - 16.0);
            let bh = 28.0 * s;
            let cx = (sel.left + sel.right) as f32 * 0.5;
            let bx = (cx - bw * 0.5).clamp(mon.left as f32 + 6.0, (mon.right as f32 - bw - 6.0).max(mon.left as f32 + 6.0));
            let mut by = sel.top as f32 - bh - 8.0 * s;
            if by < mon.top as f32 + 6.0 {
                by = sel.top as f32 + 8.0 * s;
            }
            let bg = solid_brush(ctx, 0.08, 0.10, 0.14, 0.92)?;
            let fg = solid_brush(ctx, 0.96, 0.98, 1.0, 1.0)?;
            let box_rr = rr(rect_f(bx, by, bx + bw, by + bh), 6.0 * s);
            ctx.FillRoundedRectangle(&box_rr, &bg);
            ctx.DrawRoundedRectangle(&box_rr, &sel_border, 1.0, None);
            let fmt = create_text_format(gpu, "Microsoft YaHei UI", 12.0 * s, false, true)?;
            draw_text_str(ctx, &ocr.banner_text, &fmt, &box_rr.rect, &fg);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_color_picker_popover(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    cp: &ColorPickerLayout,
    store: &AnnotationStore,
    panel_bg: &ID2D1SolidColorBrush,
    panel_border: &ID2D1SolidColorBrush,
    fg: &ID2D1SolidColorBrush,
    s: f32,
) -> Result<()> {
    let (h, sat, val) = store.picker_hsv;
    const N: u32 = 64;
    unsafe {
        let panel_rr = rr(phys_to_d2d(cp.panel), 8.0 * s);
        ctx.FillRoundedRectangle(&panel_rr, panel_bg);
        ctx.DrawRoundedRectangle(&panel_rr, panel_border, 1.0, None);

        let mut sv_buf = vec![0u8; (N * N * 4) as usize];
        for y in 0..N {
            let v = 1.0 - (y as f32) / ((N - 1) as f32);
            for x in 0..N {
                let c = hsv_to_rgba(h, (x as f32) / ((N - 1) as f32), v);
                let i = ((y * N + x) * 4) as usize;
                sv_buf[i..i + 4].copy_from_slice(&[(c.b * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.r * 255.0).round() as u8, 255]);
            }
        }
        let sv_bmp = gpu.create_premultiplied_bitmap(ctx, N, N, &sv_buf)?;
        let sv_r = phys_to_d2d(cp.sv_rect);
        ctx.DrawBitmap(&sv_bmp, Some(&sv_r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        ctx.DrawRectangle(&sv_r, panel_border, 1.0, None);

        let (kx, ky) = (sv_r.left + sat * (sv_r.right - sv_r.left), sv_r.top + (1.0 - val) * (sv_r.bottom - sv_r.top));
        let dark = solid_brush(ctx, 0.0, 0.0, 0.0, 0.85)?;
        ctx.DrawEllipse(&ell(kx, ky, 5.5 * s, 5.5 * s), &dark, 2.0, None);
        ctx.DrawEllipse(&ell(kx, ky, 4.5 * s, 4.5 * s), fg, 1.5, None);

        let mut hue_buf = vec![0u8; (N * 4) as usize];
        for x in 0..N {
            let c = hsv_to_rgba((x as f32) / ((N - 1) as f32) * 360.0, 1.0, 1.0);
            let i = (x * 4) as usize;
            hue_buf[i..i + 4].copy_from_slice(&[(c.b * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.r * 255.0).round() as u8, 255]);
        }
        let hue_bmp = gpu.create_premultiplied_bitmap(ctx, N, 1, &hue_buf)?;
        let hue_r: D2D_RECT_F = phys_to_d2d(cp.hue_rect);
        ctx.DrawBitmap(&hue_bmp, Some(&hue_r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        ctx.DrawRectangle(&hue_r, panel_border, 1.0, None);

        let hx = hue_r.left + (h / 360.0).clamp(0.0, 1.0) * (hue_r.right - hue_r.left);
        ctx.FillRectangle(&rect_f(hx - 2.0 * s, hue_r.top - 1.5 * s, hx + 2.0 * s, hue_r.bottom + 1.5 * s), fg);

        let col = store.active_color;
        let sw_b = ctx.CreateSolidColorBrush(&col.to_d2d(), None)?;
        let row_top = hue_r.bottom + 6.0 * s;
        let sw_r = rect_f(hue_r.left, row_top, hue_r.left + 20.0 * s, (row_top + 16.0 * s).min(cp.panel.bottom as f32 - 4.0 * s));
        ctx.FillRectangle(&sw_r, &sw_b);
        ctx.DrawRectangle(&sw_r, panel_border, 1.0, None);

        let hex = format!("#{:02X}{:02X}{:02X}", (col.r * 255.0).round() as u8, (col.g * 255.0).round() as u8, (col.b * 255.0).round() as u8);
        let fmt = create_text_format(gpu, "Consolas", 11.5 * s, false, false)?;
        draw_text_str(ctx, &hex, &fmt, &rect_f(sw_r.right + 8.0 * s, row_top, hue_r.right, sw_r.bottom + 4.0), fg);
    }
    Ok(())
}
