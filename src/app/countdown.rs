use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows_numerics::Vector2;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowAttributes, WindowLevel};

use crate::capture::PhysRect;
use crate::config::ThemeMode;
use crate::editor::renderer::create_text_format;
use crate::event::AppEvent;
use crate::gpu::{GpuContext, GpuSurface};
use crate::pin::window::window_hwnd;
use crate::settings::resolve_is_dark;

const PILL_LOGICAL_W: f64 = 208.0;
const PILL_LOGICAL_H: f64 = 44.0;
const OUTER_PAD: f64 = 6.0;

pub(super) struct CountdownSession {
    pub gen_id: u64,
    pub window: Arc<Window>,
    pub surface: GpuSurface,
    pub remaining: u8,
    pub preset_selection: Option<PhysRect>,
    pub theme_mode: ThemeMode,
    cancel_flag: Arc<AtomicBool>,
}

impl Drop for CountdownSession {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(hwnd) = window_hwnd(&self.window) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

impl CountdownSession {
    pub fn start(
        event_loop: &ActiveEventLoop,
        gpu: &GpuContext,
        proxy: EventLoopProxy<AppEvent>,
        gen_id: u64,
        seconds: u8,
        preset_selection: Option<PhysRect>,
        theme_mode: ThemeMode,
    ) -> Result<Self, String> {
        let total_w = PILL_LOGICAL_W + OUTER_PAD * 2.0;
        let total_h = PILL_LOGICAL_H + OUTER_PAD * 2.0;

        let attrs = WindowAttributes::default()
            .with_title("Sniptak Countdown")
            .with_visible(false)
            .with_active(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_no_redirection_bitmap(true)
            .with_skip_taskbar(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_resizable(false)
            .with_inner_size(LogicalSize::new(total_w, total_h));

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("创建倒计时窗口失败: {e}"))?,
        );
        let hwnd = window_hwnd(&window).ok_or_else(|| "无法获取倒计时窗口 HWND".to_string())?;

        // Position at top-center of the monitor currently containing the cursor.
        let (work_left, work_top, work_w) = cursor_monitor_work_area();
        let phys_sz = window.inner_size();
        let scale = window.scale_factor().clamp(1.0, 2.5);
        let top_margin = (24.0 * scale).round() as i32;
        let pos_x = work_left + (work_w - phys_sz.width as i32) / 2;
        let pos_y = work_top + top_margin;
        window.set_outer_position(PhysicalPosition::new(pos_x, pos_y));

        unsafe {
            let disable: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &disable as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            );

            let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let add_ex = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, cur_ex | add_ex);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        let sz = window.inner_size();
        let surface = GpuSurface::create(gpu, hwnd, sz.width.max(1), sz.height.max(1))
            .map_err(|e| format!("创建倒计时渲染表面失败: {e}"))?;

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let session = Self {
            gen_id,
            window,
            surface,
            remaining: seconds,
            preset_selection,
            theme_mode,
            cancel_flag: cancel_flag.clone(),
        };
        let _ = session.render(gpu);

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        spawn_countdown_ticker(proxy, gen_id, seconds, cancel_flag);
        Ok(session)
    }

    pub fn render(&self, gpu: &GpuContext) -> windows::core::Result<()> {
        let s = self.window.scale_factor().clamp(1.0, 2.5) as f32;
        let w = self.surface.width as f32;
        let h = self.surface.height as f32;
        let pad = (OUTER_PAD as f32) * s;
        let is_dark = resolve_is_dark(self.theme_mode);

        let (bg_col, border_col, text_col, dot_col) = if is_dark {
            (
                D2D1_COLOR_F { r: 0.11, g: 0.12, b: 0.15, a: 0.92 },
                D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.16 },
                D2D1_COLOR_F { r: 0.96, g: 0.97, b: 0.99, a: 1.0 },
                D2D1_COLOR_F { r: 0.22, g: 0.66, b: 1.0, a: 1.0 },
            )
        } else {
            (
                D2D1_COLOR_F { r: 0.98, g: 0.985, b: 0.995, a: 0.95 },
                D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.12 },
                D2D1_COLOR_F { r: 0.10, g: 0.11, b: 0.14, a: 1.0 },
                D2D1_COLOR_F { r: 0.0, g: 0.47, b: 0.84, a: 1.0 },
            )
        };

        let ctx = &self.surface.d2d_ctx;
        unsafe {
            ctx.BeginDraw();
            ctx.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));

            let pill_rect = D2D_RECT_F {
                left: pad,
                top: pad,
                right: (w - pad).max(pad + 1.0),
                bottom: (h - pad).max(pad + 1.0),
            };
            let radius = (pill_rect.bottom - pill_rect.top) * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: radius,
                radiusY: radius,
            };

            let bg_brush = ctx.CreateSolidColorBrush(&bg_col, None)?;
            let border_brush = ctx.CreateSolidColorBrush(&border_col, None)?;
            ctx.FillRoundedRectangle(&rr, &bg_brush);
            ctx.DrawRoundedRectangle(&rr, &border_brush, 1.0 * s, None);

            // Small status indicator dot on the left side of the pill.
            let cy = (pill_rect.top + pill_rect.bottom) * 0.5;
            let dot_x = pill_rect.left + 20.0 * s;
            let dot_brush = ctx.CreateSolidColorBrush(&dot_col, None)?;
            ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: dot_x, y: cy },
                    radiusX: 4.5 * s,
                    radiusY: 4.5 * s,
                },
                &dot_brush,
            );

            let text = format!("{} 秒后开始截图", self.remaining);
            let wide: Vec<u16> = text.encode_utf16().collect();
            let fmt = create_text_format(gpu, "Microsoft YaHei UI", 14.0 * s, true, true)?;
            let text_brush = ctx.CreateSolidColorBrush(&text_col, None)?;
            let text_rect = D2D_RECT_F {
                left: pill_rect.left + 28.0 * s,
                top: pill_rect.top,
                right: pill_rect.right - 12.0 * s,
                bottom: pill_rect.bottom,
            };
            ctx.DrawText(
                &wide,
                &fmt,
                &text_rect,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            ctx.EndDraw(None, None)?;
        }
        self.surface.present(1)
    }

    pub fn rebuild_after_device_lost(&mut self, gpu: &GpuContext) -> Result<(), String> {
        let hwnd = window_hwnd(&self.window).ok_or_else(|| "无效 HWND".to_string())?;
        let sz = self.window.inner_size();
        self.surface = GpuSurface::create(gpu, hwnd, sz.width.max(1), sz.height.max(1))
            .map_err(|e| format!("{e}"))?;
        let _ = self.render(gpu);
        Ok(())
    }
}

/// Waits for DWM to finish compositing after hiding/dropping the countdown window
/// so the desktop frame captured immediately afterward is guaranteed clean (including on RDP).
pub(super) fn flush_dwm_before_capture() {
    let start = Instant::now();
    unsafe {
        let _ = DwmFlush();
        let _ = DwmFlush();
    }
    let min_wait = Duration::from_millis(35);
    if let Some(rem) = min_wait.checked_sub(start.elapsed()) {
        thread::sleep(rem);
    }
}

fn spawn_countdown_ticker(
    proxy: EventLoopProxy<AppEvent>,
    gen_id: u64,
    seconds: u8,
    cancel_flag: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let start = Instant::now();
        for elapsed in 1..=seconds {
            let target = start + Duration::from_secs(u64::from(elapsed));
            while Instant::now() < target {
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                let rem = target.saturating_duration_since(Instant::now());
                thread::sleep(rem.min(Duration::from_millis(40)));
            }
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            let remaining = seconds.saturating_sub(elapsed);
            if remaining > 0 {
                if proxy.send_event(AppEvent::CountdownTick { gen_id, remaining }).is_err() {
                    return;
                }
            } else {
                let _ = proxy.send_event(AppEvent::CountdownDone { gen_id });
            }
        }
    });
}

fn cursor_monitor_work_area() -> (i32, i32, i32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let r = info.rcWork;
            return (r.left, r.top, (r.right - r.left).max(1));
        }
    }
    (0, 0, 1920)
}
