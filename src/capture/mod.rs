pub mod cursor;
pub mod detect;
pub mod dxgi;
pub mod gdi;
pub mod history;

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::core::BOOL;

use crate::gpu::GpuContext;

/// Physical-pixel rectangle in unified virtual desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhysRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PhysRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn from_points(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Self {
            left: x1.min(x2),
            top: y1.min(y2),
            right: x1.max(x2),
            bottom: y1.max(y2),
        }
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersect(&self, other: &Self) -> Self {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);
        if right <= left || bottom <= top {
            Self::default()
        } else {
            Self { left, top, right, bottom }
        }
    }

    pub fn clamp_to(&self, bounds: &Self) -> Self {
        let w = self.width().min(bounds.width());
        let h = self.height().min(bounds.height());
        let left = self.left.clamp(bounds.left, bounds.right - w);
        let top = self.top.clamp(bounds.top, bounds.bottom - h);
        Self::new(left, top, left + w, top + h)
    }
}

#[derive(Debug, Clone)]
pub struct MonitorCapture {
    pub rect: PhysRect,
    /// Tightly packed BGRA8 pixels (opaque alpha = 255) for this monitor.
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct DesktopCapture {
    pub virtual_bounds: PhysRect,
    pub monitors: Vec<MonitorCapture>,
    pub cursor: Option<cursor::CursorSnapshot>,
}

impl DesktopCapture {
    /// Sample BGRA pixel at virtual desktop physical coordinate `(vx, vy)`.
    pub fn sample_pixel(&self, vx: i32, vy: i32) -> Option<[u8; 4]> {
        for m in &self.monitors {
            if m.rect.contains(vx, vy) {
                let lx = (vx - m.rect.left) as usize;
                let ly = (vy - m.rect.top) as usize;
                let w = m.rect.width() as usize;
                let idx = (ly * w + lx) * 4;
                if idx + 3 < m.bgra.len() {
                    return Some([m.bgra[idx], m.bgra[idx + 1], m.bgra[idx + 2], m.bgra[idx + 3]]);
                }
            }
        }
        None
    }

    /// Extract a tightly packed BGRA8 sub-image for any virtual-desktop `rect`
    /// (seamless across multiple monitors).
    pub fn crop_bgra(&self, rect: PhysRect) -> Vec<u8> {
        let w = rect.width().max(0) as usize;
        let h = rect.height().max(0) as usize;
        let mut out = vec![0u8; w * h * 4];
        if w == 0 || h == 0 {
            return out;
        }
        for m in &self.monitors {
            let inter = rect.intersect(&m.rect);
            if inter.is_empty() {
                continue;
            }
            let mw = m.rect.width() as usize;
            let copy_w = inter.width() as usize;
            for vy in inter.top..inter.bottom {
                let src_y = (vy - m.rect.top) as usize;
                let dst_y = (vy - rect.top) as usize;
                let src_x = (inter.left - m.rect.left) as usize;
                let dst_x = (inter.left - rect.left) as usize;
                let src_off = (src_y * mw + src_x) * 4;
                let dst_off = (dst_y * w + dst_x) * 4;
                let len = copy_w * 4;
                out[dst_off..dst_off + len].copy_from_slice(&m.bgra[src_off..src_off + len]);
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct MonitorDesc {
    pub rect: PhysRect,
    pub device_name: String,
}

pub fn enumerate_monitors() -> Vec<MonitorDesc> {
    let mut list: Vec<MonitorDesc> = Vec::new();
    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = unsafe { &mut *(data.0 as *mut Vec<MonitorDesc>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() } {
            let r = info.monitorInfo.rcMonitor;
            let end = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..end]);
            out.push(MonitorDesc {
                rect: PhysRect::new(r.left, r.top, r.right, r.bottom),
                device_name: name,
            });
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

/// Captures all monitors (DXGI Desktop Duplication primary, GDI BitBlt fallback)
/// plus the current cursor snapshot.
pub fn capture_all_monitors(gpu: &GpuContext) -> Result<DesktopCapture, String> {
    let descs = enumerate_monitors();
    if descs.is_empty() {
        return Err("未检测到可用显示器".into());
    }

    // Try DXGI capture across outputs first; fill any missed monitor via GDI BitBlt.
    let mut dxgi_outputs = dxgi::capture_outputs_dxgi(gpu);

    let mut monitors = Vec::with_capacity(descs.len());
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for desc in descs {
        min_x = min_x.min(desc.rect.left);
        min_y = min_y.min(desc.rect.top);
        max_x = max_x.max(desc.rect.right);
        max_y = max_y.max(desc.rect.bottom);

        let bgra = if let Some(idx) = dxgi_outputs.iter().position(|(name, _)| name == &desc.device_name) {
            dxgi_outputs.swap_remove(idx).1
        } else {
            gdi::capture_rect_gdi(desc.rect)?
        };
        monitors.push(MonitorCapture {
            rect: desc.rect,
            bgra,
        });
    }

    let virtual_bounds = PhysRect::new(min_x, min_y, max_x, max_y);
    let mut desktop = DesktopCapture {
        virtual_bounds,
        monitors,
        cursor: None,
    };
    desktop.cursor = cursor::capture_cursor_snapshot(&desktop);
    Ok(desktop)
}
