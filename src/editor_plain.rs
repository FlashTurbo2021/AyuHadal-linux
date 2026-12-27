use windows::Win32::UI::Controls::RichEdit as rich;
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::SendMessageW};

// RichEdit probes even EM_REPLACESEL input for an RTF signature. The explicit
// SF_TEXT stream format is important for articles whose first example starts
// directly with "{\rtf". The callback and buffer live for this SendMessage.
pub(crate) unsafe fn stream_plain(field: HWND, text: &str, selection: bool) -> bool {
    unsafe extern "system" fn copy(
        cookie: usize,
        buffer: *mut u8,
        capacity: i32,
        written: *mut i32,
    ) -> u32 {
        let remaining = &mut *(cookie as *mut &[u16]);
        let n = remaining.len().min(capacity.max(0) as usize / 2);
        if n > 0 {
            std::ptr::copy_nonoverlapping(remaining.as_ptr().cast::<u8>(), buffer, n * 2);
            *remaining = &remaining[n..];
        }
        *written = (n * 2) as i32;
        0
    }
    let mut data: Vec<u16> = text
        .encode_utf16()
        .map(|u| if u == 10 { 13 } else { u })
        .collect();
    let mut remaining = data.as_slice();
    let mut stream = rich::EDITSTREAM {
        dwCookie: (&mut remaining as *mut &[u16]) as usize,
        dwError: 0,
        pfnCallback: Some(copy),
    };
    let format = rich::SF_TEXT | rich::SF_UNICODE | if selection { rich::SFF_SELECTION } else { 0 };
    SendMessageW(
        field,
        rich::EM_STREAMIN,
        format as usize,
        (&mut stream as *mut _) as isize,
    );
    let complete = stream.dwError == 0 && remaining.is_empty();
    data.fill(0);
    complete
}
