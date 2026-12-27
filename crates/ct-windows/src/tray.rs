//! Иконка в трее, скрытое окно-приёмник сообщений, горячая клавиша и трей-меню.
//! Написано на голом Win32 (Shell_NotifyIconW), без GUI-фреймворка.

use crate::hotkey::{self, ParsedHotkey, HOTKEY_ID};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM, ERROR_ALREADY_EXISTS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, ShellExecuteW, NIF_ICON, NIF_INFO, NIF_MESSAGE,
    NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, IDI_APPLICATION,
    MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const CMD_TRANSLATE: usize = 1;
const CMD_OPEN_LOG: usize = 2;
const CMD_EXIT: usize = 3;

static HWND_GLOBAL: AtomicIsize = AtomicIsize::new(0);
static ON_TRIGGER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);
static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Последний известный прямоугольник иконки в трее: оболочка может отдавать его
/// не всегда (например, возвращать пустой), поэтому запоминаем удачный ответ.
static ICON_RECT_CACHE: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

thread_local! {
    static HOTKEY_SPEC: RefCell<String> = const { RefCell::new(String::new()) };
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

fn copy_into(dst: &mut [u16], text: &str) {
    let w: Vec<u16> = text.encode_utf16().take(dst.len().saturating_sub(1)).collect();
    dst[..w.len()].copy_from_slice(&w);
}

fn base_nid() -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = HWND(HWND_GLOBAL.load(Ordering::SeqCst) as *mut core::ffi::c_void);
    nid.uID = TRAY_ICON_ID;
    nid
}

fn tray_add(tooltip: &str, hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> bool {
    let mut nid = base_nid();
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = hicon;
    copy_into(&mut nid.szTip, tooltip);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() }
}

fn tray_destroy() {
    let nid = base_nid();
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Меняет подсказку при наведении на иконку в трее. Можно звать из любого потока.
pub fn set_tooltip(text: &str) {
    if HWND_GLOBAL.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut nid = base_nid();
    nid.uFlags = NIF_TIP;
    copy_into(&mut nid.szTip, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Показывает всплывающее уведомление Windows (тост) рядом с треем.
pub fn notify(title: &str, body: &str) {
    if HWND_GLOBAL.load(Ordering::SeqCst) == 0 {
        return;
    }
    let mut nid = base_nid();
    nid.uFlags = NIF_INFO;
    copy_into(&mut nid.szInfoTitle, title);
    copy_into(&mut nid.szInfo, body);
    nid.dwInfoFlags = NIIF_INFO;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Прямоугольник иконки в трее (l, t, r, b), если оболочка его сообщает.
/// У стандартного Explorer это позиция иконки в панели задач; у сторонних
/// оболочек может вернуться ошибка — тогда `None`.
pub fn icon_rect() -> Option<(i32, i32, i32, i32)> {
    let raw = HWND_GLOBAL.load(Ordering::SeqCst);
    if raw == 0 {
        return None;
    }
    let ident = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: HWND(raw as *mut core::ffi::c_void),
        uID: TRAY_ICON_ID,
        guidItem: windows::core::GUID::zeroed(),
    };
    let fresh = unsafe {
        match Shell_NotifyIconGetRect(&ident) {
            Ok(r) if r.right > r.left && r.bottom > r.top => Some((r.left, r.top, r.right, r.bottom)),
            Ok(_) => None,
            Err(e) => {
                ct_core::logging::info(&format!("Shell_NotifyIconGetRect: {e}"));
                None
            }
        }
    };
    if let Ok(mut cache) = ICON_RECT_CACHE.lock() {
        if let Some(rect) = fresh {
            *cache = Some(rect);
        }
        return fresh.or(*cache);
    }
    fresh
}

/// `true` — этот процесс первый; `false` — копия уже запущена.
pub fn acquire_single_instance(name: &str) -> bool {
    let name_w = wide(name);
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name_w.as_ptr())) {
            Ok(_handle) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => true,
        }
    }
}

fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let hotkey_display = HOTKEY_SPEC.with(|s| s.borrow().clone());
        let translate_label = format!("Перевести выделенное\t{hotkey_display}");
        let labels = [
            (CMD_TRANSLATE, translate_label),
            (CMD_OPEN_LOG, "Открыть лог".to_string()),
            (CMD_EXIT, "Выход".to_string()),
        ];
        for (i, (id, label)) in labels.iter().enumerate() {
            let w = wide(label);
            let _ = AppendMenuW(menu, MF_STRING, *id, PCWSTR(w.as_ptr()));
            if i == 1 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

fn trigger() {
    if let Ok(guard) = ON_TRIGGER.lock() {
        if let Some(cb) = guard.as_ref() {
            cb();
        }
    }
}

fn open_log() {
    let path = LOG_PATH.lock().ok().and_then(|p| p.clone());
    if let Some(path) = path {
        let file = wide(&path.to_string_lossy());
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY_CALLBACK => {
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                trigger();
                return LRESULT(0);
            }
            if event == WM_RBUTTONUP {
                show_menu(hwnd);
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            ct_core::logging::info(&format!(
                "WM_HOTKEY wparam={} lparam={}",
                wparam.0, lparam.0
            ));
            if wparam.0 == HOTKEY_ID as usize {
                trigger();
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match (wparam.0 & 0xFFFF) as usize {
                CMD_TRANSLATE => trigger(),
                CMD_OPEN_LOG => open_log(),
                CMD_EXIT => {
                    unsafe { PostQuitMessage(0) };
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

const WM_LBUTTONDBLCLK: u32 = 0x0203;

/// Запускает трей-приложение и блокируется в цикле сообщений до «Выход».
pub fn run(
    hotkey_spec: &str,
    on_trigger: Box<dyn Fn() + Send + Sync>,
    log_path: PathBuf,
) -> Result<(), String> {
    let parsed: ParsedHotkey = hotkey::parse(hotkey_spec)?;
    *ON_TRIGGER.lock().map_err(|e| e.to_string())? = Some(on_trigger);
    *LOG_PATH.lock().map_err(|e| e.to_string())? = Some(log_path);
    HOTKEY_SPEC.with(|s| *s.borrow_mut() = parsed.display());

    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
        let class_name = wide("CursorTranslateHiddenWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err("не удалось зарегистрировать класс окна".into());
        }
        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            w!("Cursor Translate"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| format!("не удалось создать скрытое окно: {e}"))?;
        HWND_GLOBAL.store(hwnd.0 as isize, Ordering::SeqCst);

        hotkey::register(hwnd, &parsed)?;

        let hicon = LoadIconW(None, IDI_APPLICATION).map_err(|e| format!("иконка трея: {e}"))?;
        if !tray_add(&format!("Cursor Translate ({})", parsed.display()), hicon) {
            return Err("не удалось добавить иконку в трей".into());
        }
        ct_core::logging::info(&format!(
            "трей запущен: хоткей {}, иконка добавлена",
            parsed.display()
        ));
        match icon_rect() {
            Some((l, t, r, b)) => ct_core::logging::info(&format!(
                "иконка трея: ({l},{t})–({r},{b})"
            )),
            None => ct_core::logging::info(
                "оболочка не сообщает координаты иконки трея — облачко встанет в правый нижний угол",
            ),
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        tray_destroy();
        hotkey::unregister(hwnd);
    }
    Ok(())
}
