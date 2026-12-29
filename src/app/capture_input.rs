use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
use crate::sys::window::{
    ActiveEventLoop, CursorIcon, ElementState, ImeEvent, KeyEvent, ModifiersState, MouseButton,
    WindowEvent, WindowId,
};

use crate::capture::PhysRect;
use crate::capture::detect::query_hover_candidates;
use crate::config::ShapeDrawMode;
use crate::editor::annotation::{
    ActiveTextEdit, Annotation, AnnotationEditMode, SelectedAnnotationEdit, ToolKind, snap_angle_45,
};
use crate::editor::renderer::OcrOverlayState;
use crate::editor::selection::{DragKind, DragSession, HitZone, hit_test_selection};
use crate::editor::toolbar::ToolbarLayout;
use crate::io::clipboard::copy_text_to_clipboard;
use crate::io::ocr;
use crate::pin::window::window_hwnd;

use super::SniptakApp;
use super::capture::{
    CaptureCursor, CaptureOverlayWindow, CaptureSession, ToolbarDragKind, collect_snap_targets,
    recompute_session_toolbar,
};

impl SniptakApp {
    pub(super) fn handle_capture_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        wid: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested => self.render_capture_overlay(Some(wid)),
            WindowEvent::Resized(new_size) => {
                if let Some(ref mut session) = self.capture
                    && let Some(ov) = session.overlay_mut(wid)
                {
                    let _ = ov.surface.resize(new_size.width, new_size.height);
                    ov.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                let prev_shift = self.modifiers.shift_key();
                self.modifiers = m;
                let shift_now = is_shift_pressed(self.modifiers);
                if let Some(ref mut session) = self.capture {
                    if shift_now
                        && !prev_shift
                        && session.drag.is_none()
                        && session.annotations.draft.is_none()
                        && session.annotations.editing_selected.is_none()
                        && session.annotations.active_text.is_none()
                        && session.ocr_overlay.is_none()
                    {
                        session.magnifier_rgb_mode = !session.magnifier_rgb_mode;
                    }
                    if let Some(ref drag) = session.drag {
                        let snaps = collect_snap_targets(&session.top_windows, &session.uia_elements);
                        session.selection = drag.recompute(shift_now, self.modifiers.alt_key(), self.modifiers.control_key(), session.desktop.virtual_bounds, &snaps);
                        recompute_session_toolbar(session);
                    } else if let Some(ref edit) = session.annotations.editing_selected
                        && let AnnotationEditMode::DragHandle { handle_idx } = edit.mode
                        && (shift_now || prev_shift)
                    {
                        if shift_now {
                            let idx = edit.index;
                            let pt = (session.cursor_pos.0 as f32, session.cursor_pos.1 as f32);
                            if let Some(item) = session.annotations.items.get_mut(idx) {
                                item.set_control_point(handle_idx, pt, true);
                            }
                        }
                        sync_cursor_to_edited_handle(session);
                    } else if let Some(ref mut draft) = session.annotations.draft {
                        if shift_now {
                            update_draft_annotation(draft, (session.cursor_pos.0 as f32, session.cursor_pos.1 as f32), true);
                        }
                        if shift_now || prev_shift {
                            sync_cursor_to_draft_endpoint(session);
                        }
                    }
                }
                self.request_capture_redraw();
            }
            WindowEvent::CursorMoved { x, y } => self.handle_capture_cursor_move(wid, x, y),
            WindowEvent::MouseWheel { delta_lines } => {
                if let Some(ref mut session) = self.capture
                    && session.selection.is_empty()
                    && !session.hover_candidates.is_empty()
                {
                    if delta_lines > 0.0 {
                        session.hover_level = (session.hover_level + 1).min(session.hover_candidates.len() - 1);
                    } else if delta_lines < 0.0 {
                        session.hover_level = session.hover_level.saturating_sub(1);
                    }
                    self.request_capture_redraw();
                }
            }
            WindowEvent::MouseInput { state, button } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => self.handle_capture_left_down(event_loop, wid),
                (MouseButton::Left, ElementState::Released) => self.handle_capture_left_up(),
                (MouseButton::Right, ElementState::Pressed) => self.handle_capture_right_click(),
                _ => {}
            },
            WindowEvent::KeyboardInput(event) => self.handle_capture_key(wid, event),
            WindowEvent::CharInput(ch) => {
                if let Some(ref mut session) = self.capture
                    && let Some(ref mut edit) = session.annotations.active_text
                {
                    edit.committed.push(ch);
                    self.request_capture_redraw();
                }
            }
            WindowEvent::Ime(ime) => {
                if let Some(ref mut session) = self.capture
                    && let Some(ref mut edit) = session.annotations.active_text
                {
                    match ime {
                        ImeEvent::Preedit(text) => edit.preedit = text,
                        ImeEvent::Commit(text) => {
                            edit.preedit.clear();
                            edit.committed.push_str(&text);
                        }
                    }
                    self.request_capture_redraw();
                }
            }
            _ => {}
        }
    }

    fn handle_capture_cursor_move(&mut self, wid: WindowId, x: f64, y: f64) {
        let mut need_redraw = false;
        let mut uia_req: Option<(u64, isize, PhysRect, i32, i32)> = None;

        if let Some(ref mut session) = self.capture
            && let Some(mon_rect) = session.overlay(wid).map(|ov| ov.monitor_rect)
        {
            let vx = mon_rect.left + x.round() as i32;
            let vy = mon_rect.top + y.round() as i32;
            let was_brush = is_circle_brush_hover(session);
            session.cursor_pos = (vx, vy);
            if was_brush || is_circle_brush_hover(session) {
                need_redraw = true;
            }

            if let Some(tdrag) = session.toolbar_drag {
                apply_toolbar_drag(session, tdrag, vx, vy);
                need_redraw = true;
            } else if let Some(ref mut ocr) = session.ocr_overlay
                && let Some(anchor) = ocr.anchor_word
            {
                if let Some(focus) = nearest_ocr_word_index(ocr, vx as f32, vy as f32) {
                    let (lo, hi) = (anchor.min(focus), anchor.max(focus));
                    for (i, slot) in ocr.selected.iter_mut().enumerate() {
                        *slot = i >= lo && i <= hi;
                    }
                    update_ocr_selection_banner(ocr);
                }
                need_redraw = true;
            } else if let Some(ref mut drag) = session.drag {
                drag.update_mouse(vx, vy);
                let snaps = collect_snap_targets(&session.top_windows, &session.uia_elements);
                session.selection = drag.recompute(self.modifiers.shift_key(), self.modifiers.alt_key(), self.modifiers.control_key(), session.desktop.virtual_bounds, &snaps);
                recompute_session_toolbar(session);
                need_redraw = true;
            } else if let Some(ref mut edit) = session.annotations.editing_selected {
                let pt = (vx as f32, vy as f32);
                match edit.mode {
                    AnnotationEditMode::Move { ref mut last_pt } => {
                        let (dx, dy) = (pt.0 - last_pt.0, pt.1 - last_pt.1);
                        *last_pt = pt;
                        if let Some(item) = session.annotations.items.get_mut(edit.index) {
                            item.translate(dx, dy);
                        }
                        sync_capture_cursor(session, Some(wid));
                    }
                    AnnotationEditMode::DragHandle { handle_idx } => {
                        let shift = is_shift_pressed(self.modifiers);
                        if let Some(item) = session.annotations.items.get_mut(edit.index) {
                            item.set_control_point(handle_idx, pt, shift);
                        }
                    }
                }
                need_redraw = true;
            } else if let Some(ref mut draft) = session.annotations.draft {
                update_draft_annotation(draft, (vx as f32, vy as f32), is_shift_pressed(self.modifiers));
                sync_capture_cursor(session, Some(wid));
                need_redraw = true;
            } else if session.selection.is_empty() {
                if let Some(top) = session.top_windows.iter().find(|w| w.rect.contains(vx, vy)) {
                    uia_req = Some((session.gen_id, top.hwnd_raw, top.rect, vx, vy));
                }
                let candidates = query_hover_candidates(vx, vy, &session.top_windows, &session.uia_elements, mon_rect);
                if candidates != session.hover_candidates {
                    session.hover_candidates = candidates;
                    session.hover_level = 0;
                }
                sync_capture_cursor(session, Some(wid));
                need_redraw = true;
            } else {
                let next_hover = session.toolbar.hit_test_index(vx, vy);
                if next_hover != session.hovered_toolbar_btn {
                    session.hovered_toolbar_btn = next_hover;
                    need_redraw = true;
                }
                if (session.annotations.active_tool == ToolKind::None
                    || is_object_eraser_active(session))
                    && session.annotations.active_text.is_none()
                    && session.ocr_overlay.is_none()
                {
                    need_redraw = true;
                }
                sync_capture_cursor(session, Some(wid));
            }
        }

        if let Some((gen_id, hwnd_raw, rect, vx, vy)) = uia_req {
            self.uia_worker.request_at_point(gen_id, hwnd_raw, rect, vx, vy);
        }
        if need_redraw {
            self.sync_step_cursor_if_needed();
            self.request_capture_redraw();
        }
    }

    fn handle_capture_left_down(&mut self, event_loop: &ActiveEventLoop, wid: WindowId) {
        let mut toolbar_action = None;
        let mut double_clicked = false;

        if let Some(ref mut session) = self.capture {
            let (vx, vy) = session.cursor_pos;
            let shift = is_shift_pressed(self.modifiers);

            if session.toolbar.size_slider.is_some_and(|r| r.contains(vx, vy)) {
                session.toolbar_drag = Some(ToolbarDragKind::SizeSlider);
                apply_toolbar_drag(session, ToolbarDragKind::SizeSlider, vx, vy);
            } else if session.toolbar.color_picker.as_ref().is_some_and(|cp| cp.sv_rect.contains(vx, vy)) {
                session.toolbar_drag = Some(ToolbarDragKind::ColorSv);
                apply_toolbar_drag(session, ToolbarDragKind::ColorSv, vx, vy);
            } else if session.toolbar.color_picker.as_ref().is_some_and(|cp| cp.hue_rect.contains(vx, vy)) {
                session.toolbar_drag = Some(ToolbarDragKind::ColorHue);
                apply_toolbar_drag(session, ToolbarDragKind::ColorHue, vx, vy);
            } else if let Some(act) = session.toolbar.hit_test(vx, vy) {
                toolbar_action = Some(act);
            } else if !session.toolbar.contains(vx, vy) {
                if session.annotations.color_picker_open {
                    session.annotations.color_picker_open = false;
                    recompute_session_toolbar(session);
                }
                if session.annotations.active_text.is_some() {
                    session.annotations.commit_active_text();
                    disable_ime_on_overlays(session);
                    sync_capture_cursor(session, Some(wid));
                }

                let now = Instant::now();
                let is_dbl = session.last_click_time.is_some_and(|t| {
                    now.duration_since(t) <= Duration::from_millis(320)
                        && (vx - session.last_click_pos.0).abs() <= 5
                        && (vy - session.last_click_pos.1).abs() <= 5
                });
                session.last_click_time = Some(now);
                session.last_click_pos = (vx, vy);

                if let Some(ref mut ocr) = session.ocr_overlay {
                    if !ocr.loading && session.selection.contains(vx, vy) {
                        let pt = (vx as f32, vy as f32);
                        if is_dbl {
                            if let Some(idx) = nearest_ocr_word_index(ocr, pt.0, pt.1) {
                                let hit_line = ocr.words[idx].line_idx;
                                for (i, w) in ocr.words.iter().enumerate() {
                                    ocr.selected[i] = w.line_idx == hit_line;
                                }
                                ocr.anchor_word = None;
                                update_ocr_selection_banner(ocr);
                            }
                        } else if let Some(anchor) = nearest_ocr_word_index(ocr, pt.0, pt.1) {
                            ocr.anchor_word = Some(anchor);
                            for (i, slot) in ocr.selected.iter_mut().enumerate() {
                                *slot = i == anchor;
                            }
                            update_ocr_selection_banner(ocr);
                        }
                    }
                } else if is_dbl
                    && !session.selection.is_empty()
                    && session.selection.contains(vx, vy)
                    && session.annotations.active_tool == ToolKind::None
                    && hit_test_selected_handle(session, vx as f32, vy as f32).is_none()
                    && session.annotations.hit_test_topmost(vx as f32, vy as f32).is_none()
                {
                    double_clicked = true;
                } else if session.selection.is_empty() {
                    session.drag = Some(DragSession::begin_create(vx, vy));
                    capture_mouse_on_overlay(session, wid);
                } else {
                    let zone = hit_test_selection(session.selection, vx, vy);
                    let tool = session.annotations.active_tool;

                    if tool == ToolKind::None
                        && let Some((sel_idx, handle_idx)) = hit_test_selected_handle(session, vx as f32, vy as f32)
                    {
                        let old = session.annotations.items[sel_idx].clone();
                        session.annotations.editing_selected = Some(SelectedAnnotationEdit {
                            index: sel_idx,
                            original: old,
                            mode: AnnotationEditMode::DragHandle { handle_idx },
                        });
                        capture_mouse_on_overlay(session, wid);
                    } else if !session.lock_selection && zone.is_handle() {
                        session.drag = Some(DragSession::begin_edit(DragKind::Resize(zone), session.selection, vx, vy));
                        recompute_session_toolbar(session);
                        capture_mouse_on_overlay(session, wid);
                    } else if tool == ToolKind::None {
                        if let Some(hit_idx) = session.annotations.hit_test_topmost(vx as f32, vy as f32) {
                            if is_dbl
                                && session.annotations.selected_index == Some(hit_idx)
                                && let Some(Annotation::Text { pos, text, color, font_size, .. }) =
                                    session.annotations.items.get(hit_idx).cloned()
                            {
                                session.annotations.selected_index = None;
                                session.last_click_time = None;
                                begin_text_edit(
                                    session,
                                    wid,
                                    ActiveTextEdit {
                                        pos,
                                        committed: text,
                                        preedit: String::new(),
                                        color,
                                        font_size,
                                        editing_index: Some(hit_idx),
                                    },
                                );
                                recompute_session_toolbar(session);
                            } else {
                                session.annotations.selected_index = Some(hit_idx);
                                let old = session.annotations.items[hit_idx].clone();
                                session.annotations.editing_selected = Some(SelectedAnnotationEdit {
                                    index: hit_idx,
                                    original: old,
                                    mode: AnnotationEditMode::Move { last_pt: (vx as f32, vy as f32) },
                                });
                                recompute_session_toolbar(session);
                                capture_mouse_on_overlay(session, wid);
                                sync_capture_cursor(session, Some(wid));
                            }
                        } else if zone == HitZone::Interior {
                            session.annotations.selected_index = None;
                            recompute_session_toolbar(session);
                            if !session.lock_selection {
                                session.drag = Some(DragSession::begin_edit(DragKind::MoveInterior, session.selection, vx, vy));
                                if let Some(ov) = session.overlay_mut(wid) {
                                    apply_overlay_cursor(ov, CursorIcon::Move);
                                }
                                capture_mouse_on_overlay(session, wid);
                            }
                        }
                    } else if session.selection.contains(vx, vy) {
                        handle_tool_left_click(session, wid, tool, (vx as f32, vy as f32), shift);
                    }
                }
            }
        }

        if double_clicked {
            self.action_copy_capture();
        } else if let Some(act) = toolbar_action {
            self.apply_toolbar_action(event_loop, act);
        } else {
            self.sync_step_cursor_if_needed();
            self.request_capture_redraw();
        }
    }

    fn handle_capture_left_up(&mut self) {
        if let Some(ref mut session) = self.capture {
            if session.toolbar_drag.take().is_some() {
                recompute_session_toolbar(session);
            }
            if let Some(ref mut ocr) = session.ocr_overlay
                && ocr.anchor_word.take().is_some()
            {
                update_ocr_selection_banner(ocr);
            }
            if let Some(drag) = session.drag.take() {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if drag.kind == DragKind::CreateNew
                    && session.selection.width() < 4
                    && session.selection.height() < 4
                    && let Some(&hover) = session.hover_candidates.get(session.hover_level)
                {
                    session.selection = hover;
                }
                recompute_session_toolbar(session);
                sync_capture_cursor(session, None);
            }
            if let Some(edit) = session.annotations.editing_selected.take() {
                unsafe {
                    let _ = ReleaseCapture();
                }
                session.annotations.commit_replace(edit.index, edit.original);
                sync_capture_cursor(session, None);
            }
            if !session.annotations.draft.as_ref().is_some_and(|d| is_click_to_place_draft(d, session.shape_draw_mode))
                && let Some(draft) = session.annotations.draft.take()
            {
                if is_shape_draft(&draft) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if is_valid_shape_draft(&draft) {
                        session.annotations.push_add(draft);
                    }
                } else {
                    session.annotations.push_add(draft);
                }
            }
        }
        self.request_capture_redraw();
    }

    fn handle_capture_right_click(&mut self) {
        let mut close_now = false;
        if let Some(ref mut session) = self.capture {
            if session.ocr_overlay.is_some() {
                session.ocr_overlay = None;
                recompute_session_toolbar(session);
            } else if session.annotations.active_text.is_some() {
                session.annotations.active_text = None;
                disable_ime_on_overlays(session);
            } else if matches!(session.annotations.draft, Some(Annotation::Polyline { .. })) {
                session.annotations.commit_active_polyline(false);
            } else if let Some(draft) = session.annotations.draft.take() {
                if is_shape_draft(&draft) && session.shape_draw_mode == ShapeDrawMode::Drag {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
            } else if session.annotations.active_tool != ToolKind::None {
                session.annotations.active_tool = ToolKind::None;
                recompute_session_toolbar(session);
            } else if let Some(edit) = session.annotations.editing_selected.take() {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(slot) = session.annotations.items.get_mut(edit.index) {
                    *slot = edit.original;
                }
            } else if session.annotations.selected_index.is_some() {
                session.annotations.selected_index = None;
                recompute_session_toolbar(session);
            } else if !session.lock_selection && !session.selection.is_empty() {
                session.selection = PhysRect::default();
                session.toolbar = ToolbarLayout::default();
            } else {
                close_now = true;
            }
            if !close_now {
                sync_capture_cursor(session, None);
            }
        }
        if close_now {
            self.close_capture();
        } else {
            self.request_capture_redraw();
        }
    }

    fn handle_capture_key(&mut self, wid: WindowId, event: KeyEvent) {
        let vk = event.vk;

        if matches!(vk, 0x10 | 0xA0 | 0xA1) {
            if let Some(ref mut session) = self.capture {
                let shift_now = event.state == ElementState::Pressed;
                if let Some(ref edit) = session.annotations.editing_selected
                    && let AnnotationEditMode::DragHandle { handle_idx } = edit.mode
                {
                    if shift_now {
                        let idx = edit.index;
                        let pt = (session.cursor_pos.0 as f32, session.cursor_pos.1 as f32);
                        if let Some(item) = session.annotations.items.get_mut(idx) {
                            item.set_control_point(handle_idx, pt, true);
                        }
                    }
                    sync_cursor_to_edited_handle(session);
                    self.request_capture_redraw();
                } else if session.annotations.draft.is_some() {
                    if shift_now
                        && let Some(ref mut draft) = session.annotations.draft
                    {
                        update_draft_annotation(draft, (session.cursor_pos.0 as f32, session.cursor_pos.1 as f32), true);
                    }
                    sync_cursor_to_draft_endpoint(session);
                    self.request_capture_redraw();
                }
            }
            return;
        }

        if vk == 0x20
            && !event.repeat
            && let Some(ref mut session) = self.capture
            && let Some(ref mut drag) = session.drag
        {
            drag.set_space_pan(event.state == ElementState::Pressed);
            let snaps = collect_snap_targets(&session.top_windows, &session.uia_elements);
            session.selection = drag.recompute(self.modifiers.shift_key(), self.modifiers.alt_key(), self.modifiers.control_key(), session.desktop.virtual_bounds, &snaps);
            recompute_session_toolbar(session);
            self.request_capture_redraw();
            return;
        }

        let dir_idx = resolve_nudge_dir(vk, &self.config, self.modifiers.control_key());
        if event.state != ElementState::Pressed {
            if let (Some(idx), Some(session)) = (dir_idx, self.capture.as_mut()) {
                session.held_nudge_dirs[idx] = false;
            }
            return;
        }

        if let Some(ref mut session) = self.capture
            && let Some(ref mut edit) = session.annotations.active_text
        {
            match vk {
                0x1B => {
                    session.annotations.commit_active_text();
                    disable_ime_on_overlays(session);
                    sync_capture_cursor(session, Some(wid));
                }
                0x08 if edit.preedit.is_empty() => {
                    edit.committed.pop();
                }
                0x0D if self.modifiers.shift_key() => edit.committed.push('\n'),
                0x0D => {
                    session.annotations.commit_active_text();
                    disable_ime_on_overlays(session);
                    sync_capture_cursor(session, Some(wid));
                }
                _ => return,
            }
            self.request_capture_redraw();
            return;
        }

        if let Some(ref mut session) = self.capture
            && let Some(ref mut ocr) = session.ocr_overlay
        {
            match vk {
                0x1B => {
                    session.ocr_overlay = None;
                    recompute_session_toolbar(session);
                    sync_capture_cursor(session, None);
                    self.request_capture_redraw();
                    return;
                }
                0x41 if self.modifiers.control_key() => {
                    ocr.selected.fill(true);
                    update_ocr_selection_banner(ocr);
                    self.request_capture_redraw();
                    return;
                }
                0x43 if self.modifiers.control_key() => {
                    let any_selected = ocr.selected.iter().any(|&v| v);
                    let text = ocr::join_ocr_words(&ocr.words, any_selected.then_some(ocr.selected.as_slice()));
                    if !text.trim().is_empty() {
                        let _ = copy_text_to_clipboard(&text);
                        ocr.banner_text = if any_selected {
                            "已复制选中文字！（可继续划选，Esc 退出 OCR）".into()
                        } else {
                            "已复制全部识别文字！（可继续划选，Esc 退出 OCR）".into()
                        };
                    }
                    self.request_capture_redraw();
                    return;
                }
                _ => {}
            }
        }

        if let Some(idx) = dir_idx {
            if let Some(ref mut session) = self.capture {
                session.held_nudge_dirs[idx] = true;
                let dx = i32::from(session.held_nudge_dirs[1]) - i32::from(session.held_nudge_dirs[0]);
                let dy = i32::from(session.held_nudge_dirs[3]) - i32::from(session.held_nudge_dirs[2]);
                if dx == 0 && dy == 0 {
                    return;
                }
                let step = if session.drag.is_none() && self.modifiers.control_key() { 10 } else { 1 };
                let vb = session.desktop.virtual_bounds;
                let nx = (session.cursor_pos.0 + dx * step).clamp(vb.left, vb.right - 1);
                let ny = (session.cursor_pos.1 + dy * step).clamp(vb.top, vb.bottom - 1);
                session.cursor_pos = (nx, ny);
                if session.drag.is_none() && session.annotations.editing_selected.is_none() {
                    sync_capture_cursor(session, None);
                }
                unsafe {
                    let _ = SetCursorPos(nx, ny);
                }

                if let Some(ref mut drag) = session.drag {
                    drag.update_mouse(nx, ny);
                    let snaps = collect_snap_targets(&session.top_windows, &session.uia_elements);
                    session.selection = drag.recompute(self.modifiers.shift_key(), self.modifiers.alt_key(), self.modifiers.control_key(), vb, &snaps);
                    recompute_session_toolbar(session);
                } else if let Some(ref mut edit) = session.annotations.editing_selected {
                    let pt = (nx as f32, ny as f32);
                    match edit.mode {
                        AnnotationEditMode::Move { ref mut last_pt } => {
                            let (mdx, mdy) = (pt.0 - last_pt.0, pt.1 - last_pt.1);
                            *last_pt = pt;
                            if let Some(item) = session.annotations.items.get_mut(edit.index) {
                                item.translate(mdx, mdy);
                            }
                        }
                        AnnotationEditMode::DragHandle { handle_idx } => {
                            let shift = is_shift_pressed(self.modifiers);
                            if let Some(item) = session.annotations.items.get_mut(edit.index) {
                                item.set_control_point(handle_idx, pt, shift);
                            }
                        }
                    }
                } else if let Some(ref mut draft) = session.annotations.draft {
                    update_draft_annotation(draft, (nx as f32, ny as f32), is_shift_pressed(self.modifiers));
                } else if session.selection.is_empty()
                    && let Some(ov) = session.overlays.iter().find(|o| o.monitor_rect.contains(nx, ny))
                {
                    session.hover_candidates = query_hover_candidates(nx, ny, &session.top_windows, &session.uia_elements, ov.monitor_rect);
                    session.hover_level = 0;
                }
            }
            self.request_capture_redraw();
            return;
        }

        match vk {
            0x1B => {
                if let Some(ref mut session) = self.capture
                    && let Some(draft) = session.annotations.draft.take()
                {
                    if is_shape_draft(&draft) && session.shape_draw_mode == ShapeDrawMode::Drag {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    }
                    self.request_capture_redraw();
                    return;
                }
                self.close_capture();
            }
            0x0D => {
                if let Some(ref mut session) = self.capture
                    && matches!(session.annotations.draft, Some(Annotation::Polyline { .. }))
                {
                    session.annotations.commit_active_polyline(true);
                    self.request_capture_redraw();
                    return;
                }
                self.action_copy_capture();
            }
            0x09 => {
                if let Some(ref mut session) = self.capture
                    && session.selection.is_empty()
                    && !session.hover_candidates.is_empty()
                {
                    session.hover_level = (session.hover_level + 1) % session.hover_candidates.len();
                    self.request_capture_redraw();
                }
            }
            0x43 if self.modifiers.control_key() => self.action_copy_capture(),
            0x43 => {
                if let Some(ref session) = self.capture
                    && session.drag.is_none()
                    && session.annotations.editing_selected.is_none()
                    && session.annotations.draft.is_none()
                    && let Some(px) = session.desktop.sample_pixel(session.cursor_pos.0, session.cursor_pos.1)
                {
                    let s = if session.magnifier_rgb_mode {
                        format!("rgb({}, {}, {})", px[2], px[1], px[0])
                    } else {
                        format!("#{:02X}{:02X}{:02X}", px[2], px[1], px[0])
                    };
                    let _ = copy_text_to_clipboard(&s);
                    self.tray.show_balloon("已复制色号", &s);
                }
            }
            0x53 if self.modifiers.control_key() => self.action_save_capture(),
            0x5A if self.modifiers.control_key() => {
                if let Some(ref mut session) = self.capture
                    && session.annotations.undo()
                {
                    sync_capture_cursor(session, None);
                    self.sync_step_cursor_if_needed();
                    self.request_capture_redraw();
                }
            }
            0x59 if self.modifiers.control_key() => {
                if let Some(ref mut session) = self.capture
                    && session.annotations.redo()
                {
                    sync_capture_cursor(session, None);
                    self.sync_step_cursor_if_needed();
                    self.request_capture_redraw();
                }
            }
            vk if self.config.reset_step_vk != 0
                && vk == self.config.reset_step_vk
                && !self.modifiers.control_key()
                && !self.modifiers.alt_key() =>
            {
                if let Some(ref mut session) = self.capture
                    && session.annotations.active_tool == ToolKind::StepNumber
                {
                    session.annotations.reset_step_number();
                    self.sync_step_cursor_if_needed();
                    self.request_capture_redraw();
                }
            }
            0x2E | 0x08 => {
                if let Some(ref mut session) = self.capture
                    && let Some(idx) = session.annotations.selected_index
                {
                    session.annotations.remove_at(idx);
                    self.request_capture_redraw();
                }
            }
            _ => {}
        }
    }
}

fn handle_tool_left_click(session: &mut CaptureSession, wid: WindowId, tool: ToolKind, pt: (f32, f32), shift: bool) {
    let color = session.annotations.current_color();
    let width = session.annotations.current_stroke_width();
    match tool {
        ToolKind::Eraser => {
            if session.annotations.eraser_object_mode {
                if let Some(idx) = session.annotations.hit_test_topmost(pt.0, pt.1) {
                    session.annotations.remove_at(idx);
                    sync_capture_cursor(session, Some(wid));
                }
            } else {
                session.annotations.draft = Some(Annotation::EraseStroke { points: vec![pt], width });
            }
        }
        ToolKind::StepNumber => {
            let number = session.annotations.next_step_number;
            session.annotations.next_step_number += 1;
            session.annotations.push_add(Annotation::StepNumber {
                center: pt,
                number,
                color,
                radius: width * 0.5,
                style: session.annotations.step_style,
                kind: session.annotations.step_kind,
            });
        }
        ToolKind::Text => {
            begin_text_edit(
                session,
                wid,
                ActiveTextEdit {
                    pos: pt,
                    committed: String::new(),
                    preedit: String::new(),
                    color,
                    font_size: width,
                    editing_index: None,
                },
            );
        }
        ToolKind::Pen | ToolKind::Highlighter => {
            session.annotations.draft = Some(Annotation::Freehand { points: vec![pt], color, width, is_highlighter: tool == ToolKind::Highlighter });
        }
        ToolKind::Mosaic => {
            session.annotations.draft = Some(Annotation::Mosaic { points: vec![pt], radius: width * 0.5, blur: session.annotations.mosaic_blur });
        }
        ToolKind::Polyline => {
            let finish = if let Some(Annotation::Polyline { ref mut points, .. }) = session.annotations.draft
                && points.len() >= 2
            {
                let prev = points[points.len() - 2];
                let next = if shift { snap_angle_45(prev, pt) } else { pt };
                if (next.0 - prev.0).hypot(next.1 - prev.1) <= 5.0 {
                    true
                } else {
                    if let Some(last) = points.last_mut() {
                        *last = next;
                    }
                    points.push(next);
                    false
                }
            } else {
                session.annotations.draft = Some(Annotation::Polyline { points: vec![pt, pt], color, width });
                false
            };
            if finish {
                session.annotations.commit_active_polyline(false);
            }
        }
        ToolKind::Line | ToolKind::Arrow | ToolKind::Rect | ToolKind::Ellipse => {
            if session.shape_draw_mode == ShapeDrawMode::Click {
                let matches_tool = session.annotations.draft.as_ref().is_some_and(|d| {
                    matches!(
                        (tool, d),
                        (ToolKind::Line, Annotation::Line { .. })
                            | (ToolKind::Arrow, Annotation::Arrow { .. })
                            | (ToolKind::Rect, Annotation::Rect { .. })
                            | (ToolKind::Ellipse, Annotation::Ellipse { .. })
                    )
                });
                if matches_tool && let Some(mut draft) = session.annotations.draft.take() {
                    update_draft_annotation(&mut draft, pt, shift);
                    if is_valid_shape_draft(&draft) {
                        session.annotations.push_add(draft);
                    }
                    return;
                }
            }
            session.annotations.draft = Some(match tool {
                ToolKind::Line => Annotation::Line { start: pt, end: pt, color, width },
                ToolKind::Arrow => Annotation::Arrow { start: pt, end: pt, color, width },
                ToolKind::Rect => Annotation::Rect { p1: pt, p2: pt, color, width },
                _ => Annotation::Ellipse { p1: pt, p2: pt, color, width },
            });
            if session.shape_draw_mode == ShapeDrawMode::Drag {
                capture_mouse_on_overlay(session, wid);
            }
        }
        ToolKind::None => {}
    }
}

fn begin_text_edit(session: &mut CaptureSession, wid: WindowId, edit: ActiveTextEdit) {
    let pt = edit.pos;
    session.annotations.active_text = Some(edit);
    if let Some(ov) = session.overlay(wid) {
        ov.window.set_ime_allowed(true);
        let (lx, ly) = (pt.0 as i32 - ov.monitor_rect.left, pt.1 as i32 - ov.monitor_rect.top);
        ov.window.set_ime_cursor_area(lx, ly, 200, 32);
    }
    sync_capture_cursor(session, Some(wid));
}

fn disable_ime_on_overlays(session: &CaptureSession) {
    for ov in &session.overlays {
        ov.window.set_ime_allowed(false);
    }
}

fn capture_mouse_on_overlay(session: &CaptureSession, wid: WindowId) {
    if let Some(ov) = session.overlay(wid)
        && let Some(hwnd) = window_hwnd(&ov.window)
    {
        unsafe {
            let _ = SetCapture(hwnd);
        }
    }
}

fn resolve_nudge_dir(vk: u32, cfg: &crate::config::AppConfig, ctrl: bool) -> Option<usize> {
    match vk {
        0x25 => return Some(0), // VK_LEFT
        0x27 => return Some(1), // VK_RIGHT
        0x26 => return Some(2), // VK_UP
        0x28 => return Some(3), // VK_DOWN
        _ => {}
    }
    if ctrl {
        return None;
    }
    [cfg.nudge_left_vk, cfg.nudge_right_vk, cfg.nudge_up_vk, cfg.nudge_down_vk]
        .iter()
        .position(|&bound| bound != 0 && bound == vk)
}

fn is_shift_pressed(modifiers: ModifiersState) -> bool {
    modifiers.shift_key() || unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_step_number_hover(session: &CaptureSession) -> bool {
    let (vx, vy) = session.cursor_pos;
    session.annotations.active_tool == ToolKind::StepNumber
        && session.ocr_overlay.is_none()
        && session.drag.is_none()
        && !session.toolbar.contains(vx, vy)
        && session.selection.contains(vx, vy)
}

pub(super) fn is_circle_brush_hover(session: &CaptureSession) -> bool {
    let (vx, vy) = session.cursor_pos;
    let is_brush = matches!(session.annotations.active_tool, ToolKind::Pen | ToolKind::Highlighter | ToolKind::Mosaic)
        || (session.annotations.active_tool == ToolKind::Eraser && !session.annotations.eraser_object_mode);
    is_brush
        && session.ocr_overlay.is_none()
        && session.drag.is_none()
        && !session.toolbar.contains(vx, vy)
        && session.selection.contains(vx, vy)
}

pub(super) fn sync_capture_cursor(session: &mut CaptureSession, wid: Option<WindowId>) {
    let desired = pick_capture_cursor(session);
    if let Some(id) = wid {
        if let Some(ov) = session.overlays.iter_mut().find(|ov| ov.window.id() == id) {
            apply_overlay_cursor(ov, desired);
        }
        return;
    }
    let (vx, vy) = session.cursor_pos;
    if let Some(ov) = session.overlays.iter_mut().find(|ov| ov.monitor_rect.contains(vx, vy)) {
        apply_overlay_cursor(ov, desired);
    }
}

fn pick_capture_cursor(session: &CaptureSession) -> CaptureCursor {
    if session.selection.is_empty() {
        return CursorIcon::Crosshair;
    }
    if matches!(
        session.annotations.editing_selected.as_ref().map(|e| &e.mode),
        Some(AnnotationEditMode::Move { .. })
    ) {
        return CursorIcon::Move;
    }
    let (vx, vy) = session.cursor_pos;
    if session.toolbar.contains(vx, vy) {
        return CursorIcon::Pointer;
    }
    if is_circle_brush_hover(session) {
        return CursorIcon::Blank;
    }
    if is_step_number_hover(session) {
        return session
            .step_cursor_cache
            .as_ref()
            .map(|c| c.cursor.icon())
            .unwrap_or(CursorIcon::Crosshair);
    }
    if (session.ocr_overlay.is_some()
        || session.annotations.active_tool == ToolKind::Text
        || session.annotations.active_text.is_some())
        && session.selection.contains(vx, vy)
    {
        return CursorIcon::Text;
    }
    match session.annotations.active_tool {
        ToolKind::Line | ToolKind::Arrow | ToolKind::Polyline => CursorIcon::Default,
        ToolKind::Eraser if session.annotations.eraser_object_mode => CursorIcon::Default,
        ToolKind::None => {
            if let Some(handle_icon) = hover_selected_handle_cursor(session, vx as f32, vy as f32) {
                handle_icon
            } else if session.annotations.hit_test_topmost(vx as f32, vy as f32).is_some() {
                CursorIcon::Pointer
            } else if session.lock_selection {
                CursorIcon::Crosshair
            } else {
                hit_test_selection(session.selection, vx, vy).cursor_icon()
            }
        }
        _ => CursorIcon::Crosshair,
    }
}

fn apply_overlay_cursor(ov: &mut CaptureOverlayWindow, cursor: CaptureCursor) {
    if ov.current_cursor == cursor {
        return;
    }
    ov.current_cursor = cursor;
    ov.window.set_cursor(cursor);
}

fn sync_cursor_to_point(session: &mut CaptureSession, ex: f32, ey: f32) {
    let vb = session.desktop.virtual_bounds;
    let nx = (ex.round() as i32).clamp(vb.left, vb.right - 1);
    let ny = (ey.round() as i32).clamp(vb.top, vb.bottom - 1);
    if (nx, ny) != session.cursor_pos {
        session.cursor_pos = (nx, ny);
        unsafe {
            let _ = SetCursorPos(nx, ny);
        }
    }
}

fn sync_cursor_to_draft_endpoint(session: &mut CaptureSession) {
    let end = match session.annotations.draft.as_ref() {
        Some(Annotation::Line { end, .. } | Annotation::Arrow { end, .. }) => Some(*end),
        Some(Annotation::Polyline { points, .. }) => points.last().copied(),
        _ => None,
    };
    if let Some((ex, ey)) = end {
        sync_cursor_to_point(session, ex, ey);
    }
}

fn sync_cursor_to_edited_handle(session: &mut CaptureSession) {
    let pt = session.annotations.editing_selected.as_ref().and_then(|edit| {
        let AnnotationEditMode::DragHandle { handle_idx } = edit.mode else {
            return None;
        };
        let item = session.annotations.items.get(edit.index)?;
        match item {
            Annotation::Line { .. } | Annotation::Arrow { .. } | Annotation::Polyline { .. } => {
                item.control_points().get(handle_idx).copied()
            }
            _ => None,
        }
    });
    if let Some((ex, ey)) = pt {
        sync_cursor_to_point(session, ex, ey);
    }
}

fn is_shape_draft(draft: &Annotation) -> bool {
    matches!(
        draft,
        Annotation::Rect { .. } | Annotation::Ellipse { .. } | Annotation::Line { .. } | Annotation::Arrow { .. }
    )
}

fn is_valid_shape_draft(draft: &Annotation) -> bool {
    match draft {
        Annotation::Line { start, end, .. } | Annotation::Arrow { start, end, .. } => {
            (end.0 - start.0).hypot(end.1 - start.1) >= 2.0
        }
        Annotation::Rect { p1, p2, .. } | Annotation::Ellipse { p1, p2, .. } => {
            (p2.0 - p1.0).abs() >= 2.0 || (p2.1 - p1.1).abs() >= 2.0
        }
        _ => false,
    }
}

fn is_click_to_place_draft(draft: &Annotation, mode: ShapeDrawMode) -> bool {
    match draft {
        Annotation::Polyline { .. } => true,
        Annotation::Rect { .. } | Annotation::Ellipse { .. } | Annotation::Line { .. } | Annotation::Arrow { .. } => {
            mode == ShapeDrawMode::Click
        }
        _ => false,
    }
}

fn update_draft_annotation(draft: &mut Annotation, pt: (f32, f32), shift: bool) {
    match draft {
        Annotation::Freehand { points, .. } | Annotation::Mosaic { points, .. } | Annotation::EraseStroke { points, .. } => {
            if points.last().is_none_or(|p| (p.0 - pt.0).hypot(p.1 - pt.1) >= 1.0) {
                points.push(pt);
            }
        }
        Annotation::Line { start, end, .. } | Annotation::Arrow { start, end, .. } => {
            *end = if shift { snap_angle_45(*start, pt) } else { pt };
        }
        Annotation::Polyline { points, .. } if points.len() >= 2 => {
            let prev = points[points.len() - 2];
            if let Some(last) = points.last_mut() {
                *last = if shift { snap_angle_45(prev, pt) } else { pt };
            }
        }
        Annotation::Rect { p2, .. } | Annotation::Ellipse { p2, .. } => *p2 = pt,
        _ => {}
    }
}

fn hit_test_selected_handle(session: &CaptureSession, x: f32, y: f32) -> Option<(usize, usize)> {
    let idx = session.annotations.selected_index?;
    let item = session.annotations.items.get(idx)?;
    let scale = session
        .overlays
        .first()
        .map(|o| o.window.scale_factor().clamp(1.0, 2.5) as f32)
        .unwrap_or(1.0);
    let handle_idx = item.hit_test_control_point(x, y, 8.0 * scale)?;
    Some((idx, handle_idx))
}

fn hover_selected_handle_cursor(session: &CaptureSession, x: f32, y: f32) -> Option<CursorIcon> {
    let (idx, handle_idx) = hit_test_selected_handle(session, x, y)?;
    let item = session.annotations.items.get(idx)?;
    Some(match item {
        Annotation::Rect { p1, p2, .. } | Annotation::Ellipse { p1, p2, .. } => {
            let pts = item.control_points();
            let cur = pts[handle_idx];
            let opp = pts[(handle_idx + 2) % 4];
            let same_sign = (cur.0 - opp.0) * (cur.1 - opp.1) >= 0.0;
            let _ = (p1, p2);
            if same_sign {
                CursorIcon::NwseResize
            } else {
                CursorIcon::NeswResize
            }
        }
        _ => CursorIcon::Crosshair,
    })
}

fn is_object_eraser_active(session: &CaptureSession) -> bool {
    session.annotations.active_tool == ToolKind::Eraser && session.annotations.eraser_object_mode
}

pub(super) fn is_object_eraser_hover(session: &CaptureSession) -> bool {
    is_object_eraser_active(session) && hovered_annotation_index(session).is_some()
}

pub(super) fn hovered_annotation_index(session: &CaptureSession) -> Option<usize> {
    if session.selection.is_empty()
        || (session.annotations.active_tool != ToolKind::None && !is_object_eraser_active(session))
        || session.annotations.active_text.is_some()
        || session.annotations.editing_selected.is_some()
        || session.drag.is_some()
        || session.toolbar_drag.is_some()
        || session.ocr_overlay.is_some()
    {
        return None;
    }
    let (vx, vy) = session.cursor_pos;
    if session.toolbar.contains(vx, vy)
        || (is_object_eraser_active(session) && !session.selection.contains(vx, vy))
        || (session.annotations.active_tool == ToolKind::None
            && hit_test_selected_handle(session, vx as f32, vy as f32).is_some())
    {
        return None;
    }
    let hit = session.annotations.hit_test_topmost(vx as f32, vy as f32)?;
    (session.annotations.selected_index != Some(hit)).then_some(hit)
}

fn apply_toolbar_drag(session: &mut CaptureSession, kind: ToolbarDragKind, vx: i32, vy: i32) {
    let scale = session.overlays.first().map(|o| o.window.scale_factor().clamp(1.0, 2.5) as f32).unwrap_or(1.0);
    match kind {
        ToolbarDragKind::SizeSlider => {
            if let Some(sl) = session.toolbar.size_slider {
                let (track_l, track_r) = (sl.left as f32 + 4.0 * scale, sl.right as f32 - 26.0 * scale);
                let norm = ((vx as f32 - track_l) / (track_r - track_l).max(1.0)).clamp(0.0, 1.0);
                let spec = session.annotations.size_spec();
                session.annotations.set_custom_stroke_width(spec.min + norm * (spec.max - spec.min));
            }
        }
        ToolbarDragKind::ColorSv => {
            if let Some(cp) = session.toolbar.color_picker.clone() {
                let r = cp.sv_rect;
                let s = ((vx - r.left) as f32 / (r.width().max(1) as f32)).clamp(0.0, 1.0);
                let v = 1.0 - ((vy - r.top) as f32 / (r.height().max(1) as f32)).clamp(0.0, 1.0);
                let h = session.annotations.picker_hsv.0;
                let needs_layout = session.annotations.custom_color.is_none()
                    || session.annotations.active_color_idx.is_some();
                session.annotations.set_hsv_color(h, s, v);
                let col = session.annotations.current_color();
                session.annotations.recolor_selected(col);
                if needs_layout {
                    recompute_session_toolbar(session);
                    session.toolbar.color_picker = Some(cp);
                }
            }
        }
        ToolbarDragKind::ColorHue => {
            if let Some(cp) = session.toolbar.color_picker.clone() {
                let r = cp.hue_rect;
                let h = (((vx - r.left) as f32 / (r.width().max(1) as f32)).clamp(0.0, 1.0)) * 360.0;
                let (_, s, v) = session.annotations.picker_hsv;
                let needs_layout = session.annotations.custom_color.is_none()
                    || session.annotations.active_color_idx.is_some();
                session.annotations.set_hsv_color(h, s, v);
                let col = session.annotations.current_color();
                session.annotations.recolor_selected(col);
                if needs_layout {
                    recompute_session_toolbar(session);
                    session.toolbar.color_picker = Some(cp);
                }
            }
        }
    }
}

fn nearest_ocr_word_index(ocr: &OcrOverlayState, px: f32, py: f32) -> Option<usize> {
    if ocr.words.is_empty() {
        return None;
    }
    if let Some(i) = ocr.words.iter().position(|w| {
        let r = ocr.word_screen_rect(w);
        px >= r.left && px <= r.right && py >= r.top && py <= r.bottom
    }) {
        return Some(i);
    }
    ocr.words
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let score = |w| {
                let r = ocr.word_screen_rect(w);
                let dx = (r.left - px).max(0.0).max(px - r.right);
                let dy = (r.top - py).max(0.0).max(py - r.bottom);
                dy * 4.0 + dx
            };
            score(a).total_cmp(&score(b))
        })
        .map(|(i, _)| i)
}

pub(super) fn update_ocr_selection_banner(ocr: &mut OcrOverlayState) {
    let count = ocr.selected.iter().filter(|&&v| v).count();
    if count > 0 {
        ocr.banner_text = format!("已选 {count} 处文字 · Ctrl+C 复制 · Ctrl+A 全选 · Esc 退出 OCR");
    } else if !ocr.words.is_empty() {
        ocr.banner_text = format!("识别到 {} 处文字 · 划选文本或双击选行 · Ctrl+C 复制 · Esc 退出 OCR", ocr.words.len());
    }
}
