use std::collections::VecDeque;

use crate::capture::PhysRect;

const MAX_HISTORY_ITEMS: usize = 5;

#[derive(Debug, Clone)]
pub struct HistoryItem {
    pub png_bytes: Vec<u8>,
    pub screen_rect: PhysRect,
}

/// Keeps the last 5 compressed PNG captures/closed pins in memory (~hundreds of KB)
/// plus the last selection rectangle for repeat-last-region & accidental-close recovery.
#[derive(Debug, Default)]
pub struct CaptureHistory {
    pub last_selection: Option<PhysRect>,
    items: VecDeque<HistoryItem>,
}

impl CaptureHistory {
    pub fn record_selection(&mut self, rect: PhysRect) {
        if !rect.is_empty() {
            self.last_selection = Some(rect);
        }
    }

    pub fn push_png(&mut self, width: u32, height: u32, png_bytes: Vec<u8>, screen_rect: PhysRect) {
        if png_bytes.is_empty() || width == 0 || height == 0 {
            return;
        }
        if self.items.len() >= MAX_HISTORY_ITEMS {
            self.items.pop_front();
        }
        self.items.push_back(HistoryItem {
            png_bytes,
            screen_rect,
        });
    }

    pub fn pop_latest(&mut self) -> Option<HistoryItem> {
        self.items.pop_back()
    }
}
