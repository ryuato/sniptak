use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BI_RGB, BITMAPINFOHEADER, BITMAPV5HEADER};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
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

/// Copies an image to the Windows clipboard in `CF_DIBV5`, `CF_DIB` (both bottom-up), and `"PNG"` formats.
pub fn copy_image_to_clipboard(
    width: u32,
    height: u32,
    bgra: &[u8],
    png_bytes: &[u8],
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("空图像无法复制".into());
    }
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "图像尺寸溢出".to_string())?;
    if bgra.len() < pixel_bytes {
        return Err("图像数据长度不足".into());
    }

    let dibv5_bytes = build_bottom_up_dibv5(width, height, bgra);
    let dib_bytes = build_bottom_up_dib(width, height, bgra);

    unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败: {e}"))?;
        let _ = EmptyClipboard();

        set_clipboard_bytes(CF_DIBV5.0 as u32, &dibv5_bytes);
        set_clipboard_bytes(CF_DIB.0 as u32, &dib_bytes);

        let png_fmt = png_clipboard_format();
        if png_fmt != 0 && !png_bytes.is_empty() {
            set_clipboard_bytes(png_fmt, png_bytes);
        }

        let _ = CloseClipboard();
        Ok(())
    }
}

unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) {
    if let Ok(hmem) = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) } {
        let ptr = unsafe { GlobalLock(hmem) } as *mut u8;
        if !ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                let _ = GlobalUnlock(hmem);
            }
            if unsafe { SetClipboardData(format, Some(HANDLE(hmem.0))) }.is_err() {
                let _ = unsafe { GlobalFree(Some(hmem)) };
            }
        } else {
            let _ = unsafe { GlobalFree(Some(hmem)) };
        }
    }
}

fn build_bottom_up_dibv5(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let header_size = std::mem::size_of::<BITMAPV5HEADER>();
    let row_bytes = (width as usize) * 4;
    let pixel_bytes = row_bytes * (height as usize);
    let hdr = BITMAPV5HEADER {
        bV5Size: header_size as u32,
        bV5Width: width as i32,
        bV5Height: height as i32, // bottom-up for compatibility with mstsc clipboard proxy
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

    let mut buf = Vec::with_capacity(header_size + pixel_bytes);
    let hdr_bytes =
        unsafe { std::slice::from_raw_parts(&hdr as *const _ as *const u8, header_size) };
    buf.extend_from_slice(hdr_bytes);
    append_bgra_bottom_up(&mut buf, bgra, row_bytes, height as usize);
    buf
}

fn build_bottom_up_dib(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let row_bytes = (width as usize) * 4;
    let pixel_bytes = row_bytes * (height as usize);
    let hdr = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: width as i32,
        biHeight: height as i32, // bottom-up for compatibility with mstsc clipboard proxy
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };

    let mut buf = Vec::with_capacity(header_size + pixel_bytes);
    let hdr_bytes =
        unsafe { std::slice::from_raw_parts(&hdr as *const _ as *const u8, header_size) };
    buf.extend_from_slice(hdr_bytes);
    append_bgra_bottom_up(&mut buf, bgra, row_bytes, height as usize);
    buf
}

fn append_bgra_bottom_up(dst: &mut Vec<u8>, bgra: &[u8], row_bytes: usize, height: usize) {
    for y in (0..height).rev() {
        let start = y * row_bytes;
        dst.extend_from_slice(&bgra[start..start + row_bytes]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_up_dib_and_dibv5_headers_and_roundtrip() {
        // 2x2 top-down BGRA image:
        // row 0 (top):    [1,2,3,255], [4,5,6,200]
        // row 1 (bottom): [7,8,9,128], [10,11,12,255]
        let bgra: Vec<u8> = vec![
            1, 2, 3, 255, 4, 5, 6, 200,
            7, 8, 9, 128, 10, 11, 12, 255,
        ];

        let dib = build_bottom_up_dib(2, 2, &bgra);
        let dib_hdr = unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPINFOHEADER) };
        assert_eq!(dib_hdr.biSize, 40);
        assert_eq!(dib_hdr.biWidth, 2);
        assert_eq!(dib_hdr.biHeight, 2); // positive = bottom-up
        assert_eq!(dib_hdr.biBitCount, 32);
        assert_eq!(dib_hdr.biCompression, BI_RGB.0);
        // First stored row must be bottom row (row 1)
        assert_eq!(&dib[40..48], &[7, 8, 9, 128, 10, 11, 12, 255]);
        assert_eq!(&dib[48..56], &[1, 2, 3, 255, 4, 5, 6, 200]);

        let (w, h, decoded_dib) = decode_dib_bytes(&dib).expect("decode CF_DIB");
        assert_eq!((w, h), (2, 2));
        // CF_DIB (40-byte header) forces alpha to 255 on decode
        assert_eq!(
            decoded_dib,
            vec![
                1, 2, 3, 255, 4, 5, 6, 255,
                7, 8, 9, 255, 10, 11, 12, 255,
            ]
        );

        let dibv5 = build_bottom_up_dibv5(2, 2, &bgra);
        let v5_hdr = unsafe { std::ptr::read_unaligned(dibv5.as_ptr() as *const BITMAPV5HEADER) };
        assert_eq!(v5_hdr.bV5Size, 124);
        assert_eq!(v5_hdr.bV5Width, 2);
        assert_eq!(v5_hdr.bV5Height, 2); // positive = bottom-up
        assert_eq!(v5_hdr.bV5BitCount, 32);
        assert_eq!(v5_hdr.bV5Compression, BI_BITFIELDS);

        let (w, h, decoded_v5) = decode_dib_bytes(&dibv5).expect("decode CF_DIBV5");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded_v5, bgra);
    }
}
