use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW,
    GetCursorPos, GetMessageW, HICON, IMAGE_ICON, KillTimer, LR_DEFAULTCOLOR, LoadImageW,
    MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG,
    MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SendMessageW, SetForegroundWindow, SetTimer, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCSTR, PCWSTR, w};
use crate::sys::window::EventLoopProxy;

use crate::config::{AppConfig, DelayPreset, HotkeySpec, ThemeMode};
use crate::event::AppEvent;

const TRAY_CLASS_NAME: PCWSTR = w!("SniptakTrayMsgWnd");
const MUTEX_NAME: PCWSTR = w!("Local\\SniptakSingleInstanceMutex");

pub const HK_CAPTURE: i32 = 1;
pub const HK_PIN_CLIPBOARD: i32 = 3;
pub const HK_TOGGLE_PINS: i32 = 4;
pub const HK_REPEAT_CAPTURE: i32 = 5;

const WM_TRAY_ICON: u32 = WM_APP + 1;
const WM_SYNC_UNREGISTER_ALL: u32 = WM_APP + 2;
const WM_SYNC_REGISTER_ONE: u32 = WM_APP + 3;
const WM_SYNC_SHUTDOWN: u32 = WM_APP + 4;
const WM_WAKE_INSTANCE: u32 = WM_APP + 5;
const WM_SHOW_BALLOON: u32 = WM_APP + 6;
const TIMER_RETRY_TRAY: usize = 1;

const CMD_CAPTURE: usize = 1001;
const CMD_REPEAT: usize = 1004;
const CMD_PIN_CLIPBOARD: usize = 1005;
const CMD_TOGGLE_PINS: usize = 1006;
const CMD_RESTORE_CLOSED: usize = 1007;
const CMD_SETTINGS: usize = 1008;
const CMD_QUIT: usize = 1009;
const CMD_RESTORE_CLICK_THROUGH: usize = 1010;
const CMD_DELAY_OFF: usize = 1011;
const CMD_DELAY_3S: usize = 1012;
const CMD_DELAY_5S: usize = 1013;
const CMD_DELAY_CUSTOM: usize = 1014;

pub struct SingleInstanceGuard {
    _handle: HANDLE,
}

/// Ensures only one instance runs. If another instance exists, wakes it and returns `None`.
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    unsafe {
        let handle = CreateMutexW(None, false, MUTEX_NAME).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(TRAY_CLASS_NAME, None)
                && !existing.0.is_null()
            {
                let _ = PostMessageW(Some(existing), WM_WAKE_INSTANCE, WPARAM(0), LPARAM(0));
            }
            return None;
        }
        Some(SingleInstanceGuard { _handle: handle })
    }
}

struct SharedTrayState {
    proxy: EventLoopProxy<AppEvent>,
    balloon_payload: Mutex<Option<(String, String)>>,
    hotkey_register_req: Mutex<Option<(i32, HotkeySpec)>>,
    total_pins: AtomicUsize,
    hidden_pins: AtomicUsize,
    click_through_pins: AtomicUsize,
    theme_mode: AtomicUsize,
    delay_enabled: AtomicBool,
    delay_preset: AtomicUsize,
    delay_custom_secs: AtomicUsize,
    tray_icon_raw: isize,
    wm_taskbar_created: u32,
    tray_retry_left: AtomicUsize,
}

static TRAY_STATE: OnceLock<Arc<SharedTrayState>> = OnceLock::new();

#[derive(Clone)]
pub struct TrayHotkeyHandle {
    hwnd_raw: isize,
}

impl TrayHotkeyHandle {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd_raw as *mut _)
    }

    /// Synchronously unregister all global hotkeys (call before recording a new hotkey).
    pub fn unregister_all_hotkeys(&self) {
        unsafe {
            let _ = SendMessageW(self.hwnd(), WM_SYNC_UNREGISTER_ALL, Some(WPARAM(0)), Some(LPARAM(0)));
        }
    }

    /// Synchronously register a single hotkey. Returns `true` if registration succeeded (no conflict).
    pub fn register_hotkey(&self, id: i32, spec: HotkeySpec) -> bool {
        if spec.is_empty() {
            return true;
        }
        if let Some(state) = TRAY_STATE.get() {
            if let Ok(mut slot) = state.hotkey_register_req.lock() {
                *slot = Some((id, spec));
            }
            let res = unsafe {
                SendMessageW(self.hwnd(), WM_SYNC_REGISTER_ONE, Some(WPARAM(0)), Some(LPARAM(0)))
            };
            res.0 != 0
        } else {
            false
        }
    }

    /// Synchronously re-register all configured hotkeys.
    pub fn apply_all_hotkeys(&self, cfg: &AppConfig) {
        self.unregister_all_hotkeys();
        let _ = self.register_hotkey(HK_CAPTURE, cfg.hotkey_capture);
        let _ = self.register_hotkey(HK_PIN_CLIPBOARD, cfg.hotkey_pin_clipboard);
        let _ = self.register_hotkey(HK_TOGGLE_PINS, cfg.hotkey_toggle_pins);
        let _ = self.register_hotkey(HK_REPEAT_CAPTURE, cfg.hotkey_repeat_capture);
    }

    pub fn update_pin_counts(&self, total: usize, hidden: usize, click_through: usize) {
        if let Some(state) = TRAY_STATE.get() {
            state.total_pins.store(total, Ordering::Relaxed);
            state.hidden_pins.store(hidden, Ordering::Relaxed);
            state.click_through_pins.store(click_through, Ordering::Relaxed);
        }
    }

    pub fn set_theme_mode(&self, mode: ThemeMode) {
        if let Some(state) = TRAY_STATE.get() {
            state.theme_mode.store(theme_mode_to_usize(mode), Ordering::Relaxed);
        }
        apply_win32_menu_theme(mode);
    }

    pub fn update_delay_config(&self, enabled: bool, preset: DelayPreset, custom_secs: u8) {
        if let Some(state) = TRAY_STATE.get() {
            state.delay_enabled.store(enabled, Ordering::Relaxed);
            state.delay_preset.store(delay_preset_to_usize(preset), Ordering::Relaxed);
            state.delay_custom_secs.store(custom_secs as usize, Ordering::Relaxed);
        }
    }

    pub fn show_balloon(&self, title: &str, body: &str) {
        if let Some(state) = TRAY_STATE.get()
            && let Ok(mut slot) = state.balloon_payload.lock()
        {
            *slot = Some((title.to_string(), body.to_string()));
            unsafe {
                let _ = PostMessageW(Some(self.hwnd()), WM_SHOW_BALLOON, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn shutdown(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_SYNC_SHUTDOWN, WPARAM(0), LPARAM(0));
        }
    }
}

/// Spawns the dedicated background Win32 message thread for tray icon + global hotkeys.
pub fn spawn_tray_hotkey_thread(
    proxy: EventLoopProxy<AppEvent>,
    initial_cfg: AppConfig,
) -> TrayHotkeyHandle {
    let (tx, rx) = std::sync::mpsc::channel::<isize>();

    thread::Builder::new()
        .name("sniptak-tray".into())
        .spawn(move || {
            unsafe {
                let hinstance = GetModuleHandleW(None).unwrap_or_default();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(tray_wnd_proc),
                    hInstance: hinstance.into(),
                    lpszClassName: TRAY_CLASS_NAME,
                    ..Default::default()
                };
                RegisterClassW(&wc);

                let icon = create_tray_icon();
                let wm_taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
                let _ = TRAY_STATE.set(Arc::new(SharedTrayState {
                    proxy,
                    balloon_payload: Mutex::new(None),
                    hotkey_register_req: Mutex::new(None),
                    total_pins: AtomicUsize::new(0),
                    hidden_pins: AtomicUsize::new(0),
                    click_through_pins: AtomicUsize::new(0),
                    theme_mode: AtomicUsize::new(theme_mode_to_usize(initial_cfg.theme_mode)),
                    delay_enabled: AtomicBool::new(initial_cfg.delay_enabled),
                    delay_preset: AtomicUsize::new(delay_preset_to_usize(initial_cfg.delay_preset)),
                    delay_custom_secs: AtomicUsize::new(initial_cfg.delay_custom_secs as usize),
                    tray_icon_raw: icon.0 as isize,
                    wm_taskbar_created,
                    tray_retry_left: AtomicUsize::new(60),
                }));
                apply_win32_menu_theme(initial_cfg.theme_mode);

                // Invisible top-level tool window (NOT HWND_MESSAGE) so we receive
                // Shell's `TaskbarCreated` broadcast when explorer.exe starts/restarts.
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    TRAY_CLASS_NAME,
                    w!("Sniptak"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
                .unwrap_or_default();

                // Allow broadcasts/messages from medium-IL explorer.exe or normal instances
                // when running elevated (admin autostart).
                if wm_taskbar_created != 0 {
                    let _ = ChangeWindowMessageFilterEx(hwnd, wm_taskbar_created, MSGFLT_ALLOW, None);
                }
                let _ = ChangeWindowMessageFilterEx(hwnd, WM_WAKE_INSTANCE, MSGFLT_ALLOW, None);

                if !add_tray_icon(hwnd, icon) {
                    let _ = SetTimer(Some(hwnd), TIMER_RETRY_TRAY, 1000, None);
                }
                register_hotkey_direct(hwnd, HK_CAPTURE, initial_cfg.hotkey_capture);
                register_hotkey_direct(hwnd, HK_PIN_CLIPBOARD, initial_cfg.hotkey_pin_clipboard);
                register_hotkey_direct(hwnd, HK_TOGGLE_PINS, initial_cfg.hotkey_toggle_pins);
                register_hotkey_direct(hwnd, HK_REPEAT_CAPTURE, initial_cfg.hotkey_repeat_capture);

                let _ = tx.send(hwnd.0 as isize);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                unregister_all_direct(hwnd);
                remove_tray_icon(hwnd);
                let _ = DestroyIcon(icon);
            }
        })
        .expect("spawn tray thread");

    let hwnd_raw = rx.recv().unwrap_or(0);
    TrayHotkeyHandle { hwnd_raw }
}

unsafe fn register_hotkey_direct(hwnd: HWND, id: i32, spec: HotkeySpec) -> bool {
    if spec.is_empty() {
        return true;
    }
    let mods = HOT_KEY_MODIFIERS(spec.modifiers) | MOD_NOREPEAT;
    unsafe { RegisterHotKey(Some(hwnd), id, mods, spec.vk).is_ok() }
}

unsafe fn unregister_all_direct(hwnd: HWND) {
    for id in [HK_CAPTURE, HK_PIN_CLIPBOARD, HK_TOGGLE_PINS, HK_REPEAT_CAPTURE] {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
    }
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) -> bool {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    write_wide_slice(
        &mut nid.szTip,
        concat!("Sniptak v", env!("CARGO_PKG_VERSION"), " (左键截图 / 右键菜单)"),
    );
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe fn show_tray_balloon(hwnd: HWND, title: &str, body: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    write_wide_slice(&mut nid.szInfoTitle, title);
    write_wide_slice(&mut nid.szInfo, body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn write_wide_slice(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let max_len = dst.len().saturating_sub(1);
    for (slot, ch) in dst.iter_mut().take(max_len).zip(text.encode_utf16()) {
        *slot = ch;
    }
}

/// Loads the embedded 32x32 application icon (resource ID 1) generated at build time.
unsafe fn create_tray_icon() -> HICON {
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return HICON::default();
        };
        let res_id = PCWSTR(std::ptr::without_provenance(1));
        LoadImageW(Some(hinst.into()), res_id, IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    let (total_pins, hidden_pins, click_through_pins, theme_mode, delay_enabled, delay_preset, delay_custom_secs) = TRAY_STATE
        .get()
        .map(|s| {
            (
                s.total_pins.load(Ordering::Relaxed),
                s.hidden_pins.load(Ordering::Relaxed),
                s.click_through_pins.load(Ordering::Relaxed),
                usize_to_theme_mode(s.theme_mode.load(Ordering::Relaxed)),
                s.delay_enabled.load(Ordering::Relaxed),
                usize_to_delay_preset(s.delay_preset.load(Ordering::Relaxed)),
                s.delay_custom_secs.load(Ordering::Relaxed),
            )
        })
        .unwrap_or((0, 0, 0, ThemeMode::System, false, DelayPreset::Sec3, 10));

    apply_win32_menu_theme(theme_mode);

    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_CAPTURE, w!("立即截图"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_REPEAT, w!("重复上次选区"));

        if let Ok(delay_menu) = CreatePopupMenu() {
            let off_flags = if !delay_enabled { MF_STRING | MF_CHECKED } else { MF_STRING };
            let s3_flags = if delay_enabled && delay_preset == DelayPreset::Sec3 { MF_STRING | MF_CHECKED } else { MF_STRING };
            let s5_flags = if delay_enabled && delay_preset == DelayPreset::Sec5 { MF_STRING | MF_CHECKED } else { MF_STRING };
            let sc_flags = if delay_enabled && delay_preset == DelayPreset::Custom { MF_STRING | MF_CHECKED } else { MF_STRING };

            let _ = AppendMenuW(delay_menu, off_flags, CMD_DELAY_OFF, w!("关闭"));
            let _ = AppendMenuW(delay_menu, s3_flags, CMD_DELAY_3S, w!("3 秒"));
            let _ = AppendMenuW(delay_menu, s5_flags, CMD_DELAY_5S, w!("5 秒"));
            let custom_label = format!("自定义 ({delay_custom_secs}秒)");
            let custom_wide: Vec<u16> = custom_label.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(delay_menu, sc_flags, CMD_DELAY_CUSTOM, PCWSTR(custom_wide.as_ptr()));

            let delay_title = if delay_enabled {
                let secs = match delay_preset {
                    DelayPreset::Sec3 => 3,
                    DelayPreset::Sec5 => 5,
                    DelayPreset::Custom => delay_custom_secs,
                };
                format!("延迟截图 ({secs}秒)")
            } else {
                "延迟截图 (关)".to_string()
            };
            let title_wide: Vec<u16> = delay_title.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(menu, MF_POPUP, delay_menu.0 as usize, PCWSTR(title_wide.as_ptr()));
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_PIN_CLIPBOARD, w!("剪贴板直贴"));

        let (toggle_label, toggle_flags) = if hidden_pins > 0 {
            (format!("恢复所有贴图 ({hidden_pins}张)"), MF_STRING)
        } else if total_pins > 0 {
            (format!("隐藏所有贴图 ({total_pins}张)"), MF_STRING)
        } else {
            ("隐藏所有贴图".to_string(), MF_STRING | MF_GRAYED)
        };
        let toggle_wide: Vec<u16> = toggle_label.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = AppendMenuW(menu, toggle_flags, CMD_TOGGLE_PINS, PCWSTR(toggle_wide.as_ptr()));

        if click_through_pins > 0 {
            let ct_label = format!("取消鼠标穿透 ({click_through_pins}张)");
            let ct_wide: Vec<u16> = ct_label.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_RESTORE_CLICK_THROUGH,
                PCWSTR(ct_wide.as_ptr()),
            );
        }

        let _ = AppendMenuW(menu, MF_STRING, CMD_RESTORE_CLOSED, w!("恢复刚关闭的截图/贴图"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, w!("设置..."));
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("退出 Sniptak"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let emit = |ev: AppEvent| {
        if let Some(state) = TRAY_STATE.get() {
            let _ = state.proxy.send_event(ev);
        }
    };

    if let Some(state) = TRAY_STATE.get()
        && state.wm_taskbar_created != 0
        && msg == state.wm_taskbar_created
    {
        let icon = HICON(state.tray_icon_raw as *mut _);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_RETRY_TRAY);
            if !add_tray_icon(hwnd, icon) {
                state.tray_retry_left.store(30, Ordering::Relaxed);
                let _ = SetTimer(Some(hwnd), TIMER_RETRY_TRAY, 1000, None);
            }
        }
        return LRESULT(0);
    }

    match msg {
        WM_TIMER if wparam.0 == TIMER_RETRY_TRAY => {
            if let Some(state) = TRAY_STATE.get() {
                let icon = HICON(state.tray_icon_raw as *mut _);
                let ok = unsafe { add_tray_icon(hwnd, icon) };
                let left = state.tray_retry_left.fetch_sub(1, Ordering::Relaxed);
                if ok || left <= 1 {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_RETRY_TRAY);
                    }
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HK_CAPTURE => emit(AppEvent::StartCapture),
                HK_PIN_CLIPBOARD => emit(AppEvent::PinClipboard),
                HK_TOGGLE_PINS => emit(AppEvent::ToggleAllPins),
                HK_REPEAT_CAPTURE => emit(AppEvent::RepeatLastCapture),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_LBUTTONUP {
                emit(AppEvent::StartCapture);
            } else if event == WM_RBUTTONUP {
                unsafe { show_context_menu(hwnd) };
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                CMD_CAPTURE => emit(AppEvent::StartCapture),
                CMD_REPEAT => emit(AppEvent::RepeatLastCapture),
                CMD_DELAY_OFF => emit(AppEvent::SetDelayConfig { enabled: false, preset: None }),
                CMD_DELAY_3S => emit(AppEvent::SetDelayConfig { enabled: true, preset: Some(DelayPreset::Sec3) }),
                CMD_DELAY_5S => emit(AppEvent::SetDelayConfig { enabled: true, preset: Some(DelayPreset::Sec5) }),
                CMD_DELAY_CUSTOM => emit(AppEvent::SetDelayConfig { enabled: true, preset: Some(DelayPreset::Custom) }),
                CMD_PIN_CLIPBOARD => emit(AppEvent::PinClipboard),
                CMD_TOGGLE_PINS => emit(AppEvent::ToggleAllPins),
                CMD_RESTORE_CLICK_THROUGH => emit(AppEvent::RestoreClickThroughPins),
                CMD_RESTORE_CLOSED => emit(AppEvent::RestoreLastClosed),
                CMD_SETTINGS => emit(AppEvent::OpenSettings),
                CMD_QUIT => emit(AppEvent::Quit),
                _ => {}
            }
            LRESULT(0)
        }
        WM_WAKE_INSTANCE => {
            emit(AppEvent::StartCapture);
            LRESULT(0)
        }
        WM_SYNC_UNREGISTER_ALL => {
            unsafe { unregister_all_direct(hwnd) };
            LRESULT(1)
        }
        WM_SYNC_REGISTER_ONE => {
            let mut ok = false;
            if let Some(state) = TRAY_STATE.get()
                && let Ok(mut slot) = state.hotkey_register_req.lock()
                && let Some((id, spec)) = slot.take()
            {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), id);
                    ok = register_hotkey_direct(hwnd, id, spec);
                }
            }
            LRESULT(if ok { 1 } else { 0 })
        }
        WM_SHOW_BALLOON => {
            if let Some(state) = TRAY_STATE.get()
                && let Ok(mut slot) = state.balloon_payload.lock()
                && let Some((title, body)) = slot.take()
            {
                unsafe { show_tray_balloon(hwnd, &title, &body) };
            }
            LRESULT(0)
        }
        WM_SYNC_SHUTDOWN => {
            unsafe {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn theme_mode_to_usize(mode: ThemeMode) -> usize {
    match mode {
        ThemeMode::System => 0,
        ThemeMode::Light => 1,
        ThemeMode::Dark => 2,
    }
}

fn usize_to_theme_mode(v: usize) -> ThemeMode {
    match v {
        1 => ThemeMode::Light,
        2 => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

fn delay_preset_to_usize(preset: DelayPreset) -> usize {
    match preset {
        DelayPreset::Sec3 => 0,
        DelayPreset::Sec5 => 1,
        DelayPreset::Custom => 2,
    }
}

fn usize_to_delay_preset(v: usize) -> DelayPreset {
    match v {
        1 => DelayPreset::Sec5,
        2 => DelayPreset::Custom,
        _ => DelayPreset::Sec3,
    }
}

/// Applies Win10 1903+ / Win11 dark, light, or system theme to native Win32 popup menus.
pub fn apply_win32_menu_theme(mode: ThemeMode) {
    // uxtheme.dll ordinals: 135 = SetPreferredAppMode, 136 = FlushMenuThemes
    // PreferredAppMode: 1 = AllowDark (follow system), 2 = ForceDark, 3 = ForceLight
    let pref: i32 = match mode {
        ThemeMode::System => 1,
        ThemeMode::Dark => 2,
        ThemeMode::Light => 3,
    };
    unsafe {
        let Ok(uxtheme) = LoadLibraryW(w!("uxtheme.dll")) else {
            return;
        };
        if let Some(f) = GetProcAddress(uxtheme, PCSTR(135usize as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            let _ = set_mode(pref);
        }
        if let Some(f) = GetProcAddress(uxtheme, PCSTR(136usize as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}
