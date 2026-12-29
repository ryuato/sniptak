use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_BITFIELDS, BITMAPINFO, BITMAPV5HEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, InvalidateRect, ScreenToClient, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, GCS_COMPSTR, GCS_RESULTSTR, HIMC,
    IACE_DEFAULT, IME_COMPOSITION_STRING, ImmAssociateContextEx, ImmGetCompositionStringW,
    ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetWindowLongW, GetWindowRect,
    GWL_EXSTYLE, GWL_STYLE, HCURSOR, HICON, HTCAPTION, HTCLIENT, HWND_MESSAGE, HWND_TOPMOST,
    ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, LoadCursorW, MINMAXINFO, MSG, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SendMessageW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CHAR, WM_CLOSE, WM_DPICHANGED,
    WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const WM_APP_USER_EVENT: u32 = WM_APP + 1;
const WINDOW_CLASS: PCWSTR = w!("SniptakNativeWindow");
const MSG_WINDOW_CLASS: PCWSTR = w!("SniptakMsgWindow");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub isize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhysicalPosition {
    pub x: i32,
    pub y: i32,
}

impl PhysicalPosition {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhysicalSize {
    pub width: u32,
    pub height: u32,
}

impl PhysicalSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalSize {
    pub width: f64,
    pub height: f64,
}

impl LogicalSize {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorIcon {
    Default,
    Crosshair,
    Pointer,
    Move,
    Text,
    NwseResize,
    NeswResize,
    NsResize,
    EwResize,
    Blank,
    Custom(isize),
}

pub struct OwnedCursor(HCURSOR);

impl OwnedCursor {
    pub fn icon(&self) -> CursorIcon {
        CursorIcon::Custom(self.0.0 as isize)
    }
}

impl Drop for OwnedCursor {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = DestroyIcon(HICON(self.0.0));
            }
        }
    }
}

/// Creates a native 32-bit ARGB hardware cursor from premultiplied BGRA pixels.
pub fn create_argb_cursor(
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
    pbgra: &[u8],
) -> Option<OwnedCursor> {
    let pixel_bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if width == 0 || height == 0 || pbgra.len() < pixel_bytes {
        return None;
    }
    let header = BITMAPV5HEADER {
        bV5Size: std::mem::size_of::<BITMAPV5HEADER>() as u32,
        bV5Width: width as i32,
        bV5Height: -(height as i32),
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        ..Default::default()
    };
    unsafe {
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(
            None,
            &header as *const BITMAPV5HEADER as *const BITMAPINFO,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
        .ok()?;
        if bits.is_null() {
            let _ = DeleteObject(color_bmp.into());
            return None;
        }
        let dst_slice = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_bytes);
        for (dst, src) in dst_slice.chunks_exact_mut(4).zip(pbgra[..pixel_bytes].chunks_exact(4)) {
            let a = src[3] as u32;
            if a == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                dst.copy_from_slice(src);
            } else {
                dst[0] = ((src[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                dst[1] = ((src[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                dst[2] = ((src[2] as u32 * 255 + a / 2) / a).min(255) as u8;
                dst[3] = a as u8;
            }
        }
        let mask_bmp = CreateBitmap(width as i32, height as i32, 1, 1, None);
        if mask_bmp.0.is_null() {
            let _ = DeleteObject(color_bmp.into());
            return None;
        }
        let info = ICONINFO {
            fIcon: false.into(),
            xHotspot: hotspot_x,
            yHotspot: hotspot_y,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(mask_bmp.into());
        let _ = DeleteObject(color_bmp.into());
        icon.map(|h| OwnedCursor(HCURSOR(h.0)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementState {
    Pressed,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModifiersState(u8);

impl ModifiersState {
    const CTRL: u8 = 1 << 0;
    const ALT: u8 = 1 << 1;
    const SHIFT: u8 = 1 << 2;
    const SUPER: u8 = 1 << 3;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub fn query_current() -> Self {
        unsafe {
            let mut bits = 0u8;
            if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                bits |= Self::CTRL;
            }
            if (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
                bits |= Self::ALT;
            }
            if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
                bits |= Self::SHIFT;
            }
            if ((GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32)) as u16 & 0x8000) != 0
            {
                bits |= Self::SUPER;
            }
            Self(bits)
        }
    }

    pub const fn control_key(self) -> bool {
        (self.0 & Self::CTRL) != 0
    }

    pub const fn alt_key(self) -> bool {
        (self.0 & Self::ALT) != 0
    }

    pub const fn shift_key(self) -> bool {
        (self.0 & Self::SHIFT) != 0
    }

    pub const fn super_key(self) -> bool {
        (self.0 & Self::SUPER) != 0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeyEvent {
    pub vk: u32,
    pub state: ElementState,
    pub repeat: bool,
}

#[derive(Debug, Clone)]
pub enum ImeEvent {
    Preedit(String),
    Commit(String),
}

#[derive(Debug, Clone)]
pub enum WindowEvent {
    RedrawRequested,
    Resized(PhysicalSize),
    ModifiersChanged(ModifiersState),
    CursorMoved { x: f64, y: f64 },
    MouseWheel { delta_lines: f32 },
    MouseInput { state: ElementState, button: MouseButton },
    KeyboardInput(KeyEvent),
    CharInput(char),
    Ime(ImeEvent),
    CloseRequested,
}

pub trait AppHandler<E> {
    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: E);
    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent);
}

#[derive(Clone, Copy)]
enum SizeSpec {
    Physical(PhysicalSize),
    Logical(LogicalSize),
}

pub struct WindowAttributes {
    title: String,
    visible: bool,
    active: bool,
    decorations: bool,
    no_redirection_bitmap: bool,
    skip_taskbar: bool,
    always_on_top: bool,
    resizable: bool,
    inner_size: Option<SizeSpec>,
    min_inner_size: Option<LogicalSize>,
    max_inner_size: Option<LogicalSize>,
    position: Option<PhysicalPosition>,
}

impl Default for WindowAttributes {
    fn default() -> Self {
        Self {
            title: String::new(),
            visible: true,
            active: true,
            decorations: true,
            no_redirection_bitmap: false,
            skip_taskbar: false,
            always_on_top: false,
            resizable: true,
            inner_size: None,
            min_inner_size: None,
            max_inner_size: None,
            position: None,
        }
    }
}

impl WindowAttributes {
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn with_active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn with_decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    pub fn with_no_redirection_bitmap(mut self, enabled: bool) -> Self {
        self.no_redirection_bitmap = enabled;
        self
    }

    pub fn with_skip_taskbar(mut self, skip: bool) -> Self {
        self.skip_taskbar = skip;
        self
    }

    pub fn with_always_on_top(mut self, topmost: bool) -> Self {
        self.always_on_top = topmost;
        self
    }

    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn with_physical_size(mut self, size: PhysicalSize) -> Self {
        self.inner_size = Some(SizeSpec::Physical(size));
        self
    }

    pub fn with_logical_size(mut self, size: LogicalSize) -> Self {
        self.inner_size = Some(SizeSpec::Logical(size));
        self
    }

    pub fn with_min_inner_size(mut self, size: LogicalSize) -> Self {
        self.min_inner_size = Some(size);
        self
    }

    pub fn with_max_inner_size(mut self, size: LogicalSize) -> Self {
        self.max_inner_size = Some(size);
        self
    }

    pub fn with_position(mut self, pos: PhysicalPosition) -> Self {
        self.position = Some(pos);
        self
    }
}

struct WindowMeta {
    cursor: CursorIcon,
    min_inner_size: Option<LogicalSize>,
    max_inner_size: Option<LogicalSize>,
}

struct LiveDispatch {
    handler_ptr: *mut c_void,
    dispatch_fn: unsafe fn(*mut c_void, &ActiveEventLoop, WindowId, WindowEvent),
    event_loop: ActiveEventLoop,
}

thread_local! {
    static WINDOW_EVENTS: RefCell<VecDeque<(WindowId, WindowEvent)>> = const { RefCell::new(VecDeque::new()) };
    static WINDOW_META: RefCell<HashMap<isize, WindowMeta>> = RefCell::new(HashMap::new());
    static LAST_MODIFIERS: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
    static PENDING_HIGH_SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
    static IN_SIZEMOVE: Cell<bool> = const { Cell::new(false) };
    static IN_DISPATCH: Cell<bool> = const { Cell::new(false) };
    static LIVE_DISPATCH: Cell<Option<LiveDispatch>> = const { Cell::new(None) };
}

pub struct Window {
    hwnd: HWND,
}

impl Window {
    pub fn id(&self) -> WindowId {
        WindowId(self.hwnd.0 as isize)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn scale_factor(&self) -> f64 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
    }

    pub fn inner_size(&self) -> PhysicalSize {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        PhysicalSize {
            width: (rc.right - rc.left).max(0) as u32,
            height: (rc.bottom - rc.top).max(0) as u32,
        }
    }

    pub fn outer_position(&self) -> PhysicalPosition {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        PhysicalPosition { x: rc.left, y: rc.top }
    }

    pub fn set_outer_position(&self, pos: PhysicalPosition) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                pos.x,
                pos.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn request_inner_size_physical(&self, size: PhysicalSize) {
        let (outer_w, outer_h) = adjusted_outer_size(self.hwnd, size.width as i32, size.height as i32);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                outer_w,
                outer_h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn request_inner_size_logical(&self, size: LogicalSize) {
        let s = self.scale_factor();
        let phys = PhysicalSize::new(
            (size.width * s).round().max(1.0) as u32,
            (size.height * s).round().max(1.0) as u32,
        );
        self.request_inner_size_physical(phys);
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn focus_window(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn request_redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn drag_window(&self) {
        unsafe {
            let _ = ReleaseCapture();
            let _ = SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        }
    }

    pub fn set_cursor(&self, cursor: CursorIcon) {
        WINDOW_META.with(|m| {
            if let Some(meta) = m.borrow_mut().get_mut(&(self.hwnd.0 as isize)) {
                meta.cursor = cursor;
            }
        });
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let mut client_pt = pt;
                if ScreenToClient(self.hwnd, &mut client_pt).as_bool() {
                    let mut rc = RECT::default();
                    if GetClientRect(self.hwnd, &mut rc).is_ok()
                        && client_pt.x >= rc.left
                        && client_pt.x < rc.right
                        && client_pt.y >= rc.top
                        && client_pt.y < rc.bottom
                    {
                        apply_hcursor(cursor);
                    }
                }
            }
        }
    }

    pub fn set_ime_allowed(&self, allowed: bool) {
        unsafe {
            let flags = if allowed { IACE_DEFAULT } else { 0 };
            let _ = ImmAssociateContextEx(self.hwnd, HIMC::default(), flags);
        }
    }

    pub fn set_ime_cursor_area(&self, x: i32, y: i32, _w: i32, h: i32) {
        unsafe {
            let himc = ImmGetContext(self.hwnd);
            if himc.0.is_null() {
                return;
            }
            let comp = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: POINT { x, y },
                rcArea: RECT::default(),
            };
            let _ = ImmSetCompositionWindow(himc, &comp);
            let cand = CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_CANDIDATEPOS,
                ptCurrentPos: POINT { x, y: y + h },
                rcArea: RECT::default(),
            };
            let _ = ImmSetCandidateWindow(himc, &cand);
            let _ = ImmReleaseContext(self.hwnd, himc);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        WINDOW_META.with(|m| {
            m.borrow_mut().remove(&(self.hwnd.0 as isize));
        });
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Clone, Copy)]
pub struct ActiveEventLoop;

impl ActiveEventLoop {
    pub fn create_window(&self, attrs: WindowAttributes) -> Result<Window, String> {
        let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| format!("{e}"))? };

        let mut style = if attrs.decorations {
            WS_OVERLAPPEDWINDOW
        } else {
            WS_POPUP
        };
        if !attrs.resizable && attrs.decorations {
            style.0 &= !(0x0004_0000 | 0x0001_0000); // !WS_THICKFRAME & !WS_MAXIMIZEBOX
        }

        let mut ex_style = WINDOW_EX_STYLE(0);
        if attrs.no_redirection_bitmap {
            ex_style |= WS_EX_NOREDIRECTIONBITMAP;
        }
        if attrs.skip_taskbar {
            ex_style |= WS_EX_TOOLWINDOW;
        }
        if attrs.always_on_top {
            ex_style |= WS_EX_TOPMOST;
        }
        if !attrs.active {
            ex_style |= WS_EX_NOACTIVATE;
        }

        let title_wide: Vec<u16> = attrs.title.encode_utf16().chain(std::iter::once(0)).collect();
        let (x, y) = match attrs.position {
            Some(p) => (p.x, p.y),
            None => (CW_USEDEFAULT, CW_USEDEFAULT),
        };
        let (init_w, init_h) = match attrs.inner_size {
            Some(SizeSpec::Physical(s)) => (s.width.max(1) as i32, s.height.max(1) as i32),
            Some(SizeSpec::Logical(s)) => (s.width.round().max(1.0) as i32, s.height.round().max(1.0) as i32),
            None => (CW_USEDEFAULT, CW_USEDEFAULT),
        };

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                WINDOW_CLASS,
                PCWSTR(title_wide.as_ptr()),
                style,
                x,
                y,
                init_w,
                init_h,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW failed: {e}"))?
        };

        WINDOW_META.with(|m| {
            m.borrow_mut().insert(
                hwnd.0 as isize,
                WindowMeta {
                    cursor: CursorIcon::Default,
                    min_inner_size: attrs.min_inner_size,
                    max_inner_size: attrs.max_inner_size,
                },
            );
        });

        let win = Window { hwnd };

        // Apply exact inner size using this window's actual monitor DPI.
        match attrs.inner_size {
            Some(SizeSpec::Physical(s)) => win.request_inner_size_physical(s),
            Some(SizeSpec::Logical(s)) => win.request_inner_size_logical(s),
            None => {}
        }

        if attrs.always_on_top {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }

        // Disable IME by default on non-text windows; capture text editing re-enables it explicitly.
        win.set_ime_allowed(false);

        if attrs.visible {
            win.set_visible(true);
        }

        Ok(win)
    }

    pub fn exit(&self) {
        unsafe {
            PostQuitMessage(0);
        }
    }
}

struct UserEventQueue<E> {
    msg_hwnd: isize,
    queue: Mutex<VecDeque<E>>,
}

pub struct EventLoopProxy<E> {
    inner: Arc<UserEventQueue<E>>,
}

impl<E> Clone for EventLoopProxy<E> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone() }
    }
}

impl<E> EventLoopProxy<E> {
    pub fn send_event(&self, event: E) -> Result<(), ()> {
        {
            let mut q = self.inner.queue.lock().map_err(|_| ())?;
            q.push_back(event);
        }
        unsafe {
            let hwnd = HWND(self.inner.msg_hwnd as *mut c_void);
            PostMessageW(Some(hwnd), WM_APP_USER_EVENT, WPARAM(0), LPARAM(0)).map_err(|_| ())
        }
    }
}

pub struct EventLoop<E> {
    msg_hwnd: HWND,
    user_queue: Arc<UserEventQueue<E>>,
}

impl<E: 'static> EventLoop<E> {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| format!("{e}"))? };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: hinstance.into(),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        let msg_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(msg_window_proc),
            hInstance: hinstance.into(),
            lpszClassName: MSG_WINDOW_CLASS,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&msg_wc);
        }

        let msg_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                MSG_WINDOW_CLASS,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| format!("create message window failed: {e}"))?
        };

        let user_queue = Arc::new(UserEventQueue {
            msg_hwnd: msg_hwnd.0 as isize,
            queue: Mutex::new(VecDeque::new()),
        });

        Ok(Self { msg_hwnd, user_queue })
    }

    pub fn create_proxy(&self) -> EventLoopProxy<E> {
        EventLoopProxy { inner: self.user_queue.clone() }
    }

    pub fn run_app<H: AppHandler<E>>(self, handler: &mut H) {
        unsafe fn dispatch_live<E, H: AppHandler<E>>(
            ptr: *mut c_void,
            el: &ActiveEventLoop,
            wid: WindowId,
            ev: WindowEvent,
        ) {
            let h = unsafe { &mut *(ptr as *mut H) };
            h.window_event(el, wid, ev);
        }

        let active = ActiveEventLoop;
        LIVE_DISPATCH.with(|c| {
            c.set(Some(LiveDispatch {
                handler_ptr: handler as *mut H as *mut c_void,
                dispatch_fn: dispatch_live::<E, H>,
                event_loop: active,
            }));
        });

        let mut msg = MSG::default();
        loop {
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            if msg.hwnd == self.msg_hwnd && msg.message == WM_APP_USER_EVENT {
                self.drain_user_events(handler, &active);
            } else {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            drain_window_events(handler, &active);
            self.drain_user_events(handler, &active);
        }

        LIVE_DISPATCH.with(|c| c.set(None));
        unsafe {
            let _ = DestroyWindow(self.msg_hwnd);
        }
    }

    fn drain_user_events<H: AppHandler<E>>(&self, handler: &mut H, active: &ActiveEventLoop) {
        loop {
            let next = self.user_queue.queue.lock().ok().and_then(|mut q| q.pop_front());
            let Some(ev) = next else { break };
            IN_DISPATCH.with(|f| f.set(true));
            handler.user_event(active, ev);
            IN_DISPATCH.with(|f| f.set(false));
        }
    }
}

fn drain_window_events<E, H: AppHandler<E>>(handler: &mut H, active: &ActiveEventLoop) {
    loop {
        let next = WINDOW_EVENTS.with(|q| q.borrow_mut().pop_front());
        let Some((wid, ev)) = next else { break };
        IN_DISPATCH.with(|f| f.set(true));
        handler.window_event(active, wid, ev);
        IN_DISPATCH.with(|f| f.set(false));
    }
}

fn push_event(hwnd: HWND, event: WindowEvent) {
    let wid = WindowId(hwnd.0 as isize);
    let live = IN_SIZEMOVE.with(|s| s.get()) && !IN_DISPATCH.with(|d| d.get());
    if live && matches!(event, WindowEvent::Resized(_) | WindowEvent::RedrawRequested) {
        if let Some(ld) = LIVE_DISPATCH.with(|c| c.take()) {
            IN_DISPATCH.with(|f| f.set(true));
            unsafe {
                (ld.dispatch_fn)(ld.handler_ptr, &ld.event_loop, wid, event);
            }
            IN_DISPATCH.with(|f| f.set(false));
            LIVE_DISPATCH.with(|c| c.set(Some(ld)));
            return;
        }
    }
    WINDOW_EVENTS.with(|q| q.borrow_mut().push_back((wid, event)));
}

fn sync_modifiers(hwnd: HWND) {
    let now = ModifiersState::query_current();
    let prev = LAST_MODIFIERS.with(|c| c.replace(now));
    if now != prev {
        push_event(hwnd, WindowEvent::ModifiersChanged(now));
    }
}

fn adjusted_outer_size(hwnd: HWND, inner_w: i32, inner_h: i32) -> (i32, i32) {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
        let ex_style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut rc = RECT { left: 0, top: 0, right: inner_w, bottom: inner_h };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi);
        ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
    }
}

fn apply_hcursor(cursor: CursorIcon) {
    unsafe {
        if cursor == CursorIcon::Blank {
            SetCursor(None);
            return;
        }
        if let CursorIcon::Custom(raw) = cursor {
            SetCursor(Some(HCURSOR(raw as *mut c_void)));
            return;
        }
        let id = match cursor {
            CursorIcon::Default => IDC_ARROW,
            CursorIcon::Crosshair => IDC_CROSS,
            CursorIcon::Pointer => IDC_HAND,
            CursorIcon::Move => IDC_SIZEALL,
            CursorIcon::Text => IDC_IBEAM,
            CursorIcon::NwseResize => IDC_SIZENWSE,
            CursorIcon::NeswResize => IDC_SIZENESW,
            CursorIcon::NsResize => IDC_SIZENS,
            CursorIcon::EwResize => IDC_SIZEWE,
            CursorIcon::Blank | CursorIcon::Custom(_) => unreachable!(),
        };
        if let Ok(hcur) = LoadCursorW(None, id) {
            SetCursor(Some(hcur));
        }
    }
}

fn read_ime_string(hwnd: HWND, index: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return None;
        }
        let byte_len = ImmGetCompositionStringW(himc, index, None, 0);
        let res = if byte_len > 0 {
            let mut buf = vec![0u16; (byte_len as usize) / 2];
            let got = ImmGetCompositionStringW(
                himc,
                index,
                Some(buf.as_mut_ptr() as *mut c_void),
                byte_len as u32,
            );
            if got > 0 {
                let n = (got as usize) / 2;
                Some(String::from_utf16_lossy(&buf[..n]))
            } else {
                None
            }
        } else {
            Some(String::new())
        };
        let _ = ImmReleaseContext(hwnd, himc);
        res
    }
}

unsafe extern "system" fn msg_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            push_event(hwnd, WindowEvent::RedrawRequested);
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE => {
            IN_SIZEMOVE.with(|s| s.set(true));
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            IN_SIZEMOVE.with(|s| s.set(false));
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if w > 0 && h > 0 {
                push_event(hwnd, WindowEvent::Resized(PhysicalSize::new(w, h)));
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let (min_sz, max_sz) = WINDOW_META.with(|m| {
                m.borrow()
                    .get(&(hwnd.0 as isize))
                    .map(|meta| (meta.min_inner_size, meta.max_inner_size))
                    .unwrap_or((None, None))
            });
            if min_sz.is_some() || max_sz.is_some() {
                let dpi = unsafe { GetDpiForWindow(hwnd).max(96) } as f64;
                let s = dpi / 96.0;
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                if let Some(min) = min_sz {
                    let (ow, oh) = adjusted_outer_size(
                        hwnd,
                        (min.width * s).round() as i32,
                        (min.height * s).round() as i32,
                    );
                    info.ptMinTrackSize = POINT { x: ow, y: oh };
                }
                if let Some(max) = max_sz {
                    let (ow, oh) = adjusted_outer_size(
                        hwnd,
                        (max.width * s).round() as i32,
                        (max.height * s).round() as i32,
                    );
                    info.ptMaxTrackSize = POINT { x: ow, y: oh };
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DPICHANGED => {
            let rc = unsafe { *(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let cur = WINDOW_META.with(|m| {
                    m.borrow()
                        .get(&(hwnd.0 as isize))
                        .map(|meta| meta.cursor)
                        .unwrap_or(CursorIcon::Default)
                });
                apply_hcursor(cur);
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 as i16) as f64;
            let y = ((lparam.0 >> 16) as i16) as f64;
            push_event(hwnd, WindowEvent::CursorMoved { x, y });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            sync_modifiers(hwnd);
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            push_event(hwnd, WindowEvent::MouseWheel { delta_lines: delta });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            sync_modifiers(hwnd);
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left },
            );
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left },
            );
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            sync_modifiers(hwnd);
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right },
            );
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Right },
            );
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Middle },
            );
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            push_event(
                hwnd,
                WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Middle },
            );
            LRESULT(0)
        }
        WM_SETFOCUS => {
            sync_modifiers(hwnd);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            sync_modifiers(hwnd);
            let vk = wparam.0 as u32;
            let repeat = (lparam.0 & (1 << 30)) != 0;
            push_event(
                hwnd,
                WindowEvent::KeyboardInput(KeyEvent { vk, state: ElementState::Pressed, repeat }),
            );
            if msg == WM_SYSKEYDOWN {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            } else {
                LRESULT(0)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            sync_modifiers(hwnd);
            let vk = wparam.0 as u32;
            push_event(
                hwnd,
                WindowEvent::KeyboardInput(KeyEvent {
                    vk,
                    state: ElementState::Released,
                    repeat: false,
                }),
            );
            if msg == WM_SYSKEYUP {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            } else {
                LRESULT(0)
            }
        }
        WM_CHAR => {
            let code = wparam.0 as u16;
            if (0xD800..=0xDBFF).contains(&code) {
                PENDING_HIGH_SURROGATE.with(|c| c.set(Some(code)));
            } else if (0xDC00..=0xDFFF).contains(&code) {
                if let Some(high) = PENDING_HIGH_SURROGATE.with(|c| c.take()) {
                    let cp = 0x10000 + (((high as u32 - 0xD800) << 10) | (code as u32 - 0xDC00));
                    if let Some(ch) = char::from_u32(cp) {
                        push_event(hwnd, WindowEvent::CharInput(ch));
                    }
                }
            } else {
                PENDING_HIGH_SURROGATE.with(|c| c.set(None));
                if let Some(ch) = char::from_u32(code as u32)
                    && !ch.is_control()
                {
                    push_event(hwnd, WindowEvent::CharInput(ch));
                }
            }
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            let flags = lparam.0 as u32;
            if (flags & GCS_RESULTSTR.0) != 0
                && let Some(text) = read_ime_string(hwnd, GCS_RESULTSTR)
                && !text.is_empty()
            {
                push_event(hwnd, WindowEvent::Ime(ImeEvent::Commit(text)));
            }
            if (flags & GCS_COMPSTR.0) != 0
                && let Some(text) = read_ime_string(hwnd, GCS_COMPSTR)
            {
                push_event(hwnd, WindowEvent::Ime(ImeEvent::Preedit(text)));
            }
            // Strip GCS_RESULTSTR so DefWindowProcW does not also emit duplicate WM_CHAR messages,
            // while still letting Windows position and render the IME candidate list.
            let passthrough = flags & !GCS_RESULTSTR.0;
            if passthrough != 0 {
                unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(passthrough as isize)) }
            } else {
                LRESULT(0)
            }
        }
        WM_IME_ENDCOMPOSITION => {
            push_event(hwnd, WindowEvent::Ime(ImeEvent::Preedit(String::new())));
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            push_event(hwnd, WindowEvent::CloseRequested);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
