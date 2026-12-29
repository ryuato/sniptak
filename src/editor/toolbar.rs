use crate::capture::PhysRect;
use crate::config::ShapeDrawMode;
use crate::editor::annotation::{Annotation, AnnotationStore, PALETTE, StepKind, StepStyle, ToolKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarAction {
    Tool(ToolKind),
    Undo,
    Redo,
    ToggleCursor,
    Ocr,
    Pin,
    Save,
    Cancel,
    Copy,
    SelectSize(usize),
    SelectColor(usize),
    SelectCustomColor,
    ToggleColorPicker,
    ToggleMosaicBlur,
    SetEraserObjectMode(bool),
    SelectStepStyle(StepStyle),
    SelectStepKind(StepKind),
    ResetStepNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonIcon {
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Pen,
    Highlighter,
    MosaicBrush,
    Text,
    StepNumber,
    Eraser,
    Trash,
    Undo,
    Redo,
    Cursor,
    Ocr,
    Pin,
    Save,
    Close,
    Copy,
    Swatch(usize),
    CustomSwatch,
    DotSize(usize),
    MosaicPixel,
    MosaicBlur,
    PaletteWheel,
    StepStyle(StepStyle),
    StepKindOption(StepKind),
    StepReset,
}

#[derive(Debug, Clone)]
pub struct ToolbarButton {
    pub rect: PhysRect,
    pub icon: ButtonIcon,
    pub tooltip: &'static str,
    pub action: ToolbarAction,
    pub active: bool,
    pub accent: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ColorPickerLayout {
    pub panel: PhysRect,
    pub sv_rect: PhysRect,
    pub hue_rect: PhysRect,
}

#[derive(Debug, Clone, Default)]
pub struct ToolbarLayout {
    pub main_bar: PhysRect,
    pub style_bar: Option<PhysRect>,
    pub size_slider: Option<PhysRect>,
    pub step_kind_group: Option<PhysRect>,
    pub color_picker: Option<ColorPickerLayout>,
    pub buttons: Vec<ToolbarButton>,
}

impl ToolbarLayout {
    pub fn hit_test(&self, vx: i32, vy: i32) -> Option<ToolbarAction> {
        self.hit_test_index(vx, vy).map(|i| self.buttons[i].action)
    }

    pub fn hit_test_index(&self, vx: i32, vy: i32) -> Option<usize> {
        self.buttons.iter().position(|b| b.rect.contains(vx, vy))
    }

    pub fn contains(&self, vx: i32, vy: i32) -> bool {
        self.main_bar.contains(vx, vy)
            || self.style_bar.is_some_and(|r| r.contains(vx, vy))
            || self.color_picker.as_ref().is_some_and(|cp| cp.panel.contains(vx, vy))
    }
}

/// Computes the floating toolbar geometry in virtual-desktop physical pixels,
/// scaling button dimensions by `scale_factor` so it looks crisp at 100%~250% DPI.
pub fn compute_toolbar_layout(
    selection: PhysRect,
    monitor_bounds: PhysRect,
    scale_factor: f64,
    store: &AnnotationStore,
    show_cursor: bool,
    ocr_active: bool,
    shape_draw_mode: ShapeDrawMode,
) -> ToolbarLayout {
    if selection.is_empty() {
        return ToolbarLayout::default();
    }

    let s = scale_factor.clamp(1.0, 3.0);
    let btn_w = (32.0 * s).round() as i32;
    let btn_h = (32.0 * s).round() as i32;
    let pad = (6.0 * s).round() as i32;
    let gap = (2.0 * s).round() as i32;
    let div_w = (9.0 * s).round() as i32;

    let (rect_tip, ellipse_tip, line_tip, arrow_tip) = match shape_draw_mode {
        ShapeDrawMode::Click => (
            "矩形（单击起点，再次单击完成）",
            "椭圆（单击起点，再次单击完成）",
            "直线（单击起点，再次单击完成，Shift 吸附 45°）",
            "箭头（单击起点，再次单击完成，Shift 吸附 45°）",
        ),
        ShapeDrawMode::Drag => (
            "矩形（按下拖动绘制）",
            "椭圆（按下拖动绘制）",
            "直线（按下拖动绘制，Shift 吸附 45°）",
            "箭头（按下拖动绘制，Shift 吸附 45°）",
        ),
    };

    let tool_specs: &[(ButtonIcon, &str, ToolKind)] = &[
        (ButtonIcon::Rect, rect_tip, ToolKind::Rect),
        (ButtonIcon::Ellipse, ellipse_tip, ToolKind::Ellipse),
        (ButtonIcon::Line, line_tip, ToolKind::Line),
        (ButtonIcon::Arrow, arrow_tip, ToolKind::Arrow),
        (ButtonIcon::Polyline, "折线（单击加点，双击/Enter 结束，右键取消末段）", ToolKind::Polyline),
        (ButtonIcon::Pen, "画笔", ToolKind::Pen),
        (ButtonIcon::Highlighter, "荧光笔", ToolKind::Highlighter),
        (ButtonIcon::MosaicBrush, "马赛克", ToolKind::Mosaic),
        (ButtonIcon::Text, "文字", ToolKind::Text),
        (ButtonIcon::StepNumber, "序号", ToolKind::StepNumber),
        (ButtonIcon::Eraser, "橡皮擦", ToolKind::Eraser),
    ];

    let action_specs: &[(ButtonIcon, &str, ToolbarAction, bool, bool)] = &[
        (ButtonIcon::Undo, "撤销 (Ctrl+Z)", ToolbarAction::Undo, false, false),
        (ButtonIcon::Redo, "重做 (Ctrl+Y)", ToolbarAction::Redo, false, false),
        (ButtonIcon::Cursor, "显示/隐藏鼠标指针", ToolbarAction::ToggleCursor, show_cursor, false),
        (ButtonIcon::Ocr, "图上识别文字 (OCR，划选即复制)", ToolbarAction::Ocr, ocr_active, false),
        (ButtonIcon::Pin, "贴图到屏幕", ToolbarAction::Pin, false, false),
        (ButtonIcon::Save, "保存文件 (Ctrl+S)", ToolbarAction::Save, false, false),
        (ButtonIcon::Close, "取消退出 (Esc)", ToolbarAction::Cancel, false, false),
        (ButtonIcon::Copy, "复制并完成 (Enter)", ToolbarAction::Copy, false, false),
    ];

    let total_w = pad * 2
        + (tool_specs.len() as i32) * (btn_w + gap)
        + div_w
        + (action_specs.len() as i32) * (btn_w + gap)
        - gap;
    let bar_h = btn_h + pad * 2;
    let margin = (8.0 * s).round() as i32;

    let selected_colorable = store
        .selected_index
        .and_then(|i| store.items.get(i))
        .is_some_and(|a| !matches!(a, Annotation::Mosaic { .. } | Annotation::EraseStroke { .. }));
    let show_style = match store.active_tool {
        ToolKind::None => selected_colorable,
        _ => true,
    };
    let show_mosaic_mode = store.active_tool == ToolKind::Mosaic;
    let show_eraser_mode = store.active_tool == ToolKind::Eraser;
    let selected_step = store
        .selected_index
        .and_then(|i| store.items.get(i))
        .and_then(|a| match a {
            Annotation::StepNumber { style, kind, .. } => Some((*style, *kind)),
            _ => None,
        });
    let show_step_styles = store.active_tool == ToolKind::StepNumber
        || (store.active_tool == ToolKind::None && selected_step.is_some());
    let (active_step_style, active_step_kind) = if store.active_tool == ToolKind::StepNumber {
        (store.step_style, store.step_kind)
    } else {
        selected_step.unwrap_or((store.step_style, store.step_kind))
    };
    let show_colors = !show_mosaic_mode && !show_eraser_mode;
    let show_size = !show_eraser_mode || !store.eraser_object_mode;
    let style_h = if show_style { (34.0 * s).round() as i32 } else { 0 };
    let total_h = bar_h + if show_style { style_h + (4.0 * s).round() as i32 } else { 0 };

    // Prefer right-aligned below selection; flip above if near bottom edge.
    let mut left = selection.right - total_w;
    left = left.clamp(
        monitor_bounds.left + margin,
        (monitor_bounds.right - total_w - margin).max(monitor_bounds.left + margin),
    );

    let mut top = selection.bottom + margin;
    if top + total_h > monitor_bounds.bottom - margin {
        let above = selection.top - margin - total_h;
        if above >= monitor_bounds.top + margin {
            top = above;
        } else {
            top = (selection.bottom - total_h - margin).max(monitor_bounds.top + margin);
        }
    }

    let main_bar = PhysRect::new(left, top, left + total_w, top + bar_h);
    let mut buttons = Vec::with_capacity(tool_specs.len() + action_specs.len() + 10);

    let mut x = main_bar.left + pad;
    let y = main_bar.top + pad;
    for &(icon, tip, kind) in tool_specs {
        buttons.push(ToolbarButton {
            rect: PhysRect::new(x, y, x + btn_w, y + btn_h),
            icon,
            tooltip: tip,
            action: ToolbarAction::Tool(kind),
            active: store.active_tool == kind,
            accent: false,
        });
        x += btn_w + gap;
    }

    x += div_w;

    for &(icon, tip, action, active, accent) in action_specs {
        buttons.push(ToolbarButton {
            rect: PhysRect::new(x, y, x + btn_w, y + btn_h),
            icon,
            tooltip: tip,
            action,
            active,
            accent,
        });
        x += btn_w + gap;
    }

    let mut size_slider = None;
    let mut step_kind_group = None;
    let mut color_picker = None;

    let style_bar = if show_style {
        let st_top = main_bar.bottom + (4.0 * s).round() as i32;
        let sub_btn = (26.0 * s).round() as i32;
        let seg_btn_w = (22.0 * s).round() as i32;
        let slider_w = (88.0 * s).round() as i32;
        let slider_pad = (4.0 * s).round() as i32;
        let left_w = if show_size {
            3 * (sub_btn + gap) + slider_pad + slider_w
        } else {
            0
        };
        let step_kind_w = (StepKind::ALL.len() as i32) * seg_btn_w;
        let show_step_reset = store.active_tool == ToolKind::StepNumber;
        let step_w = if show_step_styles {
            (StepStyle::ALL.len() as i32) * (sub_btn + gap)
                + step_kind_w
                + if show_step_reset { gap + sub_btn } else { 0 }
        } else {
            0
        };
        let has_custom_color = store.custom_color.is_some();
        let right_w = if show_colors {
            let color_btn_count = PALETTE.len() + 1 + usize::from(has_custom_color);
            (color_btn_count as i32) * (sub_btn + gap) - gap
        } else if show_mosaic_mode {
            sub_btn
        } else if show_eraser_mode {
            2 * (sub_btn + gap) - gap
        } else {
            0
        };
        let step_div = if left_w > 0 && step_w > 0 { div_w } else { 0 };
        let mid_div = if (left_w > 0 || step_w > 0) && right_w > 0 { div_w } else { 0 };
        let st_w = pad * 2 + left_w + step_div + step_w + mid_div + right_w;
        let st_left = main_bar.left.clamp(
            monitor_bounds.left + margin,
            (monitor_bounds.right - st_w - margin).max(monitor_bounds.left + margin),
        );
        let st_rect = PhysRect::new(st_left, st_top, st_left + st_w, st_top + style_h);

        let mut sx = st_rect.left + pad;
        let sy = st_rect.top + (style_h - sub_btn) / 2;
        if show_size {
            let size_tips = store.size_spec().labels;
            for (i, &tip) in size_tips.iter().enumerate() {
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                    icon: ButtonIcon::DotSize(i),
                    tooltip: tip,
                    action: ToolbarAction::SelectSize(i),
                    active: store.active_size_idx == Some(i),
                    accent: false,
                });
                sx += sub_btn + gap;
            }
            // Continuous size slider right next to S/M/L presets
            sx += slider_pad;
            size_slider = Some(PhysRect::new(sx, sy, sx + slider_w, sy + sub_btn));
            sx += slider_w + if step_w > 0 { step_div } else { mid_div };
        }

        if show_step_styles {
            for style in StepStyle::ALL {
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                    icon: ButtonIcon::StepStyle(style),
                    tooltip: style.label(),
                    action: ToolbarAction::SelectStepStyle(style),
                    active: active_step_style == style,
                    accent: false,
                });
                sx += sub_btn + gap;
            }
            step_kind_group = Some(PhysRect::new(sx, sy, sx + step_kind_w, sy + sub_btn));
            for kind in StepKind::ALL {
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + seg_btn_w, sy + sub_btn),
                    icon: ButtonIcon::StepKindOption(kind),
                    tooltip: kind.label(),
                    action: ToolbarAction::SelectStepKind(kind),
                    active: active_step_kind == kind,
                    accent: false,
                });
                sx += seg_btn_w;
            }
            if show_step_reset {
                sx += gap;
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                    icon: ButtonIcon::StepReset,
                    tooltip: active_step_kind.reset_label(),
                    action: ToolbarAction::ResetStepNumber,
                    active: false,
                    accent: false,
                });
                sx += sub_btn;
            }
            sx += mid_div;
        }

        if show_colors {
            let color_tips = ["红色", "橙色", "黄色", "绿色", "蓝色", "白色"];
            for i in 0..PALETTE.len() {
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                    icon: ButtonIcon::Swatch(i),
                    tooltip: color_tips[i % color_tips.len()],
                    action: ToolbarAction::SelectColor(i),
                    active: store.active_color_idx == Some(i),
                    accent: false,
                });
                sx += sub_btn + gap;
            }
            if has_custom_color {
                buttons.push(ToolbarButton {
                    rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                    icon: ButtonIcon::CustomSwatch,
                    tooltip: "自定义颜色",
                    action: ToolbarAction::SelectCustomColor,
                    active: store.active_color_idx.is_none(),
                    accent: false,
                });
                sx += sub_btn + gap;
            }
            // Custom HSV color palette button
            let pal_btn_rect = PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn);
            buttons.push(ToolbarButton {
                rect: pal_btn_rect,
                icon: ButtonIcon::PaletteWheel,
                tooltip: "调色盘（自定义任意颜色）",
                action: ToolbarAction::ToggleColorPicker,
                active: store.color_picker_open,
                accent: false,
            });

            if store.color_picker_open {
                let cp_w = (196.0 * s).round() as i32;
                let cp_h = (176.0 * s).round() as i32;
                let cp_pad = (10.0 * s).round() as i32;
                let mut cp_l = (pal_btn_rect.left - cp_w / 2).clamp(
                    monitor_bounds.left + margin,
                    (monitor_bounds.right - cp_w - margin).max(monitor_bounds.left + margin),
                );
                let mut cp_t = st_rect.bottom + (4.0 * s).round() as i32;
                if cp_t + cp_h > monitor_bounds.bottom - margin {
                    cp_t = (main_bar.top - cp_h - (4.0 * s).round() as i32)
                        .max(monitor_bounds.top + margin);
                }
                cp_l = cp_l.max(monitor_bounds.left + margin);
                let panel = PhysRect::new(cp_l, cp_t, cp_l + cp_w, cp_t + cp_h);
                let sv_h = (118.0 * s).round() as i32;
                let sv_rect = PhysRect::new(
                    panel.left + cp_pad,
                    panel.top + cp_pad,
                    panel.right - cp_pad,
                    panel.top + cp_pad + sv_h,
                );
                let hue_h = (16.0 * s).round() as i32;
                let hue_rect = PhysRect::new(
                    panel.left + cp_pad,
                    sv_rect.bottom + (8.0 * s).round() as i32,
                    panel.right - cp_pad,
                    sv_rect.bottom + (8.0 * s).round() as i32 + hue_h,
                );
                color_picker = Some(ColorPickerLayout {
                    panel,
                    sv_rect,
                    hue_rect,
                });
            }
        } else if show_mosaic_mode {
            buttons.push(ToolbarButton {
                rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                icon: if store.mosaic_blur {
                    ButtonIcon::MosaicBlur
                } else {
                    ButtonIcon::MosaicPixel
                },
                tooltip: if store.mosaic_blur {
                    "高斯模糊（点击切换像素马赛克）"
                } else {
                    "像素马赛克（点击切换高斯模糊）"
                },
                action: ToolbarAction::ToggleMosaicBlur,
                active: store.mosaic_blur,
                accent: false,
            });
        } else if show_eraser_mode {
            buttons.push(ToolbarButton {
                rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                icon: ButtonIcon::Eraser,
                tooltip: "涂抹橡皮擦（按画笔局部擦除）",
                action: ToolbarAction::SetEraserObjectMode(false),
                active: !store.eraser_object_mode,
                accent: false,
            });
            sx += sub_btn + gap;
            buttons.push(ToolbarButton {
                rect: PhysRect::new(sx, sy, sx + sub_btn, sy + sub_btn),
                icon: ButtonIcon::Trash,
                tooltip: "整项擦除（点击删除整条标注）",
                action: ToolbarAction::SetEraserObjectMode(true),
                active: store.eraser_object_mode,
                accent: false,
            });
        }

        Some(st_rect)
    } else {
        None
    };

    ToolbarLayout {
        main_bar,
        style_bar,
        size_slider,
        step_kind_group,
        color_picker,
        buttons,
    }
}

/// Returns the cursor-adjacent hint text for active drafts, aligned with toolbar tooltips.
pub fn draft_cursor_hint(draft: &Annotation, shape_draw_mode: ShapeDrawMode) -> Option<&'static str> {
    match (draft, shape_draw_mode) {
        (Annotation::Rect { .. } | Annotation::Ellipse { .. }, ShapeDrawMode::Click) => Some("再次单击完成"),
        (Annotation::Rect { .. } | Annotation::Ellipse { .. }, ShapeDrawMode::Drag) => Some("松开完成"),
        (Annotation::Line { .. } | Annotation::Arrow { .. }, ShapeDrawMode::Click) => Some("再次单击完成，Shift 吸附 45°"),
        (Annotation::Line { .. } | Annotation::Arrow { .. }, ShapeDrawMode::Drag) => Some("松开完成，Shift 吸附 45°"),
        (Annotation::Polyline { .. }, _) => Some("单击加点，双击/Enter 结束，右键取消末段"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::annotation::PALETTE;

    #[test]
    fn draft_cursor_hints_match_toolbar_tooltips() {
        let color = PALETTE[0];
        let rect = Annotation::Rect { p1: (0.0, 0.0), p2: (10.0, 10.0), color, width: 2.0 };
        let ellipse = Annotation::Ellipse { p1: (0.0, 0.0), p2: (10.0, 10.0), color, width: 2.0 };
        let line = Annotation::Line { start: (0.0, 0.0), end: (10.0, 10.0), color, width: 2.0 };
        let arrow = Annotation::Arrow { start: (0.0, 0.0), end: (10.0, 10.0), color, width: 2.0 };
        let polyline = Annotation::Polyline { points: vec![(0.0, 0.0), (10.0, 10.0)], color, width: 2.0 };
        let pen = Annotation::Freehand { points: vec![(0.0, 0.0)], color, width: 2.0, is_highlighter: false };

        assert_eq!(draft_cursor_hint(&rect, ShapeDrawMode::Click), Some("再次单击完成"));
        assert_eq!(draft_cursor_hint(&ellipse, ShapeDrawMode::Click), Some("再次单击完成"));
        assert_eq!(draft_cursor_hint(&line, ShapeDrawMode::Click), Some("再次单击完成，Shift 吸附 45°"));
        assert_eq!(draft_cursor_hint(&arrow, ShapeDrawMode::Click), Some("再次单击完成，Shift 吸附 45°"));
        assert_eq!(draft_cursor_hint(&rect, ShapeDrawMode::Drag), Some("松开完成"));
        assert_eq!(draft_cursor_hint(&ellipse, ShapeDrawMode::Drag), Some("松开完成"));
        assert_eq!(draft_cursor_hint(&line, ShapeDrawMode::Drag), Some("松开完成，Shift 吸附 45°"));
        assert_eq!(draft_cursor_hint(&arrow, ShapeDrawMode::Drag), Some("松开完成，Shift 吸附 45°"));
        assert_eq!(draft_cursor_hint(&polyline, ShapeDrawMode::Click), Some("单击加点，双击/Enter 结束，右键取消末段"));
        assert_eq!(draft_cursor_hint(&polyline, ShapeDrawMode::Drag), Some("单击加点，双击/Enter 结束，右键取消末段"));
        assert_eq!(draft_cursor_hint(&pen, ShapeDrawMode::Click), None);
    }

    #[test]
    fn custom_swatch_appears_after_hsv_pick_and_persists() {
        let sel = PhysRect::new(100, 100, 500, 400);
        let mon = PhysRect::new(0, 0, 1920, 1080);
        let mut store = AnnotationStore::default();
        store.select_tool(ToolKind::Pen);

        let before = compute_toolbar_layout(sel, mon, 1.0, &store, false, false, ShapeDrawMode::Click);
        assert!(!before.buttons.iter().any(|b| b.icon == ButtonIcon::CustomSwatch));

        store.set_hsv_color(200.0, 0.8, 0.9);
        let after_pick = compute_toolbar_layout(sel, mon, 1.0, &store, false, false, ShapeDrawMode::Click);
        let custom_btn = after_pick
            .buttons
            .iter()
            .find(|b| b.icon == ButtonIcon::CustomSwatch)
            .expect("custom swatch button should appear");
        assert!(custom_btn.active);
        assert_eq!(custom_btn.action, ToolbarAction::SelectCustomColor);

        let pal_btn = after_pick
            .buttons
            .iter()
            .find(|b| b.icon == ButtonIcon::PaletteWheel)
            .unwrap();
        assert!(!pal_btn.active);

        let picked = store.current_color();
        store.set_preset_color(0);
        let after_preset = compute_toolbar_layout(sel, mon, 1.0, &store, false, false, ShapeDrawMode::Click);
        let custom_btn = after_preset
            .buttons
            .iter()
            .find(|b| b.icon == ButtonIcon::CustomSwatch)
            .expect("custom swatch should persist after switching to preset");
        assert!(!custom_btn.active);

        store.select_custom_color();
        assert_eq!(store.current_color(), picked);
        assert_eq!(store.active_color_idx, None);
    }
}
