use std::sync::Arc;
use std::time::Instant;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_MAP_OPTIONS_READ, D2D1_ROUNDED_RECT,
    ID2D1Bitmap1, ID2D1Geometry,
};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowAttributes, WindowLevel};

use crate::capture::PhysRect;
use crate::editor::renderer::create_text_format;
use crate::gpu::{GpuContext, GpuSurface};
use crate::io::wic;

const SHADOW_MARGIN: i32 = 8;
const THUMB_SIZE: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinMenuAction {
    Copy,
    Save,
    Reannotate,
    ResetScale,
    ToggleClickThrough,
    ToggleThumbnail,
    Close,
}

pub struct PinWindow {
    pub bitmap: Option<ID2D1Bitmap1>,
    pub surface: GpuSurface,
    pub window: Arc<Window>,
    pub png_bytes: Vec<u8>,
    pub orig_w: u32,
    pub orig_h: u32,
    pub scale: f32,
    pub opacity: f32,
    pub click_through: bool,
    pub thumbnail_mode: bool,
    pub pre_thumb_scale: f32,
    pub hidden_by_boss: bool,
    pub last_click: Option<Instant>,
}

impl PinWindow {
    pub fn create(
        event_loop: &ActiveEventLoop,
        gpu: &GpuContext,
        orig_w: u32,
        orig_h: u32,
        pbgra: &[u8],
        png_bytes: Vec<u8>,
        pos: (i32, i32),
    ) -> Result<Self, String> {
        let win_w = orig_w + (SHADOW_MARGIN as u32) * 2;
        let win_h = orig_h + (SHADOW_MARGIN as u32) * 2;

        let attrs = WindowAttributes::default()
            .with_title("Sniptak Pin")
            .with_visible(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_no_redirection_bitmap(true)
            .with_skip_taskbar(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_resizable(false)
            .with_inner_size(PhysicalSize::new(win_w, win_h))
            .with_position(PhysicalPosition::new(
                pos.0 - SHADOW_MARGIN,
                pos.1 - SHADOW_MARGIN,
            ));

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("创建贴图窗口失败: {e}"))?,
        );
        let hwnd = window_hwnd(&window).ok_or_else(|| "无法获取贴图窗口 HWND".to_string())?;
        // Disable Windows DWM open/close zoom-fade animation for instant crisp pin display.
        unsafe {
            let disable: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &disable as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
        let surface = GpuSurface::create(gpu, hwnd, win_w, win_h)
            .map_err(|e| format!("创建贴图渲染表面失败: {e}"))?;
        let bitmap = gpu
            .create_premultiplied_bitmap(&surface.d2d_ctx, orig_w, orig_h, pbgra)
            .ok();

        let pin = Self {
            window,
            surface,
            bitmap,
            png_bytes,
            orig_w,
            orig_h,
            scale: 1.0,
            opacity: 1.0,
            click_through: false,
            thumbnail_mode: false,
            pre_thumb_scale: 1.0,
            hidden_by_boss: false,
            last_click: None,
        };
        let _ = pin.render(gpu);
        pin.window.set_visible(true);
        Ok(pin)
    }

    pub fn hwnd(&self) -> Option<HWND> {
        window_hwnd(&self.window)
    }

    pub fn screen_rect(&self) -> PhysRect {
        let pos = self.window.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        let sz = self.window.inner_size();
        PhysRect::new(
            pos.x + SHADOW_MARGIN,
            pos.y + SHADOW_MARGIN,
            pos.x + sz.width as i32 - SHADOW_MARGIN,
            pos.y + sz.height as i32 - SHADOW_MARGIN,
        )
    }

    /// Rebuilds the swapchain & bitmap from the compressed PNG backup after GPU device-lost.
    pub fn rebuild_after_device_lost(&mut self, gpu: &GpuContext) -> Result<(), String> {
        let hwnd = self.hwnd().ok_or_else(|| "无效 HWND".to_string())?;
        let sz = self.window.inner_size();
        self.surface = GpuSurface::create(gpu, hwnd, sz.width.max(1), sz.height.max(1))
            .map_err(|e| format!("重建贴图表面失败: {e}"))?;
        let (w, h, pbgra) = wic::decode_image_to_pbgra(&gpu.wic_factory, &self.png_bytes)?;
        self.orig_w = w;
        self.orig_h = h;
        self.bitmap = gpu
            .create_premultiplied_bitmap(&self.surface.d2d_ctx, w, h, &pbgra)
            .ok();
        let _ = self.render(gpu);
        Ok(())
    }

    pub fn adjust_scale(&mut self, factor: f32) {
        if self.thumbnail_mode {
            return;
        }
        let next = (self.scale * factor).clamp(0.15, 8.0);
        self.scale = if (next - 1.0).abs() < 0.02 { 1.0 } else { next };
        let content_w = ((self.orig_w as f32) * self.scale).round().max(32.0) as u32;
        let content_h = ((self.orig_h as f32) * self.scale).round().max(32.0) as u32;
        let win_w = content_w + (SHADOW_MARGIN as u32) * 2;
        let win_h = content_h + (SHADOW_MARGIN as u32) * 2;
        let _ = self.window.request_inner_size(PhysicalSize::new(win_w, win_h));
        let _ = self.surface.resize(win_w, win_h);
    }

    pub fn reset_scale(&mut self) {
        self.thumbnail_mode = false;
        self.scale = 1.0;
        self.pre_thumb_scale = 1.0;
        let win_w = self.orig_w + (SHADOW_MARGIN as u32) * 2;
        let win_h = self.orig_h + (SHADOW_MARGIN as u32) * 2;
        let _ = self.window.request_inner_size(PhysicalSize::new(win_w, win_h));
        let _ = self.surface.resize(win_w, win_h);
    }

    pub fn adjust_opacity(&mut self, delta: f32) {
        self.opacity = (self.opacity + delta).clamp(0.15, 1.0);
    }

    pub fn toggle_thumbnail(&mut self) {
        if !self.thumbnail_mode {
            self.pre_thumb_scale = self.scale;
            self.thumbnail_mode = true;
            let win_s = THUMB_SIZE + (SHADOW_MARGIN as u32) * 2;
            let _ = self.window.request_inner_size(PhysicalSize::new(win_s, win_s));
            let _ = self.surface.resize(win_s, win_s);
        } else {
            self.thumbnail_mode = false;
            self.scale = self.pre_thumb_scale;
            let content_w = ((self.orig_w as f32) * self.scale).round().max(32.0) as u32;
            let content_h = ((self.orig_h as f32) * self.scale).round().max(32.0) as u32;
            let win_w = content_w + (SHADOW_MARGIN as u32) * 2;
            let win_h = content_h + (SHADOW_MARGIN as u32) * 2;
            let _ = self.window.request_inner_size(PhysicalSize::new(win_w, win_h));
            let _ = self.surface.resize(win_w, win_h);
        }
    }

    pub fn set_click_through(&mut self, enabled: bool) {
        self.click_through = enabled;
        let _ = self.window.set_cursor_hittest(!enabled);
        if let Some(hwnd) = self.hwnd() {
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let flags = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
                let next = if enabled {
                    style | flags
                } else {
                    style & !flags
                };
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn set_boss_hidden(&mut self, hidden: bool) {
        self.hidden_by_boss = hidden;
        self.window.set_visible(!hidden);
    }

    pub fn show_context_menu(&self) -> Option<PinMenuAction> {
        let hwnd = self.hwnd()?;
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("复制图片 (Ctrl+C)"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("保存图片 (Ctrl+S)"));
            let _ = AppendMenuW(menu, MF_STRING, 3, w!("二次标注"));
            if !self.thumbnail_mode && (self.scale - 1.0).abs() > 0.01 {
                let _ = AppendMenuW(menu, MF_STRING, 7, w!("恢复原始大小 (100%)"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let ct_flags = if self.click_through { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, ct_flags, 4, w!("鼠标穿透"));
            let th_flags = if self.thumbnail_mode { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, th_flags, 5, w!("缩略图模式 (双击)"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 6, w!("关闭贴图 (Esc)"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            match cmd.0 {
                1 => Some(PinMenuAction::Copy),
                2 => Some(PinMenuAction::Save),
                3 => Some(PinMenuAction::Reannotate),
                4 => Some(PinMenuAction::ToggleClickThrough),
                5 => Some(PinMenuAction::ToggleThumbnail),
                6 => Some(PinMenuAction::Close),
                7 => Some(PinMenuAction::ResetScale),
                _ => None,
            }
        }
    }

    pub fn render(&self, gpu: &GpuContext) -> windows::core::Result<()> {
        let ctx = &self.surface.d2d_ctx;
        let w = self.surface.width as f32;
        let h = self.surface.height as f32;
        let m = SHADOW_MARGIN as f32;
        let content_rect = D2D_RECT_F {
            left: m,
            top: m,
            right: (w - m).max(m + 1.0),
            bottom: (h - m).max(m + 1.0),
        };
        let radius = if self.thumbnail_mode { 10.0 } else { 7.0 };

        unsafe {
            ctx.BeginDraw();
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));

            // Soft multi-ring outer shadow
            for i in (1..=3).rev() {
                let spread = (i as f32) * 2.2;
                let alpha = (0.14 / (i as f32)) * self.opacity;
                let shadow_brush = ctx.CreateSolidColorBrush(
                    &D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: alpha },
                    None,
                )?;
                let sr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: content_rect.left - spread * 0.5,
                        top: content_rect.top - spread * 0.3 + 2.0,
                        right: content_rect.right + spread * 0.5,
                        bottom: content_rect.bottom + spread * 0.7 + 2.0,
                    },
                    radiusX: radius + spread * 0.4,
                    radiusY: radius + spread * 0.4,
                };
                ctx.FillRoundedRectangle(&sr, &shadow_brush);
            }

            // Rounded clip for the pinned image
            let rr = D2D1_ROUNDED_RECT {
                rect: content_rect,
                radiusX: radius,
                radiusY: radius,
            };
            let rr_geo = gpu.d2d_factory.CreateRoundedRectangleGeometry(&rr)?;
            let mask: ID2D1Geometry = rr_geo.cast()?;
            let mut lp = D2D1_LAYER_PARAMETERS1 {
                contentBounds: content_rect,
                geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: self.opacity,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            ctx.PushLayer(&lp, None);

            if let Some(ref bmp) = self.bitmap {
                ctx.DrawBitmap(
                    bmp,
                    Some(&content_rect),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            }
            ctx.PopLayer();
            std::mem::ManuallyDrop::drop(&mut lp.geometricMask);
            std::mem::ManuallyDrop::drop(&mut lp.opacityBrush);

            // Crisp border
            let border_color = D2D1_COLOR_F {
                r: 0.2,
                g: 0.65,
                b: 1.0,
                a: 0.55 * self.opacity,
            };
            let border_brush = ctx.CreateSolidColorBrush(&border_color, None)?;
            ctx.DrawRoundedRectangle(&rr, &border_brush, 1.2, None);

            ctx.EndDraw(None, None)?;
        }
        self.surface.present(1)
    }
}

/// Renders plain clipboard text into a clean DirectWrite sticky-note card image for Pin-to-Screen.
pub fn render_text_note_card(
    gpu: &GpuContext,
    text: &str,
) -> Result<(u32, u32, Vec<u8>, Vec<u8>), String> {
    let trimmed = text.trim();
    let fmt = create_text_format(gpu, "Microsoft YaHei UI", 16.0, false, false)
        .map_err(|e| format!("创建便签字体失败: {e}"))?;
    let wide: Vec<u16> = trimmed.encode_utf16().collect();
    let max_text_w = 460.0f32;
    let layout = unsafe {
        gpu.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_text_w, 900.0)
            .map_err(|e| format!("创建便签排版失败: {e}"))?
    };
    let mut metrics = Default::default();
    unsafe {
        layout
            .GetMetrics(&mut metrics)
            .map_err(|e| format!("测量便签尺寸失败: {e}"))?;
    }

    let pad = 22.0f32;
    let w = (metrics.width.ceil() + pad * 2.0).clamp(180.0, 520.0) as u32;
    let h = (metrics.height.ceil() + pad * 2.0).clamp(80.0, 720.0) as u32;

    let ctx = gpu
        .create_device_context()
        .map_err(|e| format!("创建便签 D2D 上下文失败: {e}"))?;
    let target_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    let target = unsafe {
        ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &target_props)
            .map_err(|e| format!("创建便签位图失败: {e}"))?
    };

    unsafe {
        ctx.SetTarget(&target);
        ctx.BeginDraw();
        ctx.Clear(Some(&D2D1_COLOR_F { r: 0.14, g: 0.15, b: 0.18, a: 1.0 }));
        let accent = ctx
            .CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.58, b: 0.96, a: 1.0 }, None)
            .map_err(|e| format!("{e}"))?;
        ctx.FillRectangle(
            &D2D_RECT_F { left: 0.0, top: 0.0, right: w as f32, bottom: 4.0 },
            &accent,
        );
        let fg = ctx
            .CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.95, g: 0.96, b: 0.98, a: 1.0 }, None)
            .map_err(|e| format!("{e}"))?;
        ctx.DrawTextLayout(
            Vector2 { x: pad, y: pad },
            &layout,
            &fg,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        ctx.EndDraw(None, None)
            .map_err(|e| format!("绘制便签失败: {e}"))?;
    }

    let cpu_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        ..Default::default()
    };
    let pbgra = unsafe {
        let cpu = ctx
            .CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &cpu_props)
            .map_err(|e| format!("{e}"))?;
        cpu.CopyFromBitmap(None, &target, None)
            .map_err(|e| format!("{e}"))?;
        let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ).map_err(|e| format!("{e}"))?;
        let pitch = mapped.pitch as usize;
        let row = (w as usize) * 4;
        let mut out = vec![0u8; row * (h as usize)];
        for y in 0..h as usize {
            let src = std::slice::from_raw_parts(mapped.bits.add(y * pitch), row);
            out[y * row..(y + 1) * row].copy_from_slice(src);
        }
        let _ = cpu.Unmap();
        out
    };

    let png_bytes = wic::encode_png(&gpu.wic_factory, w, h, &pbgra)?;
    Ok((w, h, pbgra, png_bytes))
}

pub fn window_hwnd(window: &Window) -> Option<HWND> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}
