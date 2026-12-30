// Module đọc/ghi Win32 Clipboard chuẩn UTF-16 (hỗ trợ đầy đủ tiếng Việt & TSV bảng tính)
use std::ptr::{copy_nonoverlapping, null_mut};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::{
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
};

const CF_UNICODETEXT_FMT: u32 = 13;

fn open_clipboard_retry() -> Result<(), String> {
    for _ in 0..10 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(12));
    }
    Err("Không thể khóa Win32 Clipboard (đang bị tiến trình khác chiếm giữ)".to_string())
}

/// Đọc chuỗi UTF-16 từ Win32 Clipboard
pub fn read_text() -> Result<String, String> {
    open_clipboard_retry()?;
    let result = unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT) == 0 {
            Ok(String::new())
        } else {
            let handle = GetClipboardData(CF_UNICODETEXT_FMT);
            if handle.is_null() {
                Ok(String::new())
            } else {
                let ptr = GlobalLock(handle) as *const u16;
                if ptr.is_null() {
                    Err("GlobalLock clipboard thất bại".to_string())
                } else {
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let text = String::from_utf16_lossy(slice);
                    GlobalUnlock(handle);
                    Ok(text)
                }
            }
        }
    };
    unsafe {
        CloseClipboard();
    }
    result
}

/// Ghi chuỗi UTF-16 vào Win32 Clipboard
pub fn write_text(text: &str) -> Result<usize, String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    open_clipboard_retry()?;
    let result = unsafe {
        if EmptyClipboard() == 0 {
            Err("EmptyClipboard thất bại".to_string())
        } else {
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                Err("GlobalAlloc thất bại".to_string())
            } else {
                let ptr = GlobalLock(hmem) as *mut u16;
                if ptr.is_null() {
                    Err("GlobalLock thất bại khi ghi clipboard".to_string())
                } else {
                    copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
                    GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT_FMT, hmem).is_null() {
                        Err("SetClipboardData thất bại".to_string())
                    } else {
                        Ok(text.chars().count())
                    }
                }
            }
        }
    };
    unsafe {
        CloseClipboard();
    }
    result
}
