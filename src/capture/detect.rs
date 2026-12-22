use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationElement};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::BOOL;
use crate::sys::window::EventLoopProxy;

use crate::capture::PhysRect;
use crate::event::AppEvent;

#[derive(Debug, Clone)]
pub struct TopWindowInfo {
    pub hwnd_raw: isize,
    pub rect: PhysRect,
}

#[derive(Debug, Clone)]
pub struct UiElementRect {
    pub rect: PhysRect,
}

/// Level 1 (< 1ms): Collect visible top-level windows in Z-order before showing capture overlays.
/// Filters out own process windows, minimized windows, UWP cloaked ghost windows, and strips
/// 7px DWM transparent shadow margins via `DWMWA_EXTENDED_FRAME_BOUNDS`.
pub fn collect_top_windows(virtual_bounds: PhysRect) -> Vec<TopWindowInfo> {
    struct Ctx {
        own_pid: u32,
        virtual_bounds: PhysRect,
        out: Vec<TopWindowInfo>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.own_pid {
                return BOOL(1);
            }

            // Filter UWP / virtual-desktop cloaked ghost windows.
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut _ as *mut _,
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }

            let mut rect = RECT::default();
            let got_dwm = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut _ as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok();
            if !got_dwm && GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }

            let pr = PhysRect::new(rect.left, rect.top, rect.right, rect.bottom)
                .intersect(&ctx.virtual_bounds);
            if pr.width() >= 16 && pr.height() >= 16 {
                ctx.out.push(TopWindowInfo {
                    hwnd_raw: hwnd.0 as isize,
                    rect: pr,
                });
            }
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        own_pid: unsafe { GetCurrentProcessId() },
        virtual_bounds,
        out: Vec::with_capacity(64),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

/// Level 2: Dedicated MTA background worker that drills down into UI elements under `(vx, vy)`
/// starting from `IUIAutomation::ElementFromHandle(top_hwnd)` (bypassing our own fullscreen overlay).
pub struct UiaDetectorWorker {
    tx: Sender<UiaRequest>,
    last_query_pt: Option<(isize, i32, i32)>,
    last_query_time: Instant,
}

struct UiaRequest {
    capture_gen: u64,
    hwnd_raw: isize,
    bounds: PhysRect,
    vx: i32,
    vy: i32,
}

impl UiaDetectorWorker {
    pub fn spawn(proxy: EventLoopProxy<AppEvent>) -> Self {
        let (tx, rx) = mpsc::channel::<UiaRequest>();
        thread::Builder::new()
            .name("sniptak-uia".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let uia: Option<IUIAutomation> = unsafe {
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
                };
                while let Ok(mut req) = rx.recv() {
                    // Coalesce queued mouse moves so we always inspect the latest cursor position.
                    while let Ok(newer) = rx.try_recv() {
                        req = newer;
                    }
                    let Some(ref uia) = uia else {
                        continue;
                    };
                    let elements = inspect_hwnd_at_point(
                        uia,
                        HWND(req.hwnd_raw as *mut _),
                        req.bounds,
                        req.vx,
                        req.vy,
                    );
                    if !elements.is_empty() {
                        let _ = proxy.send_event(AppEvent::UiaElementsReady {
                            capture_gen: req.capture_gen,
                            elements,
                        });
                    }
                }
            })
            .expect("spawn uia worker");

        Self {
            tx,
            last_query_pt: None,
            last_query_time: Instant::now() - Duration::from_secs(1),
        }
    }

    pub fn reset_session(&mut self) {
        self.last_query_pt = None;
    }

    /// Requests point-guided UIA inspection (throttled by movement distance & interval).
    pub fn request_at_point(
        &mut self,
        capture_gen: u64,
        hwnd_raw: isize,
        bounds: PhysRect,
        vx: i32,
        vy: i32,
    ) {
        let now = Instant::now();
        if let Some((last_h, lx, ly)) = self.last_query_pt
            && last_h == hwnd_raw
            && (vx - lx).abs() < 10
            && (vy - ly).abs() < 10
            && now.duration_since(self.last_query_time) < Duration::from_millis(60)
        {
            return;
        }
        self.last_query_pt = Some((hwnd_raw, vx, vy));
        self.last_query_time = now;
        let _ = self.tx.send(UiaRequest {
            capture_gen,
            hwnd_raw,
            bounds,
            vx,
            vy,
        });
    }
}

/// Point-guided UIA drill-down: starts at `ElementFromHandle(hwnd)` and descends into child
/// controls whose bounding box contains `(vx, vy)` (up to depth 16), plus immediate sibling
/// controls for edge snapping. Circuit-breakers cap nodes & time so large web pages never stall.
fn inspect_hwnd_at_point(
    uia: &IUIAutomation,
    hwnd: HWND,
    bounds: PhysRect,
    vx: i32,
    vy: i32,
) -> Vec<UiElementRect> {
    const MAX_DEPTH: u32 = 16;
    const MAX_NODES: usize = 250;
    const MAX_TIME: Duration = Duration::from_millis(80);

    let start = Instant::now();
    let Ok(root) = (unsafe { uia.ElementFromHandle(hwnd) }) else {
        return Vec::new();
    };
    let Ok(walker) = (unsafe { uia.ControlViewWalker() }) else {
        return Vec::new();
    };

    let mut results: Vec<UiElementRect> = Vec::with_capacity(48);
    let mut stack: Vec<(IUIAutomationElement, u32)> = vec![(root, 0)];
    let mut visited = 0usize;

    while let Some((elem, depth)) = stack.pop() {
        if visited >= MAX_NODES || start.elapsed() >= MAX_TIME {
            break;
        }
        visited += 1;

        if let Ok(r) = unsafe { elem.CurrentBoundingRectangle() } {
            let pr = PhysRect::new(r.left, r.top, r.right, r.bottom).intersect(&bounds);
            if pr.width() >= 8 && pr.height() >= 8 {
                results.push(UiElementRect { rect: pr });
            }
        }

        if depth >= MAX_DEPTH {
            continue;
        }

        let mut child_opt = unsafe { walker.GetFirstChildElement(&elem).ok() };
        while let Some(child) = child_opt {
            if visited + stack.len() >= MAX_NODES || start.elapsed() >= MAX_TIME {
                break;
            }
            let next = unsafe { walker.GetNextSiblingElement(&child).ok() };
            if let Ok(cr) = unsafe { child.CurrentBoundingRectangle() } {
                let pr = PhysRect::new(cr.left, cr.top, cr.right, cr.bottom).intersect(&bounds);
                if pr.width() >= 8 && pr.height() >= 8 {
                    // Always record visible children at shallow levels for Ctrl-snapping,
                    // but ONLY descend into subtrees that actually contain the cursor (vx, vy)!
                    if pr.contains(vx, vy) {
                        stack.push((child, depth + 1));
                    } else if depth <= 2 && results.len() < 80 {
                        results.push(UiElementRect { rect: pr });
                    }
                }
            }
            child_opt = next;
        }
    }

    results
}

/// Returns a sorted hierarchy of candidate rectangles containing `(vx, vy)`,
/// ordered from smallest area (innermost UI control) to largest (top-level window / monitor).
pub fn query_hover_candidates(
    vx: i32,
    vy: i32,
    top_windows: &[TopWindowInfo],
    uia_elements: &[UiElementRect],
    monitor_rect: PhysRect,
) -> Vec<PhysRect> {
    let mut candidates: Vec<PhysRect> = Vec::new();

    if let Some(top) = top_windows.iter().find(|w| w.rect.contains(vx, vy)) {
        for el in uia_elements {
            if el.rect.contains(vx, vy) && top.rect.intersect(&el.rect) == el.rect {
                candidates.push(el.rect);
            }
        }
        candidates.push(top.rect);
    }
    candidates.push(monitor_rect);

    // Insertion sort is faster and much smaller than slice::sort for tiny hover candidate lists.
    for i in 1..candidates.len() {
        let key = candidates[i];
        let key_area = (key.width() as i64) * (key.height() as i64);
        let mut j = i;
        while j > 0 {
            let prev = candidates[j - 1];
            if (prev.width() as i64) * (prev.height() as i64) <= key_area {
                break;
            }
            candidates[j] = prev;
            j -= 1;
        }
        candidates[j] = key;
    }
    candidates.dedup();
    candidates
}
