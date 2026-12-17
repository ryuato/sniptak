use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetObjectW, ReleaseDC, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, ICONINFO,
};

use crate::capture::{DesktopCapture, PhysRect};

/// Captured cursor composited onto its local background patch so monochrome/inverted
/// cursors remain crisp on both dark and light backgrounds, and can be toggled on/off
/// after capture without re-capturing.
#[derive(Debug, Clone)]
pub struct CursorSnapshot {
    pub rect: PhysRect,
    /// Tightly packed BGRA8 (opaque alpha=255) patch of size `rect.width() x rect.height()`.
    pub bgra_patch: Vec<u8>,
}

pub fn capture_cursor_snapshot(desktop: &DesktopCapture) -> Option<CursorSnapshot> {
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_err() || (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
            return None;
        }
        if ci.hCursor.0.is_null() {
            return None;
        }

        let mut ii = ICONINFO::default();
        if GetIconInfo(ci.hCursor.into(), &mut ii).is_err() {
            return None;
        }

        // Determine cursor pixel dimensions before releasing GDI bitmaps.
        let (mut cw, mut ch) = (32i32, 32i32);
        let mut bm = BITMAP::default();
        if !ii.hbmColor.0.is_null() {
            if GetObjectW(
                ii.hbmColor.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            ) > 0
            {
                cw = bm.bmWidth.max(1);
                ch = bm.bmHeight.abs().max(1);
            }
        } else if !ii.hbmMask.0.is_null()
            && GetObjectW(
                ii.hbmMask.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            ) > 0
        {
            cw = bm.bmWidth.max(1);
            // Monochrome cursor mask packs AND + XOR vertically (2x height).
            ch = (bm.bmHeight.abs() / 2).max(1);
        }

        let x_hot = ii.xHotspot as i32;
        let y_hot = ii.yHotspot as i32;

        // Always free GDI handles returned by GetIconInfo to prevent handle leaks.
        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(ii.hbmMask.into());
        }

        let draw_left = ci.ptScreenPos.x - x_hot;
        let draw_top = ci.ptScreenPos.y - y_hot;
        let raw_rect = PhysRect::new(draw_left, draw_top, draw_left + cw, draw_top + ch);
        let clamped = raw_rect.intersect(&desktop.virtual_bounds);
        if clamped.is_empty() {
            return None;
        }

        // Copy background pixels for the raw cursor box so DrawIconEx DI_NORMAL
        // properly handles monochrome/XOR cursors (e.g. I-Beam over dark editors).
        let bg = desktop.crop_bgra(raw_rect);

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cw,
                biHeight: -ch,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return None;
        };

        let old = SelectObject(mem_dc, hbmp.into());
        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (cw * ch * 4) as usize);
            dst.copy_from_slice(&bg);
        }

        let _ = DrawIconEx(mem_dc, 0, 0, ci.hCursor.into(), cw, ch, 0, None, DI_NORMAL);

        let mut patch = vec![0u8; (cw * ch * 4) as usize];
        if !bits.is_null() {
            let src = std::slice::from_raw_parts(bits as *const u8, patch.len());
            patch.copy_from_slice(src);
            for px in patch.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        Some(CursorSnapshot {
            rect: raw_rect,
            bgra_patch: patch,
        })
    }
}
