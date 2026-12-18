use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPINFOHEADER, BITMAPV5HEADER};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
use windows::core::w;

use crate::io::wic;

pub enum ClipboardContent {
    Image {
        width: u32,
        height: u32,
        pbgra: Vec<u8>,
        png_bytes: Vec<u8>,
    },
    Text(String),
    Empty,
}

fn png_clipboard_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

/// Copies an image to the Windows clipboard in BOTH `CF_DIBV5` and registered `"PNG"` formats.
pub fn copy_image_to_clipboard(
    width: u32,
    height: u32,
    bgra: &[u8],
    png_bytes: &[u8],
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("空图像无法复制".into());
    }
    unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败: {e}"))?;
        let _ = EmptyClipboard();

        // 1. Write CF_DIBV5 (top-down 32bpp BGRA)
        let header_size = std::mem::size_of::<BITMAPV5HEADER>();
        let pixel_bytes = (width as usize) * (height as usize) * 4;
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, header_size + pixel_bytes) {
            let ptr = GlobalLock(hmem) as *mut u8;
            if !ptr.is_null() {
                let hdr = BITMAPV5HEADER {
                    bV5Size: header_size as u32,
                    bV5Width: width as i32,
                    bV5Height: -(height as i32), // top-down
                    bV5Planes: 1,
                    bV5BitCount: 32,
                    bV5Compression: BI_BITFIELDS,
                    bV5SizeImage: pixel_bytes as u32,
                    bV5RedMask: 0x00FF_0000,
                    bV5GreenMask: 0x0000_FF00,
                    bV5BlueMask: 0x0000_00FF,
                    bV5AlphaMask: 0xFF00_0000,
                    bV5CSType: u32::from_be_bytes(*b"sRGB"),
                    ..Default::default()
                };
                std::ptr::copy_nonoverlapping(
                    &hdr as *const _ as *const u8,
                    ptr,
                    header_size,
                );
                std::ptr::copy_nonoverlapping(
                    bgra.as_ptr(),
                    ptr.add(header_size),
                    pixel_bytes.min(bgra.len()),
                );
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_DIBV5.0 as u32, Some(HANDLE(hmem.0)));
            }
        }

        // 2. Write registered "PNG" format (preserves exact transparency in browsers/design apps)
        let png_fmt = png_clipboard_format();
        if png_fmt != 0 && !png_bytes.is_empty()
            && let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, png_bytes.len())
        {
            let ptr = GlobalLock(hmem) as *mut u8;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(png_bytes.as_ptr(), ptr, png_bytes.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(png_fmt, Some(HANDLE(hmem.0)));
            }
        }

        let _ = CloseClipboard();
        Ok(())
    }
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败: {e}"))?;
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem) as *mut u8;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr, byte_len);
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
        Ok(())
    }
}

/// Reads an image (PNG or DIB/DIBV5) or plain text from the clipboard for direct Pin-to-Screen.
pub fn read_clipboard_content(wic_factory: &IWICImagingFactory) -> ClipboardContent {
    unsafe {
        if OpenClipboard(None).is_err() {
            return ClipboardContent::Empty;
        }

        // 1. Prefer registered "PNG"
        let png_fmt = png_clipboard_format();
        if png_fmt != 0 && IsClipboardFormatAvailable(png_fmt).is_ok()
            && let Ok(h) = GetClipboardData(png_fmt)
        {
            let hmem = windows::Win32::Foundation::HGLOBAL(h.0);
            let size = GlobalSize(hmem);
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() && size > 0 {
                let png_bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
                let _ = GlobalUnlock(hmem);
                let _ = CloseClipboard();
                if let Ok((w, h, pbgra)) = wic::decode_image_to_pbgra(wic_factory, &png_bytes) {
                    return ClipboardContent::Image {
                        width: w,
                        height: h,
                        pbgra,
                        png_bytes,
                    };
                }
                return ClipboardContent::Empty;
            }
        }

        // 2. Fallback to CF_DIBV5 or CF_DIB
        for fmt in [CF_DIBV5.0 as u32, CF_DIB.0 as u32] {
            if IsClipboardFormatAvailable(fmt).is_ok()
                && let Ok(h) = GetClipboardData(fmt)
            {
                let hmem = windows::Win32::Foundation::HGLOBAL(h.0);
                let size = GlobalSize(hmem);
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() && size >= std::mem::size_of::<BITMAPINFOHEADER>() {
                    let raw = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
                    let _ = GlobalUnlock(hmem);
                    let _ = CloseClipboard();
                    if let Some((w, h, pbgra)) = decode_dib_bytes(&raw) {
                        let png_bytes = wic::encode_png(wic_factory, w, h, &pbgra).unwrap_or_default();
                        return ClipboardContent::Image {
                            width: w,
                            height: h,
                            pbgra,
                            png_bytes,
                        };
                    }
                    return ClipboardContent::Empty;
                }
            }
        }

        // 3. Plain Unicode text -> render as note card pin!
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok()
            && let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32)
        {
            let hmem = windows::Win32::Foundation::HGLOBAL(h.0);
            let size = GlobalSize(hmem);
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() && size >= 2 {
                let u16s = std::slice::from_raw_parts(ptr as *const u16, size / 2);
                let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
                let text = String::from_utf16_lossy(&u16s[..end]);
                let _ = GlobalUnlock(hmem);
                let _ = CloseClipboard();
                if !text.trim().is_empty() {
                    return ClipboardContent::Text(text);
                }
                return ClipboardContent::Empty;
            }
        }

        let _ = CloseClipboard();
        ClipboardContent::Empty
    }
}

fn decode_dib_bytes(raw: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if raw.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
        return None;
    }
    let hdr = unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const BITMAPINFOHEADER) };
    let w = hdr.biWidth.unsigned_abs();
    let h = hdr.biHeight.unsigned_abs();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let top_down = hdr.biHeight < 0;
    let bpp = hdr.biBitCount;
    if bpp != 32 && bpp != 24 {
        return None;
    }
    let mut offset = hdr.biSize as usize;
    if hdr.biCompression == BI_BITFIELDS.0 && hdr.biSize == 40 {
        offset += 12;
    }
    let src_stride = ((w * bpp as u32).div_ceil(32) * 4) as usize;
    if offset + src_stride * (h as usize) > raw.len() {
        return None;
    }

    let mut out = vec![0u8; (w * h * 4) as usize];
    let has_alpha = bpp == 32 && hdr.biSize >= std::mem::size_of::<BITMAPV5HEADER>() as u32;

    for y in 0..h as usize {
        let src_y = if top_down { y } else { (h as usize) - 1 - y };
        let src_row = &raw[offset + src_y * src_stride..offset + (src_y + 1) * src_stride];
        let dst_row = &mut out[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
        if bpp == 32 {
            for x in 0..w as usize {
                let b = src_row[x * 4];
                let g = src_row[x * 4 + 1];
                let r = src_row[x * 4 + 2];
                let a = if has_alpha { src_row[x * 4 + 3] } else { 255 };
                dst_row[x * 4] = b;
                dst_row[x * 4 + 1] = g;
                dst_row[x * 4 + 2] = r;
                dst_row[x * 4 + 3] = a;
            }
        } else {
            for x in 0..w as usize {
                dst_row[x * 4] = src_row[x * 3];
                dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                dst_row[x * 4 + 2] = src_row[x * 3 + 2];
                dst_row[x * 4 + 3] = 255;
            }
        }
    }
    Some((w, h, out))
}
