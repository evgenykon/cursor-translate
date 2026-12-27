//! Буфер обмена: чтение/запись Unicode-текста и отправка Ctrl+C в активное окно.

use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
    VK_C,
};

/// Открывает буфер обмена с несколькими попытками: его может держать другое приложение.
fn open_with_retry() -> bool {
    for _ in 0..15 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        sleep(Duration::from_millis(10));
    }
    false
}

/// Читает CF_UNICODETEXT из буфера обмена.
pub fn get_text() -> Option<String> {
    unsafe {
        if !open_with_retry() {
            return None;
        }
        let result = if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() {
            GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|handle: HANDLE| {
                let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(handle.0));
                if ptr.is_null() {
                    return None;
                }
                let mut len = 0usize;
                let wide = ptr as *const u16;
                while *wide.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(wide, len);
                let text = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(handle.0));
                Some(text)
            })
        } else {
            None
        };
        let _ = CloseClipboard();
        result
    }
}

/// Кладёт текст в буфер обмена как CF_UNICODETEXT (перезаписывает содержимое).
pub fn set_text(text: &str) -> bool {
    unsafe {
        if !open_with_retry() {
            return false;
        }
        let mut ok = false;
        if EmptyClipboard().is_ok() {
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            wide.push(0);
            let bytes = wide.len() * size_of::<u16>();
            if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
                let ptr = GlobalLock(mem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, bytes);
                    let _ = GlobalUnlock(mem);
                    if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).is_ok() {
                        ok = true;
                    } else {
                        let _ = GlobalFree(Some(mem));
                    }
                }
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Текущий номер последовательности буфера обмена — меняется при каждой записи.
pub fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn key_event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Отправляет Ctrl+C в активное окно (свой ввод игнорируем — окно не наше).
pub fn send_ctrl_c() -> bool {
    let inputs = [
        key_event(VK_CONTROL, false),
        key_event(VK_C, false),
        key_event(VK_C, true),
        key_event(VK_CONTROL, true),
    ];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

/// Читает выделенный текст через Ctrl+C, сохраняя и возвращая прежний буфер.
///
/// Возвращает `None`, если буфер не изменился за `wait_ms` (приложение не
/// скопировало выделение) или в буфере оказался пустой текст.
pub fn copy_selection(wait_ms: u64) -> Option<String> {
    let previous = get_text();
    let seq_before = sequence_number();
    if !send_ctrl_c() {
        return None;
    }
    let mut waited = 0u64;
    let mut captured: Option<String> = None;
    while waited <= wait_ms {
        sleep(Duration::from_millis(15));
        waited += 15;
        if sequence_number() != seq_before {
            captured = get_text();
            break;
        }
    }
    // Возвращаем буфер как было (если там что-то было).
    if let Some(prev) = previous {
        if sequence_number() != seq_before {
            set_text(&prev);
        }
    }
    captured.filter(|t| !t.trim().is_empty())
}
