use crate::capture::detect::UiElementRect;
use crate::config::DelayPreset;
use crate::io::ocr::OcrWordBox;

/// Events sent from background threads (tray/hotkey, countdown, UIA, idle timer)
/// into the `winit` main event loop via `EventLoopProxy<AppEvent>`.
#[derive(Debug, Clone)]
pub enum AppEvent {
    StartCapture,
    RepeatLastCapture,
    SetDelayConfig {
        enabled: bool,
        preset: Option<DelayPreset>,
    },
    CountdownTick {
        gen_id: u64,
        remaining: u8,
    },
    CountdownDone {
        gen_id: u64,
    },
    PinClipboard,
    ToggleAllPins,
    RestoreClickThroughPins,
    RestoreLastClosed,
    OpenSettings,
    Quit,
    /// Async Level-2 UIA elements detected for a top-level HWND during capture.
    UiaElementsReady {
        capture_gen: u64,
        elements: Vec<UiElementRect>,
    },
    /// Async offline OCR word boxes ready for interactive in-image selection & copy.
    OcrOverlayReady {
        capture_gen: u64,
        origin: (i32, i32),
        result: Result<Vec<OcrWordBox>, String>,
    },
    /// 5-second idle timer fired: release GPU resources if still idle.
    GpuIdleRelease(u64),
}
