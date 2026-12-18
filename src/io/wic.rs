use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::Graphics::Imaging::{
    GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream, PROPBAG2,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{GUID, HSTRING, PWSTR, w};

use crate::config::ImageFormat;
use crate::sys::autostart::ensure_com_sta;

pub fn encode_png(
    wic: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Result<Vec<u8>, String> {
    encode_with_container(wic, &GUID_ContainerFormatPng, width, height, bgra, None)
}

pub fn encode_jpeg(
    wic: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
    quality: u8,
) -> Result<Vec<u8>, String> {
    let q = (quality.clamp(10, 100) as f32) / 100.0;
    encode_with_container(wic, &GUID_ContainerFormatJpeg, width, height, bgra, Some(q))
}

fn encode_with_container(
    wic: &IWICImagingFactory,
    container: &GUID,
    width: u32,
    height: u32,
    bgra: &[u8],
    jpeg_quality: Option<f32>,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("空图像无法编码".into());
    }
    unsafe {
        let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)
            .map_err(|e| crate::format_win_err("创建内存流失败", e))?;
        let encoder = wic
            .CreateEncoder(container, std::ptr::null())
            .map_err(|e| crate::format_win_err("创建 WIC 编码器失败", e))?;
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .map_err(|e| crate::format_win_err("初始化 WIC 编码器失败", e))?;

        let mut frame = None;
        let mut prop_bag = None;
        encoder
            .CreateNewFrame(&mut frame, &mut prop_bag)
            .map_err(|e| crate::format_win_err("创建 WIC 帧失败", e))?;
        let frame = frame.ok_or_else(|| "WIC 帧为空".to_string())?;

        if let (Some(q), Some(bag)) = (jpeg_quality, prop_bag.as_ref()) {
            let mut name_wide: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
            let prop = PROPBAG2 {
                pstrName: PWSTR(name_wide.as_mut_ptr()),
                ..Default::default()
            };
            let val = VARIANT::from(q);
            let _ = bag.Write(1, &prop, &val);
        }

        frame
            .Initialize(prop_bag.as_ref())
            .map_err(|e| crate::format_win_err("初始化 WIC 帧失败", e))?;
        frame
            .SetSize(width, height)
            .map_err(|e| crate::format_win_err("设置尺寸失败", e))?;

        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame
            .SetPixelFormat(&mut fmt)
            .map_err(|e| crate::format_win_err("设置像素格式失败", e))?;

        let stride = width * 4;
        frame
            .WritePixels(height, stride, bgra)
            .map_err(|e| crate::format_win_err("写入像素失败", e))?;
        frame.Commit().map_err(|e| crate::format_win_err("提交帧失败", e))?;
        encoder
            .Commit()
            .map_err(|e| crate::format_win_err("提交编码器失败", e))?;

        let hglobal = GetHGlobalFromStream(&stream)
            .map_err(|e| crate::format_win_err("读取编码流失败", e))?;
        let size = GlobalSize(hglobal);
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return Err("锁定内存流失败".into());
        }
        let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
        let _ = GlobalUnlock(hglobal);
        Ok(bytes)
    }
}

/// Decodes PNG/JPEG/BMP bytes into premultiplied BGRA8 pixels `(width, height, pbgra)`.
pub fn decode_image_to_pbgra(
    wic: &IWICImagingFactory,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<u8>), String> {
    if bytes.is_empty() {
        return Err("空图像数据".into());
    }
    unsafe {
        let wic_stream = wic
            .CreateStream()
            .map_err(|e| crate::format_win_err("创建 WIC 流失败", e))?;
        wic_stream
            .InitializeFromMemory(bytes)
            .map_err(|e| crate::format_win_err("初始化 WIC 内存流失败", e))?;
        let decoder = wic
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .map_err(|e| crate::format_win_err("创建 WIC 解码器失败", e))?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|e| crate::format_win_err("读取图像帧失败", e))?;

        let mut w = 0u32;
        let mut h = 0u32;
        frame
            .GetSize(&mut w, &mut h)
            .map_err(|e| crate::format_win_err("读取图像尺寸失败", e))?;

        let converter = wic
            .CreateFormatConverter()
            .map_err(|e| crate::format_win_err("创建格式转换器失败", e))?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| crate::format_win_err("转换图像像素格式失败", e))?;

        let stride = w * 4;
        let mut out = vec![0u8; (stride * h) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut out)
            .map_err(|e| crate::format_win_err("拷贝像素失败", e))?;
        Ok((w, h, out))
    }
}

/// Modern Windows `IFileSaveDialog` for PNG / JPEG export.
pub fn pick_save_file(
    owner: HWND,
    default_dir: &Path,
    default_filename: &str,
    default_fmt: ImageFormat,
) -> Option<(PathBuf, ImageFormat)> {
    ensure_com_sta();
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("PNG 图像 (*.png)"),
                pszSpec: w!("*.png"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("JPEG 图像 (*.jpg)"),
                pszSpec: w!("*.jpg;*.jpeg"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        let idx = match default_fmt {
            ImageFormat::Png => 1,
            ImageFormat::Jpeg => 2,
        };
        let _ = dialog.SetFileTypeIndex(idx);
        let _ = dialog.SetDefaultExtension(match default_fmt {
            ImageFormat::Png => w!("png"),
            ImageFormat::Jpeg => w!("jpg"),
        });
        let _ = dialog.SetOptions(FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);

        let name_h = HSTRING::from(default_filename);
        let _ = dialog.SetFileName(&name_h);

        if default_dir.exists() {
            let dir_h = HSTRING::from(default_dir.to_string_lossy().as_ref());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&dir_h, None) {
                let _ = dialog.SetFolder(&item);
            }
        }

        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let result = dialog.GetResult().ok()?;
        let pwstr = result.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));

        let path = PathBuf::from(path_str);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let fmt = if ext == "jpg" || ext == "jpeg" {
            ImageFormat::Jpeg
        } else {
            ImageFormat::Png
        };
        Some((path, fmt))
    }
}

/// Modern Windows `IFileOpenDialog` with `FOS_PICKFOLDERS` for choosing default save folder.
pub fn pick_folder(owner: HWND, initial_dir: &Path) -> Option<PathBuf> {
    ensure_com_sta();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(w!("选择默认截图保存目录"));

        if initial_dir.exists() {
            let dir_h = HSTRING::from(initial_dir.to_string_lossy().as_ref());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&dir_h, None) {
                let _ = dialog.SetFolder(&item);
            }
        }

        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let result = dialog.GetResult().ok()?;
        let pwstr = result.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        Some(PathBuf::from(path_str))
    }
}
