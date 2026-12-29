use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::Graphics::Dwm::{
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SendMessageW,
    WM_SETICON,
};
use windows::core::{PCWSTR, w};
use crate::sys::window::{ActiveEventLoop, LogicalSize, ModifiersState, Window, WindowAttributes};

use crate::config::{
    AppConfig, DELAY_CUSTOM_MAX_SECS, DELAY_CUSTOM_MIN_SECS, DelayPreset, HotkeySpec, ImageFormat,
    ShapeDrawMode, ThemeMode, vk_to_name,
};
use crate::gpu::{GpuContext, GpuSurface};
use crate::io::wic;
use crate::pin::window::window_hwnd;
use crate::settings::hotkey_recorder::{HotkeyRecorder, HotkeySlot, NudgeKeySlot};
use crate::settings::widgets::{
    ThemePalette, UiRect, draw_card, draw_label, draw_pill_button, draw_slider, draw_toggle,
};
use crate::sys::autostart;
use crate::sys::tray_hotkey::TrayHotkeyHandle;

const SETTINGS_MIN_W: f64 = 480.0;
const SETTINGS_MAX_W: f64 = 820.0;
const SETTINGS_MIN_H: f64 = 280.0;
const SETTINGS_MAX_H: f64 = 720.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Hotkeys,
    Capture,
    System,
    Help,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::Hotkeys, Self::Capture, Self::System, Self::Help];

    fn title(self) -> &'static str {
        match self {
            Self::Hotkeys => "快捷键",
            Self::Capture => "截图与保存",
            Self::System => "系统与外观",
            Self::Help => "帮助",
        }
    }

    /// Computes exact logical content height for this tab.
    fn ideal_height(self) -> f64 {
        let tab_bar = 52.0;
        let row_h = 34.0;
        let status_pad = 38.0;
        let body = match self {
            Self::Hotkeys => {
                let c1 = 36.0 + (HotkeySlot::ALL.len() as f64) * row_h + 10.0;
                let c2 = 36.0 + (NudgeKeySlot::ALL.len() as f64) * row_h + 10.0;
                c1 + 12.0 + c2
            }
            Self::Capture => {
                let c1 = 36.0 + 7.0 * row_h + 10.0;
                let c2 = 36.0 + 3.0 * row_h + 10.0;
                c1 + 12.0 + c2
            }
            Self::System => 36.0 + 3.0 * row_h + 10.0,
            Self::Help => {
                let cards: f64 = HELP_SECTIONS
                    .iter()
                    .map(|(_, items)| 46.0 + (items.len() as f64) * 26.0)
                    .sum();
                cards + 12.0 * (HELP_SECTIONS.len().saturating_sub(1) as f64) + 4.0
            }
        };
        (tab_bar + body + status_pad).clamp(SETTINGS_MIN_H, SETTINGS_MAX_H)
    }
}

const HELP_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "选区与智能识别",
        &[
            ("滚轮 / Tab", "未框选时切换窗口与 UI 元素吸附层级"),
            ("Shift（拖拽选区）", "拉框锁定正方形；四角等比缩放；移动水平/垂直锁定"),
            ("Alt（拖拽选区）", "以中心点对称缩放选区"),
            ("Space（按住拖拽）", "临时整体平移选区，松开后继续调整大小"),
            ("Ctrl（拖动选区）", "8px 磁吸对齐屏幕、窗口及控件边缘"),
            ("Ctrl+方向键 / 微调", "方向键加 Ctrl 10px 步进；微调键支持斜向同时按"),
            ("双击选区 / 右键", "双击复制完成；右键逐级返回直至退出"),
        ],
    ),
    (
        "标注编辑",
        &[
            ("选中已有标注", "无工具时点击拖动或改色，Delete 键删除"),
            ("文字输入", "Shift+Enter 换行，Enter 或点击外部提交"),
        ],
    ),
    (
        "贴图与便携",
        &[
            ("滚轮 / Ctrl+滚轮", "滚轮无级缩放（15%–800%）；Ctrl+滚轮调透明度"),
            ("剪贴板直贴", "除图片外，纯文本会自动渲染为便签贴图"),
            ("配置与日志", "config.ini 与 sniptak.log 位于程序同级目录"),
        ],
    ),
];

#[derive(Debug, Clone, Copy)]
enum ControlAction {
    SwitchTab(SettingsTab),
    RecordHotkey(HotkeySlot),
    ClearHotkey(HotkeySlot),
    RecordNudge(NudgeKeySlot),
    ClearNudge(NudgeKeySlot),
    PickFolder,
    SetFormat(ImageFormat),
    SetShapeDrawMode(ShapeDrawMode),
    SetTheme(ThemeMode),
    ToggleCaptureCursor,
    ToggleHideCursorHints,
    ToggleAutoSave,
    ToggleDelayEnabled,
    SetDelayPreset(DelayPreset),
    StepDelayCustom(i8),
    EditDelayCustom,
    ToggleAutostart,
    ToggleAutostartAdmin,
    QualitySlider(UiRect),
}

pub struct SettingsWindow {
    pub window: Arc<Window>,
    pub surface: GpuSurface,
    pub recorder: HotkeyRecorder,
    pub active_tab: SettingsTab,
    pub mica_active: bool,
    pub dragging_slider: Option<UiRect>,
    pub delay_input: Option<String>,
    pub notice: Option<String>,
    pub scroll_y: f32,
    content_height: f32,
    hit_targets: Vec<(UiRect, ControlAction)>,
}

impl SettingsWindow {
    pub fn create(
        event_loop: &ActiveEventLoop,
        gpu: &GpuContext,
        cfg: &mut AppConfig,
    ) -> Result<Self, String> {
        // Sync real OS autostart status before showing settings.
        let (os_auto, os_admin) = autostart::query_autostart_state();
        cfg.autostart = os_auto;
        cfg.autostart_admin = os_admin;

        let active_tab = SettingsTab::Hotkeys;
        let ideal_h = active_tab.ideal_height();
        let attrs = WindowAttributes::default()
            .with_title(concat!("Sniptak 设置 (v", env!("CARGO_PKG_VERSION"), ")"))
            .with_logical_size(LogicalSize::new(560.0, ideal_h))
            .with_min_inner_size(LogicalSize::new(SETTINGS_MIN_W, SETTINGS_MIN_H))
            .with_max_inner_size(LogicalSize::new(SETTINGS_MAX_W, SETTINGS_MAX_H))
            .with_resizable(true)
            .with_no_redirection_bitmap(true);

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("创建设置窗口失败: {e}"))?,
        );
        let hwnd = window_hwnd(&window).ok_or_else(|| "无法获取设置窗口 HWND".to_string())?;
        apply_window_icon(hwnd);
        let mica_active = apply_mica_and_theme(hwnd, resolve_is_dark(cfg.theme_mode));

        let sz = window.inner_size();
        let surface = GpuSurface::create(gpu, hwnd, sz.width.max(1), sz.height.max(1))
            .map_err(|e| format!("创建设置渲染表面失败: {e}"))?;

        let mut win = Self {
            window,
            surface,
            recorder: HotkeyRecorder::default(),
            active_tab,
            mica_active,
            dragging_slider: None,
            delay_input: None,
            notice: None,
            scroll_y: 0.0,
            content_height: 0.0,
            hit_targets: Vec::new(),
        };
        let _ = win.render(gpu, cfg);
        Ok(win)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let _ = self.surface.resize(width, height);
        self.clamp_scroll();
    }

    pub fn scroll_by(&mut self, delta_px: f32) {
        self.scroll_y -= delta_px;
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let max_scroll = (self.content_height - self.surface.height as f32).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    pub fn hwnd(&self) -> Option<HWND> {
        window_hwnd(&self.window)
    }

    pub fn rebuild_after_device_lost(&mut self, gpu: &GpuContext, cfg: &AppConfig) -> Result<(), String> {
        let hwnd = self.hwnd().ok_or_else(|| "无效 HWND".to_string())?;
        let sz = self.window.inner_size();
        self.surface = GpuSurface::create(gpu, hwnd, sz.width.max(1), sz.height.max(1))
            .map_err(|e| format!("{e}"))?;
        let _ = self.render(gpu, cfg);
        Ok(())
    }

    pub fn commit_delay_input(&mut self, cfg: &mut AppConfig, tray: &TrayHotkeyHandle) -> bool {
        let Some(raw) = self.delay_input.take() else {
            return false;
        };
        let Ok(val) = raw.parse::<u16>() else {
            return false;
        };
        let clamped = val.clamp(DELAY_CUSTOM_MIN_SECS as u16, DELAY_CUSTOM_MAX_SECS as u16) as u8;
        if cfg.delay_custom_secs != clamped {
            cfg.delay_custom_secs = clamped;
            tray.update_delay_config(cfg.delay_enabled, cfg.delay_preset, cfg.delay_custom_secs);
            return true;
        }
        false
    }

    pub fn on_key_pressed(
        &mut self,
        vk: u32,
        mods: ModifiersState,
        cfg: &mut AppConfig,
        tray: &TrayHotkeyHandle,
    ) -> bool {
        if let Some(ref mut buf) = self.delay_input {
            match vk {
                0x1B => {
                    self.delay_input = None;
                    return false;
                }
                0x0D => {
                    return self.commit_delay_input(cfg, tray);
                }
                0x08 => {
                    buf.pop();
                    return false;
                }
                _ => {
                    if let Some(d) = vk_to_digit(vk)
                        && buf.len() < 2
                    {
                        buf.push(d);
                    }
                    return false;
                }
            }
        }
        self.recorder.on_key_pressed(vk, mods, cfg, tray)
    }

    /// Handles left mouse click at physical pixel `(px, py)`. Returns `true` if config changed.
    pub fn on_mouse_down(
        &mut self,
        px: f32,
        py: f32,
        cfg: &mut AppConfig,
        tray: &TrayHotkeyHandle,
    ) -> bool {
        let mut clicked = None;
        for &(rect, action) in &self.hit_targets {
            if rect.contains(px, py) {
                clicked = Some(action);
                break;
            }
        }

        let mut committed = false;
        if !matches!(clicked, Some(ControlAction::EditDelayCustom)) {
            committed = self.commit_delay_input(cfg, tray);
        }

        let Some(action) = clicked else {
            if self.recorder.is_recording() {
                self.recorder.cancel(cfg, tray);
            }
            return committed;
        };

        self.notice = None;
        let changed = match action {
            ControlAction::SwitchTab(tab) => {
                if self.active_tab != tab {
                    if self.recorder.is_recording() {
                        self.recorder.cancel(cfg, tray);
                    }
                    self.active_tab = tab;
                    self.scroll_y = 0.0;
                    // Adapt window height smoothly to the newly selected tab's content height.
                    let cur_logical_w =
                        (self.surface.width as f64) / self.window.scale_factor().max(1.0);
                    self.window.request_inner_size_logical(LogicalSize::new(
                        cur_logical_w.clamp(SETTINGS_MIN_W, SETTINGS_MAX_W),
                        tab.ideal_height(),
                    ));
                }
                false
            }
            ControlAction::RecordHotkey(slot) => {
                self.recorder.begin(slot, tray);
                false
            }
            ControlAction::ClearHotkey(slot) => {
                if self.recorder.is_recording() {
                    self.recorder.cancel(cfg, tray);
                }
                slot.set(cfg, HotkeySpec::new(0, 0));
                self.recorder.conflict_slot = None;
                self.recorder.status_message = None;
                tray.apply_all_hotkeys(cfg);
                true
            }
            ControlAction::RecordNudge(slot) => {
                self.recorder.begin_nudge(slot, tray);
                false
            }
            ControlAction::ClearNudge(slot) => {
                if self.recorder.is_recording() {
                    self.recorder.cancel(cfg, tray);
                }
                slot.set(cfg, 0);
                self.recorder.conflict_nudge = None;
                self.recorder.status_message = None;
                true
            }
            ControlAction::PickFolder => {
                if let Some(hwnd) = self.hwnd()
                    && let Some(dir) = wic::pick_folder(hwnd, &cfg.save_dir)
                {
                    cfg.save_dir = dir;
                    return true;
                }
                false
            }
            ControlAction::SetFormat(fmt) => {
                cfg.image_format = fmt;
                true
            }
            ControlAction::SetShapeDrawMode(mode) => {
                cfg.shape_draw_mode = mode;
                true
            }
            ControlAction::SetTheme(mode) => {
                cfg.theme_mode = mode;
                tray.set_theme_mode(mode);
                if let Some(hwnd) = self.hwnd() {
                    self.mica_active = apply_mica_and_theme(hwnd, resolve_is_dark(mode));
                }
                true
            }
            ControlAction::ToggleCaptureCursor => {
                cfg.capture_cursor = !cfg.capture_cursor;
                true
            }
            ControlAction::ToggleHideCursorHints => {
                cfg.hide_cursor_hints = !cfg.hide_cursor_hints;
                true
            }
            ControlAction::ToggleAutoSave => {
                cfg.auto_save = !cfg.auto_save;
                true
            }
            ControlAction::ToggleDelayEnabled => {
                cfg.delay_enabled = !cfg.delay_enabled;
                tray.update_delay_config(cfg.delay_enabled, cfg.delay_preset, cfg.delay_custom_secs);
                true
            }
            ControlAction::SetDelayPreset(preset) => {
                cfg.delay_preset = preset;
                tray.update_delay_config(cfg.delay_enabled, cfg.delay_preset, cfg.delay_custom_secs);
                true
            }
            ControlAction::StepDelayCustom(delta) => {
                let next = (cfg.delay_custom_secs as i16 + delta as i16)
                    .clamp(DELAY_CUSTOM_MIN_SECS as i16, DELAY_CUSTOM_MAX_SECS as i16)
                    as u8;
                if next != cfg.delay_custom_secs {
                    cfg.delay_custom_secs = next;
                    tray.update_delay_config(cfg.delay_enabled, cfg.delay_preset, cfg.delay_custom_secs);
                    true
                } else {
                    false
                }
            }
            ControlAction::EditDelayCustom => {
                if self.recorder.is_recording() {
                    self.recorder.cancel(cfg, tray);
                }
                if self.delay_input.is_none() {
                    self.delay_input = Some(cfg.delay_custom_secs.to_string());
                }
                false
            }
            ControlAction::ToggleAutostart => {
                let next = !cfg.autostart;
                match autostart::apply_autostart(next, next && cfg.autostart_admin) {
                    Ok(()) => {
                        cfg.autostart = next;
                        if !next {
                            cfg.autostart_admin = false;
                        }
                        true
                    }
                    Err(e) => {
                        self.notice = Some(e);
                        false
                    }
                }
            }
            ControlAction::ToggleAutostartAdmin => {
                let next_admin = !cfg.autostart_admin;
                match autostart::apply_autostart(true, next_admin) {
                    Ok(()) => {
                        cfg.autostart = true;
                        cfg.autostart_admin = next_admin;
                        true
                    }
                    Err(e) => {
                        self.notice = Some(e);
                        false
                    }
                }
            }
            ControlAction::QualitySlider(r) => {
                self.dragging_slider = Some(r);
                update_quality_from_x(r, px, cfg);
                true
            }
        };
        changed || committed
    }

    pub fn on_mouse_move(&mut self, px: f32, cfg: &mut AppConfig) -> bool {
        if let Some(r) = self.dragging_slider {
            update_quality_from_x(r, px, cfg);
            return true;
        }
        false
    }

    pub fn on_mouse_up(&mut self) {
        self.dragging_slider = None;
    }

    pub fn render(&mut self, gpu: &GpuContext, cfg: &AppConfig) -> windows::core::Result<()> {
        let s = self.window.scale_factor().clamp(1.0, 2.5) as f32;
        let w = self.surface.width as f32;
        let is_dark = resolve_is_dark(cfg.theme_mode);
        let pal = ThemePalette::for_dark(is_dark);
        self.hit_targets.clear();

        let pad = 18.0 * s;
        let cw = (w - pad * 2.0).max(200.0);
        let row_h = 34.0 * s;

        let ctx = &self.surface.d2d_ctx;
        unsafe {
            ctx.BeginDraw();
            let clear = if self.mica_active {
                D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }
            } else {
                pal.bg_fallback
            };
            ctx.Clear(Some(&clear));

            // --- Top Tab Bar (fixed at top) ---
            let tab_y = 12.0 * s;
            let tab_h = 30.0 * s;
            let tab_gap = 8.0 * s;
            let tab_count = SettingsTab::ALL.len() as f32;
            let tab_w = (cw - tab_gap * (tab_count - 1.0)) / tab_count;
            for (i, tab) in SettingsTab::ALL.iter().copied().enumerate() {
                let tr = UiRect::new(pad + (i as f32) * (tab_w + tab_gap), tab_y, tab_w, tab_h);
                draw_pill_button(
                    gpu,
                    ctx,
                    tr,
                    tab.title(),
                    self.active_tab == tab,
                    false,
                    &pal,
                    s,
                )?;
                self.hit_targets.push((tr, ControlAction::SwitchTab(tab)));
            }

            let clip_rect = D2D_RECT_F {
                left: 0.0,
                top: 48.0 * s,
                right: w,
                bottom: self.surface.height as f32,
            };
            ctx.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_ALIASED);

            let mut y = 52.0 * s - self.scroll_y;
            let (tog_w, tog_h, seg_w) = (42.0 * s, 22.0 * s, 64.0 * s);

            let draw_section = |y: f32, rows: f32, title: &str| -> windows::core::Result<f32> {
                let h = 36.0 * s + rows * row_h + 10.0 * s;
                draw_card(ctx, UiRect::new(pad, y, cw, h), &pal, s)?;
                draw_label(gpu, ctx, UiRect::new(pad + 14.0 * s, y + 8.0 * s, cw - 28.0 * s, 24.0 * s), title, 14.0 * s, true, false, pal.text_primary)?;
                Ok(h)
            };
            let draw_row_label = |ry: f32, w_px: f32, text: &str| {
                draw_label(gpu, ctx, UiRect::new(pad + 14.0 * s, ry, w_px * s, row_h), text, 13.0 * s, false, false, pal.text_primary)
            };

            match self.active_tab {
                SettingsTab::Hotkeys => {
                    let hk_card_h = draw_section(y, HotkeySlot::ALL.len() as f32, "全局快捷键")?;
                    let mut ry = y + 34.0 * s;
                    for slot in HotkeySlot::ALL {
                        draw_row_label(ry, 180.0, slot.label())?;
                        let btn_w = 176.0 * s;
                        let btn_r = UiRect::new(pad + cw - btn_w - 14.0 * s, ry + 3.0 * s, btn_w, 26.0 * s);
                        let is_rec = self.recorder.active_slot == Some(slot);
                        let spec = slot.get(cfg);
                        let label = if is_rec { "请按键...".into() } else { spec.format_display() };
                        draw_pill_button(gpu, ctx, btn_r, &label, is_rec, self.recorder.conflict_slot == Some(slot), &pal, s)?;
                        if !is_rec && !spec.is_empty() {
                            let clr_r = UiRect::new(btn_r.x + btn_r.w - 24.0 * s, btn_r.y, 24.0 * s, btn_r.h);
                            draw_label(gpu, ctx, clr_r, "×", 14.0 * s, false, true, pal.text_secondary)?;
                            self.hit_targets.push((clr_r, ControlAction::ClearHotkey(slot)));
                        }
                        self.hit_targets.push((btn_r, ControlAction::RecordHotkey(slot)));
                        ry += row_h;
                    }
                    y += hk_card_h + 12.0 * s;

                    let nudge_card_h = draw_section(y, NudgeKeySlot::ALL.len() as f32, "截图内快捷键（方向键始终生效）")?;
                    ry = y + 34.0 * s;
                    for slot in NudgeKeySlot::ALL {
                        draw_row_label(ry, 200.0, slot.label())?;
                        let btn_w = 120.0 * s;
                        let btn_r = UiRect::new(pad + cw - btn_w - 14.0 * s, ry + 3.0 * s, btn_w, 26.0 * s);
                        let is_rec = self.recorder.active_nudge == Some(slot);
                        let vk = slot.get(cfg);
                        let label = if is_rec { "请按键...".into() } else { vk_to_name(vk) };
                        draw_pill_button(gpu, ctx, btn_r, &label, is_rec, self.recorder.conflict_nudge == Some(slot), &pal, s)?;
                        if !is_rec && vk != 0 {
                            let clr_r = UiRect::new(btn_r.x + btn_r.w - 22.0 * s, btn_r.y, 22.0 * s, btn_r.h);
                            draw_label(gpu, ctx, clr_r, "×", 14.0 * s, false, true, pal.text_secondary)?;
                            self.hit_targets.push((clr_r, ControlAction::ClearNudge(slot)));
                        }
                        self.hit_targets.push((btn_r, ControlAction::RecordNudge(slot)));
                        ry += row_h;
                    }
                    y += nudge_card_h + 8.0 * s;
                }

                SettingsTab::Capture => {
                    let out_card_h = draw_section(y, 7.0, "截图与保存")?;
                    let mut ry = y + 34.0 * s;

                    draw_row_label(ry, 90.0, "保存目录")?;
                    let pick_w = 72.0 * s;
                    let pick_r = UiRect::new(pad + cw - pick_w - 14.0 * s, ry + 3.0 * s, pick_w, 26.0 * s);
                    draw_label(gpu, ctx, UiRect::new(pad + 102.0 * s, ry + 5.0 * s, (cw - 102.0 * s - pick_w - 26.0 * s).max(40.0), 24.0 * s), &cfg.save_dir.to_string_lossy(), 11.5 * s, false, false, pal.text_secondary)?;
                    draw_pill_button(gpu, ctx, pick_r, "选择", false, false, &pal, s)?;
                    self.hit_targets.push((pick_r, ControlAction::PickFolder));
                    ry += row_h;

                    draw_row_label(ry, 120.0, "图片格式")?;
                    let r_jpg = UiRect::new(pad + cw - seg_w - 14.0 * s, ry + 3.0 * s, seg_w, 26.0 * s);
                    let r_png = UiRect::new(r_jpg.x - seg_w - 6.0 * s, ry + 3.0 * s, seg_w, 26.0 * s);
                    draw_pill_button(gpu, ctx, r_png, "PNG", cfg.image_format == ImageFormat::Png, false, &pal, s)?;
                    draw_pill_button(gpu, ctx, r_jpg, "JPG", cfg.image_format == ImageFormat::Jpeg, false, &pal, s)?;
                    self.hit_targets.push((r_png, ControlAction::SetFormat(ImageFormat::Png)));
                    self.hit_targets.push((r_jpg, ControlAction::SetFormat(ImageFormat::Jpeg)));
                    ry += row_h;

                    draw_row_label(ry, 140.0, &format!("JPG 质量 ({}%)", cfg.jpeg_quality))?;
                    let sl_r = UiRect::new(pad + cw - 170.0 * s - 14.0 * s, ry + 5.0 * s, 170.0 * s, 22.0 * s);
                    draw_slider(ctx, sl_r, (cfg.jpeg_quality as f32 - 10.0) / 90.0, &pal)?;
                    self.hit_targets.push((sl_r, ControlAction::QualitySlider(sl_r)));
                    ry += row_h;

                    draw_row_label(ry, 220.0, "图形绘制方式（矩形/圆/线/箭头）")?;
                    let r_drag = UiRect::new(pad + cw - seg_w - 14.0 * s, ry + 3.0 * s, seg_w, 26.0 * s);
                    let r_click = UiRect::new(r_drag.x - seg_w - 6.0 * s, ry + 3.0 * s, seg_w, 26.0 * s);
                    draw_pill_button(gpu, ctx, r_click, "点击", cfg.shape_draw_mode == ShapeDrawMode::Click, false, &pal, s)?;
                    draw_pill_button(gpu, ctx, r_drag, "拖动", cfg.shape_draw_mode == ShapeDrawMode::Drag, false, &pal, s)?;
                    self.hit_targets.push((r_click, ControlAction::SetShapeDrawMode(ShapeDrawMode::Click)));
                    self.hit_targets.push((r_drag, ControlAction::SetShapeDrawMode(ShapeDrawMode::Drag)));
                    ry += row_h;

                    for (label, on, act) in [
                        ("截图中包含鼠标指针", cfg.capture_cursor, ControlAction::ToggleCaptureCursor),
                        ("不显示操作提示", cfg.hide_cursor_hints, ControlAction::ToggleHideCursorHints),
                        ("复制时自动存档", cfg.auto_save, ControlAction::ToggleAutoSave),
                    ] {
                        draw_row_label(ry, 200.0, label)?;
                        let r = UiRect::new(pad + cw - tog_w - 14.0 * s, ry + 5.0 * s, tog_w, tog_h);
                        draw_toggle(ctx, r, on, &pal)?;
                        self.hit_targets.push((r, act));
                        ry += row_h;
                    }
                    y += out_card_h + 12.0 * s;

                    let delay_card_h = draw_section(y, 3.0, "延迟截图")?;
                    ry = y + 34.0 * s;

                    draw_row_label(ry, 200.0, "开启延迟截图")?;
                    let delay_tog_r = UiRect::new(pad + cw - tog_w - 14.0 * s, ry + 5.0 * s, tog_w, tog_h);
                    draw_toggle(ctx, delay_tog_r, cfg.delay_enabled, &pal)?;
                    self.hit_targets.push((delay_tog_r, ControlAction::ToggleDelayEnabled));
                    ry += row_h;

                    draw_row_label(ry, 120.0, "延迟档位")?;
                    let p_w = 64.0 * s;
                    for (i, (label, preset)) in [
                        ("自定义", DelayPreset::Custom),
                        ("5 秒", DelayPreset::Sec5),
                        ("3 秒", DelayPreset::Sec3),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let r = UiRect::new(
                            pad + cw - p_w - 14.0 * s - (i as f32) * (p_w + 6.0 * s),
                            ry + 3.0 * s,
                            p_w,
                            26.0 * s,
                        );
                        draw_pill_button(gpu, ctx, r, label, cfg.delay_preset == preset, false, &pal, s)?;
                        self.hit_targets.push((r, ControlAction::SetDelayPreset(preset)));
                    }
                    ry += row_h;

                    draw_row_label(ry, 160.0, "自定义秒数（1–60秒）")?;
                    let step_w = 28.0 * s;
                    let val_w = 72.0 * s;
                    let gap = 6.0 * s;
                    let plus_r = UiRect::new(pad + cw - step_w - 14.0 * s, ry + 3.0 * s, step_w, 26.0 * s);
                    let val_r = UiRect::new(plus_r.x - val_w - gap, ry + 3.0 * s, val_w, 26.0 * s);
                    let minus_r = UiRect::new(val_r.x - step_w - gap, ry + 3.0 * s, step_w, 26.0 * s);
                    let is_editing = self.delay_input.is_some();
                    let val_label = match self.delay_input.as_deref() {
                        Some(buf) => format!("{buf}|"),
                        None => format!("{} 秒", cfg.delay_custom_secs),
                    };
                    draw_pill_button(gpu, ctx, minus_r, "-", false, false, &pal, s)?;
                    draw_pill_button(gpu, ctx, val_r, &val_label, is_editing, false, &pal, s)?;
                    draw_pill_button(gpu, ctx, plus_r, "+", false, false, &pal, s)?;
                    self.hit_targets.push((minus_r, ControlAction::StepDelayCustom(-1)));
                    self.hit_targets.push((val_r, ControlAction::EditDelayCustom));
                    self.hit_targets.push((plus_r, ControlAction::StepDelayCustom(1)));

                    y += delay_card_h + 8.0 * s;
                }

                SettingsTab::System => {
                    let sys_card_h = draw_section(y, 3.0, "系统与外观")?;
                    let mut ry = y + 34.0 * s;
                    for (label, on, act) in [
                        ("开机自启", cfg.autostart, ControlAction::ToggleAutostart),
                        ("管理员提权自启（任务计划）", cfg.autostart_admin, ControlAction::ToggleAutostartAdmin),
                    ] {
                        draw_row_label(ry, 260.0, label)?;
                        let r = UiRect::new(pad + cw - tog_w - 14.0 * s, ry + 5.0 * s, tog_w, tog_h);
                        draw_toggle(ctx, r, on, &pal)?;
                        self.hit_targets.push((r, act));
                        ry += row_h;
                    }

                    draw_row_label(ry, 100.0, "界面主题")?;
                    let t_w = 58.0 * s;
                    for (i, (label, mode)) in [("深色", ThemeMode::Dark), ("浅色", ThemeMode::Light), ("跟随", ThemeMode::System)].into_iter().enumerate() {
                        let r = UiRect::new(pad + cw - t_w - 14.0 * s - (i as f32) * (t_w + 6.0 * s), ry + 3.0 * s, t_w, 26.0 * s);
                        draw_pill_button(gpu, ctx, r, label, cfg.theme_mode == mode, false, &pal, s)?;
                        self.hit_targets.push((r, ControlAction::SetTheme(mode)));
                    }
                    y += sys_card_h + 8.0 * s;
                }

                SettingsTab::Help => {
                    let help_row_h = 26.0 * s;
                    let key_w = 148.0 * s;
                    for &(title, items) in HELP_SECTIONS {
                        let card_h = 36.0 * s + (items.len() as f32) * help_row_h + 10.0 * s;
                        draw_card(ctx, UiRect::new(pad, y, cw, card_h), &pal, s)?;
                        draw_label(
                            gpu,
                            ctx,
                            UiRect::new(pad + 14.0 * s, y + 8.0 * s, cw - 28.0 * s, 24.0 * s),
                            title,
                            14.0 * s,
                            true,
                            false,
                            pal.text_primary,
                        )?;
                        let mut ry = y + 34.0 * s;
                        for &(key, desc) in items {
                            draw_label(
                                gpu,
                                ctx,
                                UiRect::new(pad + 14.0 * s, ry, key_w, help_row_h),
                                key,
                                12.0 * s,
                                true,
                                false,
                                pal.accent,
                            )?;
                            draw_label(
                                gpu,
                                ctx,
                                UiRect::new(
                                    pad + 14.0 * s + key_w + 6.0 * s,
                                    ry,
                                    (cw - 28.0 * s - key_w - 6.0 * s).max(80.0),
                                    help_row_h,
                                ),
                                desc,
                                12.0 * s,
                                false,
                                false,
                                pal.text_secondary,
                            )?;
                            ry += help_row_h;
                        }
                        y += card_h + 10.0 * s;
                    }
                }
            }

            // Status / conflict feedback banner if present
            if let Some(msg) = self.recorder.status_message.as_deref().or(self.notice.as_deref()) {
                let col = if self.recorder.conflict_slot.is_some()
                    || self.recorder.conflict_nudge.is_some()
                    || self.notice.is_some()
                {
                    pal.danger
                } else {
                    pal.accent
                };
                draw_label(gpu, ctx, UiRect::new(pad, y, cw, 24.0 * s), msg, 12.0 * s, false, false, col)?;
                y += 26.0 * s;
            }

            ctx.PopAxisAlignedClip();

            self.content_height = y + self.scroll_y + 14.0 * s;
            ctx.EndDraw(None, None)?;
        }
        self.clamp_scroll();
        self.surface.present(1)
    }
}

fn apply_window_icon(hwnd: HWND) {
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return;
        };
        let res_id = PCWSTR(std::ptr::without_provenance(1));
        if let Ok(small) = LoadImageW(Some(hinst.into()), res_id, IMAGE_ICON, 16, 16, LR_SHARED) {
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small.0 as isize)));
        }
        if let Ok(big) = LoadImageW(Some(hinst.into()), res_id, IMAGE_ICON, 32, 32, LR_SHARED | LR_DEFAULTSIZE) {
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(big.0 as isize)));
        }
    }
}

fn update_quality_from_x(r: UiRect, px: f32, cfg: &mut AppConfig) {
    let norm = ((px - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
    cfg.jpeg_quality = (10.0 + norm * 90.0).round() as u8;
}

/// Applies Win11 Mica backdrop + immersive dark/light titlebar.
/// Returns `true` if Mica succeeded (Win11 22H2+); `false` on Win10 (caller draws solid bg).
fn apply_mica_and_theme(hwnd: HWND, is_dark: bool) -> bool {
    unsafe {
        let dark_val: i32 = i32::from(is_dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // DWMSBT_MAINWINDOW = 2 (Mica)
        let backdrop: i32 = 2;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

fn vk_to_digit(vk: u32) -> Option<char> {
    match vk {
        0x30..=0x39 => Some((b'0' + (vk - 0x30) as u8) as char),
        0x60..=0x69 => Some((b'0' + (vk - 0x60) as u8) as char),
        _ => None,
    }
}

pub fn resolve_is_dark(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => query_system_dark_mode(),
    }
}

fn query_system_dark_mode() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let mut val: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            None,
            Some(&mut val as *mut _ as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { val == 0 } else { true }
    }
}
