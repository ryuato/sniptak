use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

#[derive(Debug, Clone)]
pub struct OcrWordBox {
    pub text: String,
    pub line_idx: usize,
    /// Coordinates relative to the OCR input image (physical pixels).
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Runs Windows native offline OCR and returns word-level bounding boxes so users can
/// directly drag-select and copy text right on top of the screenshot.
pub fn recognize_words_offline(
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Result<Vec<OcrWordBox>, String> {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return Err("无效的 OCR 图像区域".into());
    }

    let engine = create_ocr_engine()?;

    let writer = DataWriter::new().map_err(|e| crate::format_win_err("初始化 OCR 缓冲区失败", e))?;
    writer
        .WriteBytes(&bgra[..(width as usize * height as usize * 4)])
        .map_err(|e| crate::format_win_err("写入 OCR 像素失败", e))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| crate::format_win_err("分离 OCR 缓冲区失败", e))?;

    let software_bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|e| crate::format_win_err("创建 SoftwareBitmap 失败", e))?;

    let op = engine
        .RecognizeAsync(&software_bitmap)
        .map_err(|e| crate::format_win_err("启动离线 OCR 失败", e))?;
    let result = op
        .join()
        .map_err(|e| crate::format_win_err("等待 OCR 识别结果失败", e))?;

    let lines = result
        .Lines()
        .map_err(|e| crate::format_win_err("读取 OCR 文本行失败", e))?;
    let mut words_out = Vec::new();
    for (line_idx, line) in lines.into_iter().enumerate() {
        let Ok(words) = line.Words() else {
            continue;
        };
        for word in words {
            let Ok(text) = word.Text() else {
                continue;
            };
            let Ok(rect) = word.BoundingRect() else {
                continue;
            };
            words_out.push(OcrWordBox {
                text: text.to_string_lossy(),
                line_idx,
                x: rect.X,
                y: rect.Y,
                w: rect.Width,
                h: rect.Height,
            });
        }
    }
    Ok(words_out)
}

/// Joins OCR words (optionally filtered by selected indices) into readable lines,
/// inserting spaces between ASCII words and keeping CJK characters tight.
pub fn join_ocr_words(words: &[OcrWordBox], selected: Option<&[bool]>) -> String {
    let mut out = String::new();
    let mut prev_line: Option<usize> = None;
    let mut prev_ended_ascii = false;

    for (i, w) in words.iter().enumerate() {
        if let Some(mask) = selected
            && !mask.get(i).copied().unwrap_or(false)
        {
            continue;
        }
        if let Some(pl) = prev_line {
            if pl != w.line_idx {
                out.push_str("\r\n");
            } else if prev_ended_ascii
                && w.text.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            {
                out.push(' ');
            }
        }
        out.push_str(&w.text);
        prev_line = Some(w.line_idx);
        prev_ended_ascii = w.text.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    }
    out
}

fn create_ocr_engine() -> Result<OcrEngine, String> {
    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }
    for tag in ["zh-Hans-CN", "zh-Hant-TW", "en-US"] {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(tag))
            && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang)
        {
            return Ok(engine);
        }
    }
    Err("系统未安装离线 OCR 语言包：请在 Windows「设置 -> 时间和语言 -> 语言和区域」中为中文/英文启用「光学字符识别 (OCR)」功能。".into())
}
