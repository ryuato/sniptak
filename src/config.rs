use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::editor::annotation::{ToolKind, ToolWidths};

pub const MOD_ALT_BIT: u32 = 0x0001;
pub const MOD_CTRL_BIT: u32 = 0x0002;
pub const MOD_SHIFT_BIT: u32 = 0x0004;
pub const MOD_WIN_BIT: u32 = 0x0008;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: u32,
    pub vk: u32,
}

impl HotkeySpec {
    pub const fn new(modifiers: u32, vk: u32) -> Self {
        Self { modifiers, vk }
    }

    pub fn is_empty(&self) -> bool {
        self.vk == 0
    }

    pub fn format_display(&self) -> String {
        if self.vk == 0 {
            return "未设置".to_string();
        }
        let mut parts = Vec::with_capacity(5);
        for (bit, name) in [(MOD_CTRL_BIT, "Ctrl"), (MOD_ALT_BIT, "Alt"), (MOD_SHIFT_BIT, "Shift"), (MOD_WIN_BIT, "Win")] {
            if self.modifiers & bit != 0 {
                parts.push(name);
            }
        }
        let key_name = vk_to_name(self.vk);
        parts.push(&key_name);
        parts.join(" + ")
    }

    pub fn serialize(&self) -> String {
        format!("{},{}", self.modifiers, self.vk)
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let (m, k) = raw.trim().split_once(',')?;
        Some(Self { modifiers: m.trim().parse().ok()?, vk: k.trim().parse().ok()? })
    }
}

pub fn vk_to_name(vk: u32) -> String {
    const NAMED: &[(u32, &str)] = &[
        (0, "未设置"), (0x08, "Backspace"), (0x09, "Tab"), (0x0D, "Enter"), (0x1B, "Esc"),
        (0x20, "Space"), (0x21, "PageUp"), (0x22, "PageDown"), (0x23, "End"), (0x24, "Home"),
        (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"), (0x2C, "PrintScreen"),
        (0x2D, "Insert"), (0x2E, "Delete"), (0xBA, ";"), (0xBB, "="), (0xBC, ","), (0xBD, "-"),
        (0xBE, "."), (0xBF, "/"), (0xC0, "`"), (0xDB, "["), (0xDC, "\\"), (0xDD, "]"), (0xDE, "'"),
    ];
    if let Some(&(_, name)) = NAMED.iter().find(|&&(code, _)| code == vk) {
        return name.into();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("VK_{vk:02X}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    pub fn as_str(&self) -> &'static str {
        match self { Self::Png => "png", Self::Jpeg => "jpg" }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() { "jpg" | "jpeg" => Self::Jpeg, _ => Self::Png }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn as_str(&self) -> &'static str {
        match self { Self::System => "system", Self::Light => "light", Self::Dark => "dark" }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() { "light" => Self::Light, "dark" => Self::Dark, _ => Self::System }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosaicStyle {
    Pixelate,
    Blur,
}

impl MosaicStyle {
    pub fn as_str(&self) -> &'static str {
        match self { Self::Pixelate => "pixelate", Self::Blur => "blur" }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() { "blur" => Self::Blur, _ => Self::Pixelate }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeDrawMode {
    Click,
    Drag,
}

impl ShapeDrawMode {
    pub fn as_str(&self) -> &'static str {
        match self { Self::Click => "click", Self::Drag => "drag" }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() { "drag" => Self::Drag, _ => Self::Click }
    }
}

pub const DELAY_CUSTOM_MIN_SECS: u8 = 1;
pub const DELAY_CUSTOM_MAX_SECS: u8 = 60;
pub const DELAY_CUSTOM_DEFAULT_SECS: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayPreset {
    Sec3,
    Sec5,
    Custom,
}

impl DelayPreset {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sec3 => "3s",
            Self::Sec5 => "5s",
            Self::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "5s" | "5" => Self::Sec5,
            "custom" => Self::Custom,
            _ => Self::Sec3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub hotkey_capture: HotkeySpec,
    pub hotkey_pin_clipboard: HotkeySpec,
    pub hotkey_toggle_pins: HotkeySpec,
    pub hotkey_repeat_capture: HotkeySpec,
    pub nudge_up_vk: u32,
    pub nudge_down_vk: u32,
    pub nudge_left_vk: u32,
    pub nudge_right_vk: u32,
    pub reset_step_vk: u32,
    pub save_dir: PathBuf,
    pub image_format: ImageFormat,
    pub jpeg_quality: u8,
    pub naming_rule: String,
    pub auto_save: bool,
    pub capture_cursor: bool,
    pub hide_cursor_hints: bool,
    pub delay_enabled: bool,
    pub delay_preset: DelayPreset,
    pub delay_custom_secs: u8,
    pub theme_mode: ThemeMode,
    pub mosaic_style: MosaicStyle,
    pub shape_draw_mode: ShapeDrawMode,
    pub tool_widths: ToolWidths,
    pub autostart: bool,
    pub autostart_admin: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            hotkey_capture: HotkeySpec::new(0, 0x70),
            hotkey_pin_clipboard: HotkeySpec::new(0, 0x72),
            hotkey_toggle_pins: HotkeySpec::new(MOD_CTRL_BIT | MOD_SHIFT_BIT, 0x48),
            hotkey_repeat_capture: HotkeySpec::new(MOD_SHIFT_BIT, 0x70),
            nudge_up_vk: 0x57,
            nudge_down_vk: 0x53,
            nudge_left_vk: 0x41,
            nudge_right_vk: 0x44,
            reset_step_vk: 0x52,
            save_dir: default_pictures_dir(),
            image_format: ImageFormat::Png,
            jpeg_quality: 92,
            naming_rule: "sniptak_{yyyy}{MM}{dd}_{HH}{mm}{ss}".to_string(),
            auto_save: false,
            capture_cursor: false,
            hide_cursor_hints: true,
            delay_enabled: false,
            delay_preset: DelayPreset::Sec3,
            delay_custom_secs: DELAY_CUSTOM_DEFAULT_SECS,
            theme_mode: ThemeMode::System,
            mosaic_style: MosaicStyle::Pixelate,
            shape_draw_mode: ShapeDrawMode::Click,
            tool_widths: ToolWidths::default(),
            autostart: false,
            autostart_admin: false,
        }
    }
}

fn default_pictures_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            let path_opt = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            if let Some(p) = path_opt
                && !p.is_empty()
            {
                return PathBuf::from(p).join("sniptak");
            }
        }
    }
    env::var("USERPROFILE").map(|p| PathBuf::from(p).join("Pictures").join("sniptak")).unwrap_or_else(|_| PathBuf::from("."))
}

pub fn detect_config_path() -> PathBuf {
    env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("config.ini"))).unwrap_or_else(|| PathBuf::from("config.ini"))
}

impl AppConfig {
    pub fn load_from_disk() -> (Self, PathBuf) {
        let path = detect_config_path();
        let mut cfg = Self::default();
        if let Ok(content) = fs::read_to_string(&path) {
            cfg.apply_ini(&content);
        }
        (cfg, path)
    }

    pub fn save_to_disk(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.to_ini())
    }

    pub fn apply_ini(&mut self, text: &str) {
        let mut section = String::new();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (key, val) = (k.trim().to_ascii_lowercase(), v.trim());
            match (section.as_str(), key.as_str()) {
                ("hotkeys", "capture") => if let Some(hk) = HotkeySpec::parse(val) { self.hotkey_capture = hk; },
                ("hotkeys", "pin_clipboard") => if let Some(hk) = HotkeySpec::parse(val) { self.hotkey_pin_clipboard = hk; },
                ("hotkeys", "toggle_pins") => if let Some(hk) = HotkeySpec::parse(val) { self.hotkey_toggle_pins = hk; },
                ("hotkeys", "repeat_capture") => if let Some(hk) = HotkeySpec::parse(val) { self.hotkey_repeat_capture = hk; },
                ("nudge", "up") => if let Ok(vk) = val.parse() { self.nudge_up_vk = vk; },
                ("nudge", "down") => if let Ok(vk) = val.parse() { self.nudge_down_vk = vk; },
                ("nudge", "left") => if let Ok(vk) = val.parse() { self.nudge_left_vk = vk; },
                ("nudge", "right") => if let Ok(vk) = val.parse() { self.nudge_right_vk = vk; },
                ("nudge", "reset_step") => if let Ok(vk) = val.parse() { self.reset_step_vk = vk; },
                ("general", "save_dir") if !val.is_empty() => self.save_dir = PathBuf::from(val),
                ("general", "image_format") => self.image_format = ImageFormat::parse(val),
                ("general", "jpeg_quality") => if let Ok(q) = val.parse::<u8>() { self.jpeg_quality = q.clamp(10, 100); },
                ("general", "naming_rule") if !val.is_empty() => self.naming_rule = val.to_string(),
                ("general", "auto_save") => self.auto_save = parse_bool(val),
                ("general", "capture_cursor") => self.capture_cursor = parse_bool(val),
                ("general", "hide_cursor_hints") => self.hide_cursor_hints = parse_bool(val),
                ("general", "delay_enabled") => self.delay_enabled = parse_bool(val),
                ("general", "delay_preset") => self.delay_preset = DelayPreset::parse(val),
                ("general", "delay_custom_secs") => {
                    if let Ok(sec) = val.parse::<u8>() {
                        self.delay_custom_secs = sec.clamp(DELAY_CUSTOM_MIN_SECS, DELAY_CUSTOM_MAX_SECS);
                    }
                }
                ("general", "theme_mode") => self.theme_mode = ThemeMode::parse(val),
                ("general", "mosaic_style") => self.mosaic_style = MosaicStyle::parse(val),
                ("general", "shape_draw_mode") => self.shape_draw_mode = ShapeDrawMode::parse(val),
                ("general", "autostart") => self.autostart = parse_bool(val),
                ("general", "autostart_admin") => self.autostart_admin = parse_bool(val),
                ("tool_widths", "stroke") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::Pen, w); },
                ("tool_widths", "highlighter") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::Highlighter, w); },
                ("tool_widths", "mosaic") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::Mosaic, w); },
                ("tool_widths", "text") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::Text, w); },
                ("tool_widths", "step_number") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::StepNumber, w); },
                ("tool_widths", "eraser") => if let Some(w) = parse_finite_f32(val) { self.tool_widths.set(ToolKind::Eraser, w); },
                _ => {}
            }
        }
    }

    pub fn to_ini(&self) -> String {
        format!(
            "[hotkeys]\r\ncapture={}\r\npin_clipboard={}\r\ntoggle_pins={}\r\nrepeat_capture={}\r\n\r\n\
             [nudge]\r\nup={}\r\ndown={}\r\nleft={}\r\nright={}\r\nreset_step={}\r\n\r\n\
             [general]\r\nsave_dir={}\r\nimage_format={}\r\njpeg_quality={}\r\nnaming_rule={}\r\n\
             auto_save={}\r\ncapture_cursor={}\r\nhide_cursor_hints={}\r\ndelay_enabled={}\r\ndelay_preset={}\r\ndelay_custom_secs={}\r\ntheme_mode={}\r\nmosaic_style={}\r\nshape_draw_mode={}\r\n\
             autostart={}\r\nautostart_admin={}\r\n\r\n\
             [tool_widths]\r\nstroke={}\r\nhighlighter={}\r\nmosaic={}\r\ntext={}\r\nstep_number={}\r\neraser={}\r\n",
            self.hotkey_capture.serialize(), self.hotkey_pin_clipboard.serialize(),
            self.hotkey_toggle_pins.serialize(), self.hotkey_repeat_capture.serialize(),
            self.nudge_up_vk, self.nudge_down_vk, self.nudge_left_vk, self.nudge_right_vk, self.reset_step_vk,
            self.save_dir.to_string_lossy(), self.image_format.as_str(), self.jpeg_quality,
            self.naming_rule, self.auto_save, self.capture_cursor, self.hide_cursor_hints,
            self.delay_enabled, self.delay_preset.as_str(), self.delay_custom_secs,
            self.theme_mode.as_str(), self.mosaic_style.as_str(), self.shape_draw_mode.as_str(), self.autostart,
            self.autostart_admin,
            format_width(self.tool_widths.stroke),
            format_width(self.tool_widths.highlighter),
            format_width(self.tool_widths.mosaic),
            format_width(self.tool_widths.text),
            format_width(self.tool_widths.step_number),
            format_width(self.tool_widths.eraser),
        )
    }

    pub fn selected_delay_secs(&self) -> u8 {
        match self.delay_preset {
            DelayPreset::Sec3 => 3,
            DelayPreset::Sec5 => 5,
            DelayPreset::Custom => self.delay_custom_secs.clamp(DELAY_CUSTOM_MIN_SECS, DELAY_CUSTOM_MAX_SECS),
        }
    }

    pub fn effective_delay_secs(&self) -> u8 {
        if self.delay_enabled {
            self.selected_delay_secs()
        } else {
            0
        }
    }

    pub fn format_filename(&self) -> String {
        use std::fmt::Write;
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st = unsafe { GetLocalTime() };
        let mut out = String::with_capacity(self.naming_rule.len() + 16);
        let mut rest = self.naming_rule.as_str();
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("{yyyy}") {
                let _ = write!(out, "{:04}", st.wYear);
                rest = after;
            } else if let Some((val, after)) = [
                ("{MM}", st.wMonth),
                ("{dd}", st.wDay),
                ("{HH}", st.wHour),
                ("{mm}", st.wMinute),
                ("{ss}", st.wSecond),
            ]
            .into_iter()
            .find_map(|(tok, v)| rest.strip_prefix(tok).map(|a| (v, a)))
            {
                let _ = write!(out, "{val:02}");
                rest = after;
            } else {
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
        out.push('.');
        out.push_str(self.image_format.as_str());
        out
    }
}

fn parse_bool(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn parse_finite_f32(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

fn format_width(w: f32) -> String {
    let s = format!("{w:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_widths_round_trip_and_clamp_in_ini() {
        let mut cfg = AppConfig::default();
        cfg.tool_widths.set(ToolKind::Pen, 2.5);
        cfg.tool_widths.set(ToolKind::Highlighter, 11.25);
        cfg.tool_widths.set(ToolKind::Mosaic, 42.0);
        cfg.tool_widths.set(ToolKind::Text, 30.0);
        cfg.tool_widths.set(ToolKind::StepNumber, 22.0);
        cfg.tool_widths.set(ToolKind::Eraser, 26.0);

        let ini = cfg.to_ini();
        let mut loaded = AppConfig::default();
        loaded.apply_ini(&ini);
        assert_eq!(loaded.tool_widths, cfg.tool_widths);

        loaded.apply_ini("[tool_widths]\nstroke=999\nmosaic=-5\nhighlighter=NaN\n");
        assert_eq!(loaded.tool_widths.stroke, 24.0);
        assert_eq!(loaded.tool_widths.mosaic, 6.0);
        assert_eq!(loaded.tool_widths.highlighter, 11.25);
    }

    #[test]
    fn shape_draw_mode_round_trips_in_ini() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.shape_draw_mode, ShapeDrawMode::Click);
        cfg.shape_draw_mode = ShapeDrawMode::Drag;
        let ini = cfg.to_ini();
        let mut loaded = AppConfig::default();
        loaded.apply_ini(&ini);
        assert_eq!(loaded.shape_draw_mode, ShapeDrawMode::Drag);
    }
}
