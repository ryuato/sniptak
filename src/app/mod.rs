mod capture;
mod capture_input;

use std::collections::HashMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::WindowId;

use crate::capture::detect::{UiaDetectorWorker, query_hover_candidates};
use crate::capture::history::CaptureHistory;
use crate::config::{AppConfig, ImageFormat};
use crate::editor::renderer::OcrOverlayState;
use crate::event::AppEvent;
use crate::gpu::{GpuContext, is_device_lost, trim_process_working_set};
use crate::io::clipboard::{ClipboardContent, copy_image_to_clipboard, read_clipboard_content};
use crate::io::wic;
use crate::pin::{PinMenuAction, PinWindow, render_text_note_card};
use crate::settings::SettingsWindow;
use crate::sys::tray_hotkey::TrayHotkeyHandle;

use capture::{CaptureSession, recompute_session_toolbar};
use capture_input::update_ocr_selection_banner;

pub struct SniptakApp {
    proxy: EventLoopProxy<AppEvent>,
    tray: TrayHotkeyHandle,
    uia_worker: UiaDetectorWorker,
    config: AppConfig,
    config_path: PathBuf,
    gpu: Option<GpuContext>,
    capture: Option<CaptureSession>,
    pins: HashMap<WindowId, PinWindow>,
    pin_last_click: HashMap<WindowId, Instant>,
    pin_cursor_pos: HashMap<WindowId, (f32, f32)>,
    pins_boss_hidden: bool,
    settings: Option<SettingsWindow>,
    history: CaptureHistory,
    modifiers: ModifiersState,
    capture_gen: u64,
    idle_gen: u64,
    capture_closed_at: Option<Instant>,
}

impl SniptakApp {
    pub fn new(
        proxy: EventLoopProxy<AppEvent>,
        tray: TrayHotkeyHandle,
        uia_worker: UiaDetectorWorker,
        config: AppConfig,
        config_path: PathBuf,
    ) -> Self {
        Self {
            proxy,
            tray,
            uia_worker,
            config,
            config_path,
            gpu: None,
            capture: None,
            pins: HashMap::new(),
            pin_last_click: HashMap::new(),
            pin_cursor_pos: HashMap::new(),
            pins_boss_hidden: false,
            settings: None,
            history: CaptureHistory::default(),
            modifiers: ModifiersState::empty(),
            capture_gen: 0,
            idle_gen: 0,
            capture_closed_at: None,
        }
    }

    pub(super) fn sync_tray_pin_counts(&self) {
        let total = self.pins.len();
        let hidden = self.pins.values().filter(|p| p.hidden_by_boss).count();
        let click_through = self.pins.values().filter(|p| p.click_through).count();
        self.tray.update_pin_counts(total, hidden, click_through);
    }

    pub(super) fn ensure_gpu(&mut self) -> Result<&GpuContext, String> {
        if self.gpu.is_none() {
            self.gpu = Some(GpuContext::create().map_err(|e| format!("初始化 GPU 失败: {e}"))?);
        }
        Ok(self.gpu.as_ref().unwrap())
    }

    fn has_any_window(&self) -> bool {
        self.capture.is_some() || !self.pins.is_empty() || self.settings.is_some()
    }

    pub(super) fn schedule_gpu_idle_release_if_empty(&mut self) {
        if self.has_any_window() {
            return;
        }
        self.idle_gen += 1;
        let idle_id = self.idle_gen;
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(5));
            let _ = proxy.send_event(AppEvent::GpuIdleRelease(idle_id));
        });
    }

    pub(super) fn handle_device_lost(&mut self) {
        self.gpu = None;
        let Ok(new_gpu) = GpuContext::create() else {
            return;
        };
        for pin in self.pins.values_mut() {
            let _ = pin.rebuild_after_device_lost(&new_gpu);
        }
        if let Some(ref mut settings) = self.settings {
            let _ = settings.rebuild_after_device_lost(&new_gpu, &self.config);
        }
        self.gpu = Some(new_gpu);
    }

    fn save_config(&self) {
        let _ = self.config.save_to_disk(&self.config_path);
    }

    pub(super) fn add_pin_window(&mut self, pin: PinWindow) {
        self.pins.insert(pin.window.id(), pin);
        self.sync_tray_pin_counts();
    }

    fn action_pin_clipboard(&mut self, event_loop: &ActiveEventLoop) {
        if self.ensure_gpu().is_err() {
            return;
        }
        let gpu = self.gpu.as_ref().unwrap();
        match read_clipboard_content(&gpu.wic_factory) {
            ClipboardContent::Image { width, height, pbgra, png_bytes } => {
                match PinWindow::create(event_loop, gpu, width, height, &pbgra, png_bytes, (120, 120)) {
                    Ok(pin) => self.add_pin_window(pin),
                    Err(e) => self.tray.show_balloon("剪贴板贴图失败", &e),
                }
            }
            ClipboardContent::Text(text) => match render_text_note_card(gpu, &text) {
                Ok((w, h, pbgra, png_bytes)) => {
                    if let Ok(pin) = PinWindow::create(event_loop, gpu, w, h, &pbgra, png_bytes, (140, 140)) {
                        self.add_pin_window(pin);
                    }
                }
                Err(e) => self.tray.show_balloon("文本便签渲染失败", &e),
            },
            ClipboardContent::Empty => {
                self.tray.show_balloon("剪贴板直贴", "剪贴板中没有图片或纯文本内容");
                self.schedule_gpu_idle_release_if_empty();
            }
        }
    }

    fn action_restore_last_closed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(item) = self.history.pop_latest() else {
            self.tray.show_balloon("历史恢复", "暂无可恢复的截图或贴图");
            return;
        };
        if self.ensure_gpu().is_err() {
            return;
        }
        let gpu = self.gpu.as_ref().unwrap();
        if let Ok((w, h, pbgra)) = wic::decode_image_to_pbgra(&gpu.wic_factory, &item.png_bytes)
            && let Ok(pin) = PinWindow::create(event_loop, gpu, w, h, &pbgra, item.png_bytes, (item.screen_rect.left, item.screen_rect.top))
        {
            self.add_pin_window(pin);
        }
    }

    fn action_toggle_all_pins(&mut self) {
        if self.pins.is_empty() {
            return;
        }
        self.pins_boss_hidden = !self.pins_boss_hidden;
        for pin in self.pins.values_mut() {
            pin.set_boss_hidden(self.pins_boss_hidden);
        }
        self.sync_tray_pin_counts();
    }

    fn action_restore_click_through_pins(&mut self) {
        for pin in self.pins.values_mut() {
            if pin.click_through {
                pin.set_click_through(false);
                pin.window.request_redraw();
            }
        }
        self.sync_tray_pin_counts();
    }

    fn open_settings(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(ref settings) = self.settings {
            settings.window.focus_window();
            return;
        }
        if self.ensure_gpu().is_err() {
            return;
        }
        let gpu = self.gpu.as_ref().unwrap();
        match SettingsWindow::create(event_loop, gpu, &mut self.config) {
            Ok(win) => self.settings = Some(win),
            Err(e) => self.tray.show_balloon("打开设置失败", &e),
        }
    }

    fn handle_pin_event(&mut self, event_loop: &ActiveEventLoop, wid: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                let lost = self
                    .gpu
                    .as_ref()
                    .zip(self.pins.get(&wid))
                    .is_some_and(|(gpu, pin)| pin.render(gpu).err().is_some_and(|e| is_device_lost(&e)));
                if lost {
                    self.handle_device_lost();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pin_cursor_pos.insert(wid, (position.x as f32, position.y as f32));
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => {
                    if let Some(pin) = self.pins.get_mut(&wid) {
                        let now = Instant::now();
                        let is_dbl = self.pin_last_click.get(&wid).is_some_and(|t| now.duration_since(*t) <= Duration::from_millis(320));
                        self.pin_last_click.insert(wid, now);
                        if is_dbl {
                            pin.toggle_thumbnail();
                            pin.window.request_redraw();
                        } else {
                            let _ = pin.window.drag_window();
                        }
                    }
                }
                (MouseButton::Right, ElementState::Pressed) => {
                    if let Some(act) = self.pins.get(&wid).and_then(|p| p.show_context_menu()) {
                        self.apply_pin_menu_action(event_loop, wid, act);
                    }
                }
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if let Some(pin) = self.pins.get_mut(&wid) {
                    if self.modifiers.control_key() {
                        pin.adjust_opacity(if dy > 0.0 { 0.08 } else { -0.08 });
                    } else {
                        pin.adjust_scale(if dy > 0.0 { 1.10 } else { 1.0 / 1.10 });
                    }
                    pin.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if self.capture.is_some() {
                        if code == KeyCode::Escape {
                            self.close_capture();
                        }
                        return;
                    }
                    match code {
                        KeyCode::Escape => {
                            let recently_closed = self.capture_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(350));
                            if !event.repeat && !recently_closed {
                                self.capture_closed_at = Some(Instant::now());
                                self.apply_pin_menu_action(event_loop, wid, PinMenuAction::Close);
                            }
                        }
                        KeyCode::KeyC if self.modifiers.control_key() => self.apply_pin_menu_action(event_loop, wid, PinMenuAction::Copy),
                        KeyCode::KeyS if self.modifiers.control_key() => self.apply_pin_menu_action(event_loop, wid, PinMenuAction::Save),
                        _ => {}
                    }
                }
            }
            WindowEvent::CloseRequested => self.apply_pin_menu_action(event_loop, wid, PinMenuAction::Close),
            _ => {}
        }
    }

    fn apply_pin_menu_action(&mut self, event_loop: &ActiveEventLoop, wid: WindowId, action: PinMenuAction) {
        match action {
            PinMenuAction::Copy => {
                if let (Some(gpu), Some(pin)) = (self.gpu.as_ref(), self.pins.get(&wid))
                    && let Ok((w, h, pbgra)) = wic::decode_image_to_pbgra(&gpu.wic_factory, &pin.png_bytes)
                {
                    let _ = copy_image_to_clipboard(w, h, &pbgra, &pin.png_bytes);
                }
            }
            PinMenuAction::Save => {
                if let (Some(gpu), Some(pin)) = (self.gpu.as_ref(), self.pins.get(&wid)) {
                    let owner = pin.hwnd().unwrap_or_default();
                    let name = self.config.format_filename();
                    if let Some((path, fmt)) = wic::pick_save_file(owner, &self.config.save_dir, &name, self.config.image_format) {
                        let res = match fmt {
                            ImageFormat::Png => fs::write(&path, &pin.png_bytes).map_err(|e| format!("{e}")),
                            ImageFormat::Jpeg => wic::decode_image_to_pbgra(&gpu.wic_factory, &pin.png_bytes)
                                .and_then(|(w, h, b)| wic::encode_jpeg(&gpu.wic_factory, w, h, &b, self.config.jpeg_quality))
                                .and_then(|b| fs::write(&path, b).map_err(|e| format!("{e}"))),
                        };
                        if let Err(e) = res {
                            self.tray.show_balloon("保存失败", &e);
                        }
                    }
                }
            }
            PinMenuAction::Reannotate => {
                if let Some(rect) = self.pins.get(&wid).map(|p| p.screen_rect()) {
                    self.start_capture(event_loop, Some(rect), true);
                }
            }
            PinMenuAction::ResetScale => {
                if let Some(pin) = self.pins.get_mut(&wid) {
                    pin.reset_scale();
                    pin.window.request_redraw();
                }
            }
            PinMenuAction::ToggleClickThrough => {
                if let Some(pin) = self.pins.get_mut(&wid) {
                    pin.set_click_through(!pin.click_through);
                }
                self.sync_tray_pin_counts();
            }
            PinMenuAction::ToggleThumbnail => {
                if let Some(pin) = self.pins.get_mut(&wid) {
                    pin.toggle_thumbnail();
                    pin.window.request_redraw();
                }
            }
            PinMenuAction::Close => {
                if let Some(pin) = self.pins.remove(&wid) {
                    let rect = pin.screen_rect();
                    self.history.push_png(pin.orig_w, pin.orig_h, pin.png_bytes, rect);
                    self.pin_last_click.remove(&wid);
                    self.pin_cursor_pos.remove(&wid);
                }
                if self.pins.is_empty() {
                    self.pins_boss_hidden = false;
                }
                self.sync_tray_pin_counts();
                self.schedule_gpu_idle_release_if_empty();
            }
        }
    }

    fn handle_settings_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                let lost = self
                    .gpu
                    .as_ref()
                    .zip(self.settings.as_mut())
                    .is_some_and(|(gpu, s)| s.render(gpu, &self.config).err().is_some_and(|e| is_device_lost(&e)));
                if lost {
                    self.handle_device_lost();
                }
            }
            WindowEvent::Resized(new_size) => {
                if let Some(ref mut settings) = self.settings {
                    settings.resize(new_size.width, new_size.height);
                    settings.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(ref mut settings) = self.settings {
                    let s = settings.window.scale_factor().clamp(1.0, 2.5) as f32;
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y * 36.0 * s,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32,
                    };
                    settings.scroll_by(dy);
                    settings.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (px, py) = (position.x as f32, position.y as f32);
                if let Some(ref s) = self.settings {
                    self.pin_cursor_pos.insert(s.window.id(), (px, py));
                }
                let changed = self.settings.as_mut().is_some_and(|s| {
                    let c = s.on_mouse_move(px, &mut self.config);
                    if c {
                        s.window.request_redraw();
                    }
                    c
                });
                if changed {
                    self.save_config();
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let changed = self.settings.as_mut().is_some_and(|s| {
                    let (px, py) = self.pin_cursor_pos.get(&s.window.id()).copied().unwrap_or((0.0, 0.0));
                    let c = match state {
                        ElementState::Pressed => s.on_mouse_down(px, py, &mut self.config, &self.tray),
                        ElementState::Released => {
                            s.on_mouse_up();
                            false
                        }
                    };
                    s.window.request_redraw();
                    c
                });
                if changed {
                    self.save_config();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let changed = self.settings.as_mut().is_some_and(|s| {
                        let c = s.on_key_pressed(code, self.modifiers, &mut self.config, &self.tray);
                        s.window.request_redraw();
                        c
                    });
                    if changed {
                        self.save_config();
                    }
                }
            }
            WindowEvent::CloseRequested => {
                if let Some(mut settings) = self.settings.take() {
                    if settings.recorder.is_recording() {
                        settings.recorder.cancel(&self.config, &self.tray);
                    }
                }
                self.schedule_gpu_idle_release_if_empty();
            }
            _ => {}
        }
    }

    fn dispatch_user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::StartCapture => self.start_capture(event_loop, None, false),
            AppEvent::RepeatLastCapture => {
                let last = self.history.last_selection;
                self.start_capture(event_loop, last, false);
            }
            AppEvent::PinClipboard => self.action_pin_clipboard(event_loop),
            AppEvent::ToggleAllPins => self.action_toggle_all_pins(),
            AppEvent::RestoreClickThroughPins => self.action_restore_click_through_pins(),
            AppEvent::RestoreLastClosed => self.action_restore_last_closed(event_loop),
            AppEvent::OpenSettings => self.open_settings(event_loop),
            AppEvent::UiaElementsReady { capture_gen, elements } => {
                if let Some(ref mut session) = self.capture
                    && session.gen_id == capture_gen
                {
                    for el in elements {
                        if !session.uia_elements.iter().any(|e| e.rect == el.rect) {
                            session.uia_elements.push(el);
                        }
                    }
                    if session.uia_elements.len() > 240 {
                        let drop_n = session.uia_elements.len() - 240;
                        session.uia_elements.drain(0..drop_n);
                    }
                    if session.selection.is_empty() {
                        let (vx, vy) = session.cursor_pos;
                        if let Some(ov) = session.overlays.values().find(|o| o.monitor_rect.contains(vx, vy)) {
                            session.hover_candidates = query_hover_candidates(vx, vy, &session.top_windows, &session.uia_elements, ov.monitor_rect);
                            session.hover_level = 0;
                        }
                        self.request_capture_redraw();
                    }
                }
            }
            AppEvent::OcrOverlayReady { capture_gen, origin, result } => {
                if let Some(ref mut session) = self.capture
                    && session.gen_id == capture_gen
                {
                    match result {
                        Ok(words) if !words.is_empty() => {
                            let len = words.len();
                            let mut state = OcrOverlayState { origin, words, selected: vec![false; len], anchor_word: None, banner_text: String::new(), loading: false };
                            update_ocr_selection_banner(&mut state);
                            session.ocr_overlay = Some(state);
                        }
                        Ok(_) => {
                            session.ocr_overlay = Some(OcrOverlayState {
                                origin,
                                words: Vec::new(),
                                selected: Vec::new(),
                                anchor_word: None,
                                banner_text: "未在选区内检测到可识别文字（Esc 退出 OCR）".into(),
                                loading: false,
                            });
                        }
                        Err(e) => {
                            session.ocr_overlay = None;
                            recompute_session_toolbar(session);
                            self.tray.show_balloon("离线 OCR 提示", &e);
                        }
                    }
                    self.request_capture_redraw();
                }
            }
            AppEvent::GpuIdleRelease(gen_id) => {
                if gen_id == self.idle_gen && !self.has_any_window() {
                    self.gpu = None;
                    trim_process_working_set();
                }
            }
            AppEvent::Quit => {
                self.capture = None;
                self.pins.clear();
                self.settings = None;
                self.gpu = None;
                self.tray.shutdown();
                event_loop.exit();
            }
        }
    }

    fn dispatch_window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if self.capture.as_ref().is_some_and(|s| s.overlays.contains_key(&window_id)) {
            self.handle_capture_event(event_loop, window_id, event);
        } else if self.pins.contains_key(&window_id) {
            self.handle_pin_event(event_loop, window_id, event);
        } else if self.settings.as_ref().is_some_and(|s| s.window.id() == window_id) {
            self.handle_settings_event(event);
        }
    }
}

impl ApplicationHandler<AppEvent> for SniptakApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        let tray = self.tray.clone();
        if catch_unwind(AssertUnwindSafe(|| self.dispatch_user_event(event_loop, event))).is_err() {
            crate::log_error_line("RECOVERED", "Recovered from panic in user_event");
            tray.show_balloon("Sniptak 异常已拦截", "已将详细错误写入 sniptak.log，程序继续运行");
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let tray = self.tray.clone();
        if catch_unwind(AssertUnwindSafe(|| self.dispatch_window_event(event_loop, window_id, event))).is_err() {
            if let Some(ref mut session) = self.capture {
                session.annotations.draft = None;
                session.drag = None;
            }
            crate::log_error_line("RECOVERED", "Recovered from panic in window_event");
            tray.show_balloon("Sniptak 异常已拦截", "已将详细错误写入 sniptak.log，程序继续运行");
        }
    }
}
