use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    SetForegroundWindow,
};
use crate::sys::window::{
    ActiveEventLoop, CursorIcon, OwnedCursor, PhysicalPosition, PhysicalSize, Window,
    WindowAttributes, WindowId, create_argb_cursor,
};

use crate::capture::detect::{TopWindowInfo, UiElementRect, collect_top_windows};
use crate::capture::{DesktopCapture, PhysRect, capture_all_monitors};
use crate::config::{ImageFormat, MosaicStyle, ShapeDrawMode};
use crate::editor::annotation::{Annotation, AnnotationStore, StepKind, StepStyle, ToolKind};
use crate::editor::renderer::{
    EditorRenderParams, OcrOverlayState, build_mosaic_bitmap, measure_text_size,
    render_editor_frame, render_export_bgra, render_step_cursor_bgra,
};
use crate::editor::selection::DragSession;
use crate::editor::toolbar::{ToolbarAction, ToolbarLayout, compute_toolbar_layout, draft_cursor_hint};
use crate::event::AppEvent;
use crate::gpu::{GpuSurface, is_device_lost};
use crate::io::clipboard::copy_image_to_clipboard;
use crate::io::{ocr, wic};
use crate::pin::PinWindow;
use crate::pin::window::window_hwnd;

use super::SniptakApp;
use super::capture_input::{
    hovered_annotation_index, is_circle_brush_hover, is_object_eraser_hover, sync_capture_cursor,
};

pub(super) type CaptureCursor = CursorIcon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StepCursorKey {
    number: u32,
    color_rgba: [u8; 4],
    radius_tenths: u16,
    style: StepStyle,
    kind: StepKind,
}

impl StepCursorKey {
    fn from_store(store: &AnnotationStore) -> Self {
        let c = store.current_color();
        Self {
            number: store.next_step_number,
            color_rgba: [
                (c.r * 255.0).round() as u8,
                (c.g * 255.0).round() as u8,
                (c.b * 255.0).round() as u8,
                (c.a * 255.0).round() as u8,
            ],
            radius_tenths: ((store.current_stroke_width() * 0.5).clamp(6.0, 64.0) * 10.0).round() as u16,
            style: store.step_style,
            kind: store.step_kind,
        }
    }
}

pub(super) struct StepCursorCache {
    pub key: StepCursorKey,
    pub cursor: OwnedCursor,
}

pub(super) struct CaptureOverlayWindow {
    pub window: Arc<Window>,
    pub surface: GpuSurface,
    pub monitor_rect: PhysRect,
    pub bg_bitmap: ID2D1Bitmap1,
    pub mosaic_bitmap: Option<ID2D1Bitmap1>,
    pub cursor_bitmap: Option<ID2D1Bitmap1>,
    pub current_cursor: CaptureCursor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolbarDragKind {
    SizeSlider,
    ColorSv,
    ColorHue,
}

pub(super) struct CaptureSession {
    pub gen_id: u64,
    pub desktop: DesktopCapture,
    pub overlays: Vec<CaptureOverlayWindow>,
    pub top_windows: Vec<TopWindowInfo>,
    pub uia_elements: Vec<UiElementRect>,
    pub selection: PhysRect,
    pub lock_selection: bool,
    pub hover_candidates: Vec<PhysRect>,
    pub hover_level: usize,
    pub drag: Option<DragSession>,
    pub annotations: AnnotationStore,
    pub toolbar: ToolbarLayout,
    pub hovered_toolbar_btn: Option<usize>,
    pub toolbar_drag: Option<ToolbarDragKind>,
    pub ocr_overlay: Option<OcrOverlayState>,
    pub cursor_pos: (i32, i32),
    pub held_nudge_dirs: [bool; 4],
    pub magnifier_rgb_mode: bool,
    pub show_cursor: bool,
    pub shape_draw_mode: ShapeDrawMode,
    pub last_click_time: Option<Instant>,
    pub last_click_pos: (i32, i32),
    /// Kept after `overlays` so overlay windows drop before freeing the native `HCURSOR`.
    pub step_cursor_cache: Option<StepCursorCache>,
}

impl CaptureSession {
    pub(super) fn overlay(&self, wid: WindowId) -> Option<&CaptureOverlayWindow> {
        self.overlays.iter().find(|ov| ov.window.id() == wid)
    }

    pub(super) fn overlay_mut(&mut self, wid: WindowId) -> Option<&mut CaptureOverlayWindow> {
        self.overlays.iter_mut().find(|ov| ov.window.id() == wid)
    }
}

impl SniptakApp {
    pub(super) fn start_capture(
        &mut self,
        event_loop: &ActiveEventLoop,
        preset_selection: Option<PhysRect>,
        lock_selection: bool,
    ) {
        if self.capture.is_some() || self.ensure_gpu().is_err() {
            return;
        }
        let gpu = self.gpu.as_ref().unwrap();

        let desktop = match capture_all_monitors(gpu) {
            Ok(d) => d,
            Err(e) => {
                self.tray.show_balloon("Sniptak 抓屏失败", &e);
                self.schedule_gpu_idle_release_if_empty();
                return;
            }
        };

        let top_windows = collect_top_windows(desktop.virtual_bounds);
        self.capture_gen += 1;
        let gen_id = self.capture_gen;
        self.uia_worker.reset_session();

        let mut overlays = Vec::with_capacity(desktop.monitors.len());
        for mon in &desktop.monitors {
            let (w, h) = (mon.rect.width().max(1) as u32, mon.rect.height().max(1) as u32);
            let attrs = WindowAttributes::default()
                .with_title("Sniptak Capture")
                .with_visible(false)
                .with_decorations(false)
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
                .with_always_on_top(true)
                .with_resizable(false)
                .with_physical_size(PhysicalSize::new(w, h))
                .with_position(PhysicalPosition::new(mon.rect.left, mon.rect.top));

            let Ok(window) = event_loop.create_window(attrs) else {
                continue;
            };
            let window = Arc::new(window);
            let Some(hwnd) = window_hwnd(&window) else {
                continue;
            };
            unsafe {
                let disable: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TRANSITIONS_FORCEDISABLED,
                    &disable as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
            }
            let Ok(surface) = GpuSurface::create(gpu, hwnd, w, h) else {
                continue;
            };
            let Ok(bg_bitmap) = gpu.create_premultiplied_bitmap(&surface.d2d_ctx, w, h, &mon.bgra) else {
                continue;
            };
            let mosaic_bitmap = build_mosaic_bitmap(gpu, &surface.d2d_ctx, w, h, &mon.bgra).ok();
            let cursor_bitmap = desktop.cursor.as_ref().and_then(|c| {
                gpu.create_premultiplied_bitmap(
                    &surface.d2d_ctx,
                    c.rect.width().max(1) as u32,
                    c.rect.height().max(1) as u32,
                    &c.bgra_patch,
                )
                .ok()
            });

            overlays.push(CaptureOverlayWindow {
                window,
                surface,
                monitor_rect: mon.rect,
                bg_bitmap,
                mosaic_bitmap,
                cursor_bitmap,
                current_cursor: CursorIcon::Crosshair,
            });
        }

        if overlays.is_empty() {
            self.schedule_gpu_idle_release_if_empty();
            return;
        }

        let annotations = AnnotationStore::with_tool_widths(
            self.config.tool_widths,
            self.config.mosaic_style == MosaicStyle::Blur,
        );
        let selection = preset_selection.map(|r| r.intersect(&desktop.virtual_bounds)).unwrap_or_default();
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }

        let mut session = CaptureSession {
            gen_id,
            desktop,
            overlays,
            top_windows,
            uia_elements: Vec::new(),
            selection,
            lock_selection: lock_selection && !selection.is_empty(),
            hover_candidates: Vec::new(),
            hover_level: 0,
            drag: None,
            annotations,
            toolbar: ToolbarLayout::default(),
            hovered_toolbar_btn: None,
            toolbar_drag: None,
            ocr_overlay: None,
            cursor_pos: (pt.x, pt.y),
            held_nudge_dirs: [false; 4],
            magnifier_rgb_mode: false,
            show_cursor: self.config.capture_cursor,
            shape_draw_mode: self.config.shape_draw_mode,
            last_click_time: None,
            last_click_pos: (0, 0),
            step_cursor_cache: None,
        };
        recompute_session_toolbar(&mut session);
        self.capture = Some(session);
        self.render_all_capture_overlays();

        if let Some(ref session) = self.capture {
            for ov in &session.overlays {
                ov.window.set_cursor(CursorIcon::Crosshair);
                ov.window.set_visible(true);
            }
            let target_ov = session
                .overlays
                .iter()
                .find(|ov| ov.monitor_rect.contains(pt.x, pt.y))
                .or_else(|| session.overlays.first());
            if let Some(ov) = target_ov {
                if let Some(hwnd) = window_hwnd(&ov.window) {
                    force_foreground_window(hwnd);
                }
                ov.window.focus_window();
            }
        }
    }

    pub(super) fn close_capture(&mut self) {
        if let Some(session) = self.capture.take() {
            if !session.selection.is_empty() {
                self.history.record_selection(session.selection);
            }
            self.persist_tool_widths(session.annotations.tool_widths);
            drop(session);
            self.capture_closed_at = Some(Instant::now());
        }
        self.schedule_gpu_idle_release_if_empty();
    }

    fn export_current_capture(&mut self) -> Result<(u32, u32, Vec<u8>, Vec<u8>, PhysRect), String> {
        let gpu = self.gpu.as_ref().ok_or_else(|| "GPU 未初始化".to_string())?;
        let session = self.capture.as_mut().ok_or_else(|| "无活跃截图".to_string())?;
        session.annotations.commit_active_text();
        session.annotations.commit_active_polyline(false);
        session.annotations.draft = None;
        let sel = if !session.selection.is_empty() {
            session.selection
        } else if let Some(&hover) = session.hover_candidates.get(session.hover_level) {
            hover
        } else {
            return Err("未选择截图区域".into());
        };
        let (w, h, bgra) = render_export_bgra(gpu, &session.desktop, sel, &session.annotations, session.show_cursor)?;
        let png = wic::encode_png(&gpu.wic_factory, w, h, &bgra)?;
        self.history.record_selection(sel);
        self.history.push_png(w, h, png.clone(), sel);
        Ok((w, h, bgra, png, sel))
    }

    pub(super) fn action_copy_capture(&mut self) {
        match self.export_current_capture() {
            Ok((w, h, bgra, png, _)) => {
                if let Err(e) = copy_image_to_clipboard(w, h, &bgra, &png) {
                    self.tray.show_balloon("复制失败", &e);
                } else if self.config.auto_save {
                    let _ = self.auto_save_bytes(w, h, &bgra, &png);
                }
                self.close_capture();
            }
            Err(e) => self.tray.show_balloon("导出失败", &e),
        }
    }

    fn auto_save_bytes(&self, w: u32, h: u32, bgra: &[u8], png: &[u8]) -> Result<(), String> {
        let gpu = self.gpu.as_ref().ok_or_else(|| "GPU 未初始化".to_string())?;
        let _ = fs::create_dir_all(&self.config.save_dir);
        let path = self.config.save_dir.join(self.config.format_filename());
        let data = match self.config.image_format {
            ImageFormat::Png => png.to_vec(),
            ImageFormat::Jpeg => wic::encode_jpeg(&gpu.wic_factory, w, h, bgra, self.config.jpeg_quality)?,
        };
        fs::write(&path, data).map_err(|e| format!("写入文件失败: {e}"))
    }

    pub(super) fn action_save_capture(&mut self) {
        let owner = self
            .capture
            .as_ref()
            .and_then(|s| s.overlays.first())
            .and_then(|ov| window_hwnd(&ov.window))
            .unwrap_or_default();

        let (w, h, bgra, png, _) = match self.export_current_capture() {
            Ok(v) => v,
            Err(e) => {
                self.tray.show_balloon("导出失败", &e);
                return;
            }
        };
        let default_name = self.config.format_filename();
        if let Some((path, fmt)) = wic::pick_save_file(owner, &self.config.save_dir, &default_name, self.config.image_format) {
            let gpu = self.gpu.as_ref().unwrap();
            let bytes = match fmt {
                ImageFormat::Png => Ok(png),
                ImageFormat::Jpeg => wic::encode_jpeg(&gpu.wic_factory, w, h, &bgra, self.config.jpeg_quality),
            };
            match bytes.and_then(|b| fs::write(&path, b).map_err(|e| format!("{e}"))) {
                Ok(()) => self.close_capture(),
                Err(e) => self.tray.show_balloon("保存失败", &e),
            }
        }
    }

    fn action_pin_capture(&mut self, event_loop: &ActiveEventLoop) {
        match self.export_current_capture() {
            Ok((w, h, bgra, png, sel)) => {
                self.close_capture();
                if self.ensure_gpu().is_ok() {
                    let gpu = self.gpu.as_ref().unwrap();
                    match PinWindow::create(event_loop, gpu, w, h, &bgra, png, (sel.left, sel.top)) {
                        Ok(pin) => self.add_pin_window(pin),
                        Err(e) => self.tray.show_balloon("创建贴图失败", &e),
                    }
                }
            }
            Err(e) => self.tray.show_balloon("贴图失败", &e),
        }
    }

    fn action_ocr_capture(&mut self) {
        let (Some(gpu), Some(session)) = (self.gpu.as_ref(), self.capture.as_mut()) else {
            return;
        };
        if session.ocr_overlay.is_some() {
            session.ocr_overlay = None;
            recompute_session_toolbar(session);
            sync_capture_cursor(session, None);
            self.request_capture_redraw();
            return;
        }
        session.annotations.commit_active_text();
        session.annotations.commit_active_polyline(false);
        session.annotations.draft = None;
        if session.selection.is_empty() {
            return;
        }
        let sel = session.selection;
        let Ok((w, h, bgra)) = render_export_bgra(gpu, &session.desktop, sel, &session.annotations, session.show_cursor) else {
            return;
        };
        let (gen_id, origin) = (session.gen_id, (sel.left, sel.top));
        session.annotations.active_tool = ToolKind::None;
        session.ocr_overlay = Some(OcrOverlayState {
            origin,
            words: Vec::new(),
            selected: Vec::new(),
            anchor_word: None,
            banner_text: "正在离线识别图中文字...".into(),
            loading: true,
        });
        recompute_session_toolbar(session);
        sync_capture_cursor(session, None);
        self.request_capture_redraw();

        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let result = ocr::recognize_words_offline(w, h, &bgra);
            let _ = proxy.send_event(AppEvent::OcrOverlayReady { capture_gen: gen_id, origin, result });
        });
    }

    pub(super) fn sync_step_cursor_if_needed(&mut self) {
        let (Some(gpu), Some(session)) = (self.gpu.as_ref(), self.capture.as_mut()) else {
            return;
        };
        if session.annotations.active_tool != ToolKind::StepNumber {
            return;
        }
        let key = StepCursorKey::from_store(&session.annotations);
        if session.step_cursor_cache.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let Ok((size, hotspot, pbgra)) = render_step_cursor_bgra(
            gpu,
            session.annotations.next_step_number,
            session.annotations.current_color(),
            session.annotations.current_stroke_width() * 0.5,
            session.annotations.step_style,
            session.annotations.step_kind,
        ) else {
            return;
        };
        let Some(cursor) = create_argb_cursor(size, size, hotspot, hotspot, &pbgra) else {
            return;
        };
        let prev = session.step_cursor_cache.replace(StepCursorCache { key, cursor });
        if let Some(old_icon) = prev.as_ref().map(|c| c.cursor.icon()) {
            for ov in &mut session.overlays {
                if ov.current_cursor == old_icon {
                    ov.current_cursor = CursorIcon::Default;
                    ov.window.set_cursor(CursorIcon::Default);
                }
            }
        }
        sync_capture_cursor(session, None);
        drop(prev);
    }

    pub(super) fn render_all_capture_overlays(&mut self) {
        self.render_capture_overlay(None);
    }

    pub(super) fn render_capture_overlay(&mut self, target_wid: Option<WindowId>) {
        if let (Some(gpu), Some(session)) = (self.gpu.as_ref(), self.capture.as_mut()) {
            for item in &mut session.annotations.items {
                if let Annotation::Text { text, font_size, measured_size, .. } = item
                    && measured_size.is_none()
                {
                    *measured_size = measure_text_size(gpu, text, *font_size);
                }
            }
        }
        let mut device_lost = false;
        if let (Some(gpu), Some(session)) = (self.gpu.as_ref(), self.capture.as_ref()) {
            let hover_rect = session.hover_candidates.get(session.hover_level).copied();
            let magnifier_pos = if session.annotations.active_tool == ToolKind::None
                && session.annotations.active_text.is_none()
                && session.ocr_overlay.is_none()
                && session.toolbar_drag.is_none()
            {
                if let Some(ref drag) = session.drag {
                    Some(drag.magnifier_focus(session.selection))
                } else if !session.toolbar.contains(session.cursor_pos.0, session.cursor_pos.1) {
                    Some(session.cursor_pos)
                } else {
                    None
                }
            } else {
                None
            };

            let hovered_annotation = hovered_annotation_index(session);
            let cursor_hint = (!self.config.hide_cursor_hints)
                .then(|| {
                    session
                        .annotations
                        .draft
                        .as_ref()
                        .and_then(|d| draft_cursor_hint(d, session.shape_draw_mode))
                        .or_else(|| is_object_eraser_hover(session).then_some("点击擦除"))
                        .map(|text| (session.cursor_pos.0, session.cursor_pos.1, text))
                })
                .flatten();
            for ov in &session.overlays {
                if let Some(wid) = target_wid
                    && ov.window.id() != wid
                {
                    continue;
                }
                let cursor_bitmap = session
                    .show_cursor
                    .then(|| ov.cursor_bitmap.as_ref().zip(session.desktop.cursor.as_ref().map(|c| c.rect)))
                    .flatten();
                let params = EditorRenderParams {
                    monitor_rect: ov.monitor_rect,
                    bg_bitmap: &ov.bg_bitmap,
                    mosaic_bitmap: ov.mosaic_bitmap.as_ref(),
                    cursor_bitmap,
                    desktop: &session.desktop,
                    selection: session.selection,
                    hover_rect,
                    annotations: &session.annotations,
                    hovered_annotation,
                    toolbar: &session.toolbar,
                    hovered_toolbar_btn: session.hovered_toolbar_btn,
                    ocr_overlay: session.ocr_overlay.as_ref(),
                    cursor_hint,
                    brush_cursor: is_circle_brush_hover(session).then(|| {
                        (session.cursor_pos.0, session.cursor_pos.1, session.annotations.current_stroke_width() * 0.5)
                    }),
                    magnifier_pos,
                    magnifier_rgb_mode: session.magnifier_rgb_mode,
                    magnifier_coords_only: session.drag.is_some() || session.annotations.editing_selected.is_some(),
                    scale_factor: ov.window.scale_factor(),
                    show_handles: !session.lock_selection && session.annotations.active_tool == ToolKind::None,
                };
                if let Err(e) = render_editor_frame(gpu, &ov.surface.d2d_ctx, &params).and_then(|_| ov.surface.present(0))
                    && is_device_lost(&e)
                {
                    device_lost = true;
                }
            }
        }
        if device_lost {
            self.handle_device_lost();
        }
    }

    pub(super) fn request_capture_redraw(&self) {
        if let Some(ref session) = self.capture {
            for ov in &session.overlays {
                ov.window.request_redraw();
            }
        }
    }

    pub(super) fn apply_toolbar_action(&mut self, event_loop: &ActiveEventLoop, action: ToolbarAction) {
        match action {
            ToolbarAction::Ocr => return self.action_ocr_capture(),
            ToolbarAction::Pin => return self.action_pin_capture(event_loop),
            ToolbarAction::Save => return self.action_save_capture(),
            ToolbarAction::Cancel => return self.close_capture(),
            ToolbarAction::Copy => return self.action_copy_capture(),
            _ => {}
        }
        if let Some(ref mut session) = self.capture {
            match action {
                ToolbarAction::Tool(kind) => {
                    session.annotations.commit_active_text();
                    session.annotations.commit_active_polyline(false);
                    session.annotations.draft = None;
                    session.annotations.select_tool(kind);
                    recompute_session_toolbar(session);
                    sync_capture_cursor(session, None);
                }
                ToolbarAction::Undo => {
                    session.annotations.commit_active_text();
                    session.annotations.undo();
                    sync_capture_cursor(session, None);
                }
                ToolbarAction::Redo => {
                    session.annotations.commit_active_text();
                    session.annotations.redo();
                    sync_capture_cursor(session, None);
                }
                ToolbarAction::ToggleCursor => {
                    session.show_cursor = !session.show_cursor;
                    recompute_session_toolbar(session);
                }
                ToolbarAction::SelectSize(idx) => {
                    session.annotations.set_preset_size(idx);
                    recompute_session_toolbar(session);
                }
                ToolbarAction::SelectColor(idx) => {
                    session.annotations.set_preset_color(idx);
                    let col = session.annotations.current_color();
                    session.annotations.recolor_selected(col);
                    recompute_session_toolbar(session);
                }
                ToolbarAction::SelectCustomColor => {
                    session.annotations.select_custom_color();
                    let col = session.annotations.current_color();
                    session.annotations.recolor_selected(col);
                    recompute_session_toolbar(session);
                }
                ToolbarAction::ToggleColorPicker => {
                    session.annotations.color_picker_open = !session.annotations.color_picker_open;
                    recompute_session_toolbar(session);
                }
                ToolbarAction::ToggleMosaicBlur => {
                    session.annotations.mosaic_blur = !session.annotations.mosaic_blur;
                    recompute_session_toolbar(session);
                }
                ToolbarAction::SetEraserObjectMode(obj_mode) => {
                    session.annotations.eraser_object_mode = obj_mode;
                    recompute_session_toolbar(session);
                    sync_capture_cursor(session, None);
                }
                ToolbarAction::SelectStepStyle(style) => {
                    session.annotations.set_step_style(style);
                    recompute_session_toolbar(session);
                }
                ToolbarAction::SelectStepKind(kind) => {
                    session.annotations.set_step_kind(kind);
                    recompute_session_toolbar(session);
                }
                ToolbarAction::ResetStepNumber => {
                    session.annotations.reset_step_number();
                    recompute_session_toolbar(session);
                }
                _ => {}
            }
        }
        self.sync_step_cursor_if_needed();
        self.request_capture_redraw();
    }
}

pub(super) fn recompute_session_toolbar(session: &mut CaptureSession) {
    if session.selection.is_empty() || session.drag.is_some() {
        session.toolbar = ToolbarLayout::default();
        session.hovered_toolbar_btn = None;
        return;
    }
    let (anchor_x, anchor_y) = (session.selection.right - 1, session.selection.bottom - 1);
    let (mon_rect, scale) = session
        .overlays
        .iter()
        .find(|ov| ov.monitor_rect.contains(anchor_x, anchor_y))
        .or_else(|| session.overlays.first())
        .map(|ov| (ov.monitor_rect, ov.window.scale_factor()))
        .unwrap_or((session.desktop.virtual_bounds, 1.0));

    session.toolbar = compute_toolbar_layout(
        session.selection,
        mon_rect,
        scale,
        &session.annotations,
        session.show_cursor,
        session.ocr_overlay.is_some(),
        session.shape_draw_mode,
    );
}

pub(super) fn collect_snap_targets(top_windows: &[TopWindowInfo], uia_elements: &[UiElementRect]) -> Vec<PhysRect> {
    top_windows.iter().map(|w| w.rect).chain(uia_elements.iter().map(|e| e.rect)).collect()
}

fn force_foreground_window(hwnd: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() { GetWindowThreadProcessId(fg, None) } else { 0 };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(fg_tid, cur_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = AttachThreadInput(fg_tid, cur_tid, false);
        }
    }
}
