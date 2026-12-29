use crate::sys::window::ModifiersState;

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
    ResetStep,
}

impl NudgeKeySlot {
    pub const ALL: [Self; 5] = [Self::Up, Self::Down, Self::Left, Self::Right, Self::ResetStep];

    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "锚点向上微调 (1px)",
            Self::Down => "锚点向下微调 (1px)",
            Self::Left => "锚点向左微调 (1px)",
            Self::Right => "锚点向右微调 (1px)",
            Self::ResetStep => "重置序号从 1 / A / a 开始",
        }
    }

    pub fn get(self, cfg: &AppConfig) -> u32 {
        match self {
            Self::Up => cfg.nudge_up_vk,
            Self::Down => cfg.nudge_down_vk,
            Self::Left => cfg.nudge_left_vk,
            Self::Right => cfg.nudge_right_vk,
            Self::ResetStep => cfg.reset_step_vk,
        }
    }

    pub fn set(self, cfg: &mut AppConfig, vk: u32) {
        match self {
            Self::Up => cfg.nudge_up_vk = vk,
            Self::Down => cfg.nudge_down_vk = vk,
            Self::Left => cfg.nudge_left_vk = vk,
            Self::Right => cfg.nudge_right_vk = vk,
            Self::ResetStep => cfg.reset_step_vk = vk,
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
        self.status_message = Some("请按下单个快捷键（如 W/A/S/D/R，Esc 取消）".into());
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
        vk: u32,
        mods: ModifiersState,
        cfg: &mut AppConfig,
        tray: &TrayHotkeyHandle,
    ) -> bool {
        if !self.is_recording() {
            return false;
        }

        if vk == 0x1B {
            // VK_ESCAPE
            self.cancel(cfg, tray);
            return false;
        }

        // Backspace (0x08) / Delete (0x2E) while recording clears the hotkey directly
        if matches!(vk, 0x08 | 0x2E) {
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

        // Ignore lone modifier keys (Shift/Ctrl/Alt/Win + left/right variants)
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
            return false;
        }

        if !is_recordable_vk(vk) {
            return false;
        }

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

pub fn is_recordable_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x41..=0x5A | 0x30..=0x39 | 0x70..=0x7B | 0x20..=0x24 | 0x2C..=0x2E
    )
}
