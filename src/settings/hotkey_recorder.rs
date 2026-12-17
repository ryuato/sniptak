use winit::keyboard::{KeyCode, ModifiersState};

use crate::config::{
    AppConfig, HotkeySpec, MOD_ALT_BIT, MOD_CTRL_BIT, MOD_SHIFT_BIT, MOD_WIN_BIT,
};
use crate::sys::tray_hotkey::{
    HK_CAPTURE, HK_PIN_CLIPBOARD, HK_REPEAT_CAPTURE, HK_TOGGLE_PINS, TrayHotkeyHandle,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeySlot {
    Capture,
    PinClipboard,
    TogglePins,
    RepeatCapture,
}

impl HotkeySlot {
    pub const ALL: [Self; 4] = [
        Self::Capture,
        Self::PinClipboard,
        Self::TogglePins,
        Self::RepeatCapture,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Capture => "立即截图",
            Self::PinClipboard => "剪贴板直贴",
            Self::TogglePins => "隐藏/恢复贴图",
            Self::RepeatCapture => "重复上次选区",
        }
    }

    pub fn hotkey_id(self) -> i32 {
        match self {
            Self::Capture => HK_CAPTURE,
            Self::PinClipboard => HK_PIN_CLIPBOARD,
            Self::TogglePins => HK_TOGGLE_PINS,
            Self::RepeatCapture => HK_REPEAT_CAPTURE,
        }
    }

    pub fn get(self, cfg: &AppConfig) -> HotkeySpec {
        match self {
            Self::Capture => cfg.hotkey_capture,
            Self::PinClipboard => cfg.hotkey_pin_clipboard,
            Self::TogglePins => cfg.hotkey_toggle_pins,
            Self::RepeatCapture => cfg.hotkey_repeat_capture,
        }
    }

    pub fn set(self, cfg: &mut AppConfig, spec: HotkeySpec) {
        match self {
            Self::Capture => cfg.hotkey_capture = spec,
            Self::PinClipboard => cfg.hotkey_pin_clipboard = spec,
            Self::TogglePins => cfg.hotkey_toggle_pins = spec,
            Self::RepeatCapture => cfg.hotkey_repeat_capture = spec,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NudgeKeySlot {
    Up,
    Down,
    Left,
    Right,
}

impl NudgeKeySlot {
    pub const ALL: [Self; 4] = [Self::Up, Self::Down, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "锚点向上微调 (1px)",
            Self::Down => "锚点向下微调 (1px)",
            Self::Left => "锚点向左微调 (1px)",
            Self::Right => "锚点向右微调 (1px)",
        }
    }

    pub fn get(self, cfg: &AppConfig) -> u32 {
        match self {
            Self::Up => cfg.nudge_up_vk,
            Self::Down => cfg.nudge_down_vk,
            Self::Left => cfg.nudge_left_vk,
            Self::Right => cfg.nudge_right_vk,
        }
    }

    pub fn set(self, cfg: &mut AppConfig, vk: u32) {
        match self {
            Self::Up => cfg.nudge_up_vk = vk,
            Self::Down => cfg.nudge_down_vk = vk,
            Self::Left => cfg.nudge_left_vk = vk,
            Self::Right => cfg.nudge_right_vk = vk,
        }
    }
}

#[derive(Debug, Default)]
pub struct HotkeyRecorder {
    pub active_slot: Option<HotkeySlot>,
    pub active_nudge: Option<NudgeKeySlot>,
    pub conflict_slot: Option<HotkeySlot>,
    pub conflict_nudge: Option<NudgeKeySlot>,
    pub status_message: Option<String>,
}

impl HotkeyRecorder {
    pub fn is_recording(&self) -> bool {
        self.active_slot.is_some() || self.active_nudge.is_some()
    }

    pub fn begin(&mut self, slot: HotkeySlot, tray: &TrayHotkeyHandle) {
        tray.unregister_all_hotkeys();
        self.active_slot = Some(slot);
        self.active_nudge = None;
        self.conflict_slot = None;
        self.conflict_nudge = None;
        self.status_message = Some("请按下新全局快捷键（Esc 取消）".into());
    }

    pub fn begin_nudge(&mut self, slot: NudgeKeySlot, tray: &TrayHotkeyHandle) {
        tray.unregister_all_hotkeys();
        self.active_slot = None;
        self.active_nudge = Some(slot);
        self.conflict_slot = None;
        self.conflict_nudge = None;
        self.status_message = Some("请按下单个微调键（如 W/A/S/D，Esc 取消）".into());
    }

    pub fn cancel(&mut self, cfg: &AppConfig, tray: &TrayHotkeyHandle) {
        self.active_slot = None;
        self.active_nudge = None;
        self.conflict_slot = None;
        self.conflict_nudge = None;
        self.status_message = None;
        tray.apply_all_hotkeys(cfg);
    }

    /// Processes a pressed key while recording. Returns `true` if config changed.
    pub fn on_key_pressed(
        &mut self,
        code: KeyCode,
        mods: ModifiersState,
        cfg: &mut AppConfig,
        tray: &TrayHotkeyHandle,
    ) -> bool {
        if !self.is_recording() {
            return false;
        }

        if code == KeyCode::Escape {
            self.cancel(cfg, tray);
            return false;
        }

        // Backspace / Delete while recording clears the hotkey directly
        if matches!(code, KeyCode::Backspace | KeyCode::Delete) {
            if let Some(nudge_slot) = self.active_nudge {
                nudge_slot.set(cfg, 0);
                self.active_nudge = None;
                self.conflict_nudge = None;
                self.status_message = None;
                tray.apply_all_hotkeys(cfg);
                return true;
            }
            if let Some(slot) = self.active_slot {
                slot.set(cfg, HotkeySpec::new(0, 0));
                self.active_slot = None;
                self.conflict_slot = None;
                self.status_message = None;
                tray.apply_all_hotkeys(cfg);
                return true;
            }
        }

        // Ignore lone modifier keys
        if matches!(
            code,
            KeyCode::ControlLeft
                | KeyCode::ControlRight
                | KeyCode::AltLeft
                | KeyCode::AltRight
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
                | KeyCode::SuperLeft
                | KeyCode::SuperRight
        ) {
            return false;
        }

        let Some(vk) = keycode_to_vk(code) else {
            return false;
        };

        // Recording a local anchor nudge key (single VK): swap if already bound to another direction
        if let Some(nudge_slot) = self.active_nudge {
            let swapped_with = NudgeKeySlot::ALL
                .into_iter()
                .find(|&other| other != nudge_slot && other.get(cfg) == vk);
            if let Some(other) = swapped_with {
                let old_vk = nudge_slot.get(cfg);
                other.set(cfg, old_vk);
                self.status_message = Some(format!("已与「{}」对调按键", other.label()));
            } else {
                self.status_message = None;
            }
            nudge_slot.set(cfg, vk);
            self.active_nudge = None;
            self.conflict_nudge = None;
            tray.apply_all_hotkeys(cfg);
            return true;
        }

        let Some(slot) = self.active_slot else {
            return false;
        };

        let mut mod_bits = 0u32;
        if mods.control_key() {
            mod_bits |= MOD_CTRL_BIT;
        }
        if mods.alt_key() {
            mod_bits |= MOD_ALT_BIT;
        }
        if mods.shift_key() {
            mod_bits |= MOD_SHIFT_BIT;
        }
        if mods.super_key() {
            mod_bits |= MOD_WIN_BIT;
        }

        let candidate = HotkeySpec::new(mod_bits, vk);
        let swapped_with = HotkeySlot::ALL
            .into_iter()
            .find(|&other| other != slot && other.get(cfg) == candidate);

        // Synchronously test registration with Windows RegisterHotKey
        if tray.register_hotkey(slot.hotkey_id(), candidate) {
            if let Some(other) = swapped_with {
                let old_spec = slot.get(cfg);
                other.set(cfg, old_spec);
                self.status_message = Some(format!("已与「{}」对调快捷键", other.label()));
            } else {
                self.status_message = None;
            }
            slot.set(cfg, candidate);
            self.active_slot = None;
            self.conflict_slot = None;
            tray.apply_all_hotkeys(cfg);
            true
        } else {
            self.conflict_slot = Some(slot);
            self.active_slot = None;
            self.status_message = Some(format!(
                "快捷键 {} 已被其他程序占用，已回滚",
                candidate.format_display()
            ));
            tray.apply_all_hotkeys(cfg);
            false
        }
    }
}

pub fn keycode_to_vk(code: KeyCode) -> Option<u32> {
    const TABLE: &[(KeyCode, u32)] = &[
        (KeyCode::KeyA, 0x41), (KeyCode::KeyB, 0x42), (KeyCode::KeyC, 0x43), (KeyCode::KeyD, 0x44),
        (KeyCode::KeyE, 0x45), (KeyCode::KeyF, 0x46), (KeyCode::KeyG, 0x47), (KeyCode::KeyH, 0x48),
        (KeyCode::KeyI, 0x49), (KeyCode::KeyJ, 0x4A), (KeyCode::KeyK, 0x4B), (KeyCode::KeyL, 0x4C),
        (KeyCode::KeyM, 0x4D), (KeyCode::KeyN, 0x4E), (KeyCode::KeyO, 0x4F), (KeyCode::KeyP, 0x50),
        (KeyCode::KeyQ, 0x51), (KeyCode::KeyR, 0x52), (KeyCode::KeyS, 0x53), (KeyCode::KeyT, 0x54),
        (KeyCode::KeyU, 0x55), (KeyCode::KeyV, 0x56), (KeyCode::KeyW, 0x57), (KeyCode::KeyX, 0x58),
        (KeyCode::KeyY, 0x59), (KeyCode::KeyZ, 0x5A),
        (KeyCode::Digit0, 0x30), (KeyCode::Digit1, 0x31), (KeyCode::Digit2, 0x32), (KeyCode::Digit3, 0x33),
        (KeyCode::Digit4, 0x34), (KeyCode::Digit5, 0x35), (KeyCode::Digit6, 0x36), (KeyCode::Digit7, 0x37),
        (KeyCode::Digit8, 0x38), (KeyCode::Digit9, 0x39),
        (KeyCode::F1, 0x70), (KeyCode::F2, 0x71), (KeyCode::F3, 0x72), (KeyCode::F4, 0x73),
        (KeyCode::F5, 0x74), (KeyCode::F6, 0x75), (KeyCode::F7, 0x76), (KeyCode::F8, 0x77),
        (KeyCode::F9, 0x78), (KeyCode::F10, 0x79), (KeyCode::F11, 0x7A), (KeyCode::F12, 0x7B),
        (KeyCode::PrintScreen, 0x2C), (KeyCode::Insert, 0x2D), (KeyCode::Delete, 0x2E),
        (KeyCode::Home, 0x24), (KeyCode::End, 0x23), (KeyCode::PageUp, 0x21),
        (KeyCode::PageDown, 0x22), (KeyCode::Space, 0x20),
    ];
    TABLE.iter().find(|&&(k, _)| k == code).map(|&(_, vk)| vk)
}
