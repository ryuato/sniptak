use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1DeviceContext,
};
use windows::core::Result;
use windows_numerics::Vector2;

use crate::editor::renderer::create_text_format;
use crate::gpu::GpuContext;

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub bg_fallback: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub card_border: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub danger: D2D1_COLOR_F,
}

impl ThemePalette {
    pub fn for_dark(is_dark: bool) -> Self {
        if is_dark {
            Self {
                bg_fallback: D2D1_COLOR_F { r: 0.11, g: 0.12, b: 0.14, a: 1.0 },
                card_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.065 },
                card_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                text_primary: D2D1_COLOR_F { r: 0.96, g: 0.97, b: 0.98, a: 1.0 },
                text_secondary: D2D1_COLOR_F { r: 0.68, g: 0.71, b: 0.76, a: 1.0 },
                accent: D2D1_COLOR_F { r: 0.22, g: 0.66, b: 1.0, a: 1.0 },
                control_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.11 },
                danger: D2D1_COLOR_F { r: 0.95, g: 0.30, b: 0.30, a: 1.0 },
            }
        } else {
            Self {
                bg_fallback: D2D1_COLOR_F { r: 0.95, g: 0.96, b: 0.98, a: 1.0 },
                card_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.76 },
                card_border: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.08 },
                text_primary: D2D1_COLOR_F { r: 0.10, g: 0.11, b: 0.13, a: 1.0 },
                text_secondary: D2D1_COLOR_F { r: 0.38, g: 0.41, b: 0.46, a: 1.0 },
                accent: D2D1_COLOR_F { r: 0.0, g: 0.47, b: 0.84, a: 1.0 },
                control_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.06 },
                danger: D2D1_COLOR_F { r: 0.84, g: 0.18, b: 0.18, a: 1.0 },
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl UiRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

pub fn draw_card(
    ctx: &ID2D1DeviceContext,
    rect: UiRect,
    pal: &ThemePalette,
    scale: f32,
) -> Result<()> {
    unsafe {
        let bg = ctx.CreateSolidColorBrush(&pal.card_bg, None)?;
        let border = ctx.CreateSolidColorBrush(&pal.card_border, None)?;
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: 8.0 * scale,
            radiusY: 8.0 * scale,
        };
        ctx.FillRoundedRectangle(&rr, &bg);
        ctx.DrawRoundedRectangle(&rr, &border, 1.0, None);
    }
    Ok(())
}

pub fn draw_label(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    rect: UiRect,
    text: &str,
    size: f32,
    bold: bool,
    centered: bool,
    color: D2D1_COLOR_F,
) -> Result<()> {
    unsafe {
        let fmt = create_text_format(gpu, "Microsoft YaHei UI", size, bold, centered)?;
        let brush = ctx.CreateSolidColorBrush(&color, None)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        ctx.DrawText(
            &wide,
            &fmt,
            &rect.to_d2d(),
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

pub fn draw_toggle(
    ctx: &ID2D1DeviceContext,
    rect: UiRect,
    on: bool,
    pal: &ThemePalette,
) -> Result<()> {
    unsafe {
        let track_color = if on { pal.accent } else { pal.control_bg };
        let track_brush = ctx.CreateSolidColorBrush(&track_color, None)?;
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: rect.h * 0.5,
            radiusY: rect.h * 0.5,
        };
        ctx.FillRoundedRectangle(&rr, &track_brush);

        let r = rect.h * 0.36;
        let knob_x = if on {
            rect.x + rect.w - rect.h * 0.5
        } else {
            rect.x + rect.h * 0.5
        };
        let knob_brush = ctx.CreateSolidColorBrush(
            &D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            None,
        )?;
        ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { x: knob_x, y: rect.y + rect.h * 0.5 },
                radiusX: r,
                radiusY: r,
            },
            &knob_brush,
        );
    }
    Ok(())
}

pub fn draw_pill_button(
    gpu: &GpuContext,
    ctx: &ID2D1DeviceContext,
    rect: UiRect,
    text: &str,
    selected: bool,
    danger: bool,
    pal: &ThemePalette,
    scale: f32,
) -> Result<()> {
    unsafe {
        let fill_col = if danger {
            pal.danger
        } else if selected {
            pal.accent
        } else {
            pal.control_bg
        };
        let fill = ctx.CreateSolidColorBrush(&fill_col, None)?;
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: 6.0 * scale,
            radiusY: 6.0 * scale,
        };
        ctx.FillRoundedRectangle(&rr, &fill);

        let fg = if selected || danger {
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }
        } else {
            pal.text_primary
        };
        draw_label(gpu, ctx, rect, text, 12.5 * scale, false, true, fg)?;
    }
    Ok(())
}

pub fn draw_slider(
    ctx: &ID2D1DeviceContext,
    rect: UiRect,
    value_norm: f32,
    pal: &ThemePalette,
) -> Result<()> {
    let v = value_norm.clamp(0.0, 1.0);
    let cy = rect.y + rect.h * 0.5;
    let th = 4.0f32;
    unsafe {
        let bg = ctx.CreateSolidColorBrush(&pal.control_bg, None)?;
        let acc = ctx.CreateSolidColorBrush(&pal.accent, None)?;
        let full = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: rect.x, top: cy - th * 0.5, right: rect.x + rect.w, bottom: cy + th * 0.5 },
            radiusX: th * 0.5,
            radiusY: th * 0.5,
        };
        ctx.FillRoundedRectangle(&full, &bg);

        let kx = rect.x + rect.w * v;
        let active = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: rect.x, top: cy - th * 0.5, right: kx, bottom: cy + th * 0.5 },
            radiusX: th * 0.5,
            radiusY: th * 0.5,
        };
        ctx.FillRoundedRectangle(&active, &acc);

        let knob = D2D1_ELLIPSE {
            point: Vector2 { x: kx, y: cy },
            radiusX: 7.0,
            radiusY: 7.0,
        };
        ctx.FillEllipse(&knob, &acc);
    }
    Ok(())
}
