use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};

use crate::capture::PhysRect;

/// Fallback GDI `BitBlt` capture for a virtual-desktop physical rectangle.
pub fn capture_rect_gdi(rect: PhysRect) -> Result<Vec<u8>, String> {
    let w = rect.width();
    let h = rect.height();
    if w <= 0 || h <= 0 {
        return Err("无效的截屏尺寸".into());
    }

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err("GetDC 失败".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC 失败".into());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(format!("CreateDIBSection 失败: {e}"));
            }
        };

        let old = SelectObject(mem_dc, hbmp.into());
        let blit_res = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        );

        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        if blit_res.is_ok() && !bits.is_null() {
            let src = std::slice::from_raw_parts(bits as *const u8, out.len());
            out.copy_from_slice(src);
            for px in out.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        blit_res.map_err(|e| format!("BitBlt 失败: {e}"))?;
        Ok(out)
    }
}
