//! Keep the native edit viewport on whole lines. The surrounding panel uses
//! logical units, but RichEdit rounds the font's line advance in device pixels.
use super::*;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::{
        Controls::{EM_LINEINDEX, EM_POSFROMCHAR},
        WindowsAndMessaging::SendMessageW,
    },
};

/// Read a visual line's top, including soft wraps. RichEdit returns POINTL
/// through a pointer while the fallback EDIT returns a packed signed point.
pub(super) unsafe fn line_top(hwnd: HWND, rich: bool, line: usize) -> Option<i32> {
    let index = SendMessageW(hwnd, EM_LINEINDEX, line, 0);
    if index < 0 {
        return None;
    }
    if rich {
        let mut pt = POINT { x: 0, y: i32::MIN };
        SendMessageW(hwnd, EM_POSFROMCHAR, (&mut pt as *mut POINT) as usize, index);
        (pt.y != i32::MIN).then_some(pt.y)
    } else {
        let point = SendMessageW(hwnd, EM_POSFROMCHAR, index as usize, 0);
        (point != -1).then_some((point >> 16) as i16 as i32)
    }
}

pub(crate) unsafe fn editor_rect(hwnd: HWND, g: Geo) -> RECT {
    let mut rect = g.editor();
    let wrapped = g.extra - g.counter;
    if wrapped <= 0 {
        return rect;
    }
    let rich = crate::rich::is_rich_editor(hwnd);
    let (Some(first), Some(second)) = (line_top(hwnd, rich, 0), line_top(hwnd, rich, 1)) else {
        return rect;
    };
    let advance = second - first;
    if advance <= 0 {
        return rect;
    }
    let lines =
        g.composer().visible_rows(crate::visual_system::text_scale(), rect.bottom - rect.top, advance);
    // Measure the whole visible block when there is another line below it.
    // Do not change the panel's height, the counter or the history viewport.
    let height = line_top(hwnd, rich, lines as usize).map_or(advance * lines, |next| next - first);
    let top = g.s(g.h - BOTTOM - wrapped);
    let bottom = g.s(g.h);
    if height > 0 && height <= bottom - top - g.s(8) {
        rect.top = (top + bottom - height + 1) / 2;
        rect.bottom = rect.top + height;
    }
    rect
}
