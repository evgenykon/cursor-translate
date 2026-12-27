//! «Облачко» с переводом: показывается у иконки в трее и «исходит» из неё
//! (треугольный хвостик указывает на иконку), как системный balloon.
//!
//! Окно — `WS_POPUP` с `WS_EX_NOACTIVATE`, показывается через `SW_SHOWNOACTIVATE`
//! и никогда не забирает фокус. Отрисовка — GDI (Segoe UI, ClearType) в двойном
//! буфере; скругление углов и тень — средствами DWM.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetMonitorInfoW, InvalidateRect,
    MonitorFromPoint, Polygon, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_TOP, DT_WORDBREAK, FF_DONTCARE, HDC, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetCursorPos, KillTimer, PostMessageW,
    RegisterClassExW, SetTimer, SetWindowPos, ShowWindow, CS_DROPSHADOW, HWND_TOPMOST,
    MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, WM_APP, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// Тёмная тема облачка: фон, оригинал, перевод, «Перевожу…», ошибка.
const BG_COLOR: COLORREF = COLORREF(0x00222222);
const ORIG_COLOR: COLORREF = COLORREF(0x00A8A8A8);
const TEXT_COLOR: COLORREF = COLORREF(0x00F2F2F2);
const LOADING_COLOR: COLORREF = COLORREF(0x009A9A9A);
const ERROR_COLOR: COLORREF = COLORREF(0x006E6EF0);

const POPUP_CLASS: PCWSTR = w!("CursorTranslatePopup");
const WM_POPUP_REFRESH: u32 = WM_APP + 10;
const WM_POPUP_HIDE: u32 = WM_APP + 11;
const TIMER_ID: usize = 1;
/// Через сколько секунд облачко закрывается само.
const AUTO_CLOSE: Duration = Duration::from_secs(30);
/// Защита от клика/клавиши, которыми пользователь ещё «закрывает» предыдущее действие.
const INPUT_GRACE: Duration = Duration::from_millis(200);

static POPUP_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Loading,
    Streaming,
    Done,
    Error,
}

#[derive(Debug, Clone)]
struct State {
    original: String,
    translation: String,
    error: String,
    status: Status,
    width: i32,
    anchor: POINT,
    /// Прямоугольник иконки в трее (l, t, r, b): к нему привязывается облачко.
    target: Option<(i32, i32, i32, i32)>,
    /// Хвостик: (x по центру, выходит ли снизу).
    tail: Option<(i32, bool)>,
    shown_at: Instant,
    visible: bool,
    /// Позиция окна уже залогирована (чтобы не писать на каждый токен стрима).
    placed_logged: bool,
}

#[derive(Debug, Clone)]
struct Snapshot {
    original: String,
    translation: String,
    error: String,
    status: Status,
    width: i32,
    anchor: POINT,
    target: Option<(i32, i32, i32, i32)>,
    tail: Option<(i32, bool)>,
    shown_at: Instant,
    visible: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn snapshot() -> Option<Snapshot> {
    let guard = STATE.lock().ok()?;
    guard.as_ref().map(|s| Snapshot {
        original: s.original.clone(),
        translation: s.translation.clone(),
        error: s.error.clone(),
        status: s.status,
        width: s.width,
        anchor: s.anchor,
        target: s.target,
        tail: s.tail,
        shown_at: s.shown_at,
        visible: s.visible,
    })
}

fn hwnd() -> Option<HWND> {
    let raw = POPUP_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        None
    } else {
        Some(HWND(raw as *mut core::ffi::c_void))
    }
}

fn post(msg: u32) {
    if let Some(h) = hwnd() {
        unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}

unsafe fn make_font(px: f32, scale: f32, weight: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    CreateFontW(
        -((px * scale).round() as i32),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        (FF_DONTCARE.0 | DEFAULT_PITCH.0) as u32,
        w!("Segoe UI"),
    )
}

unsafe fn measure_line(dc: HDC, font: windows::Win32::Graphics::Gdi::HFONT) -> i32 {
    let old = SelectObject(dc, HGDIOBJ(font.0));
    let mut probe: Vec<u16> = "Аy".encode_utf16().collect();
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 1000,
        bottom: 0,
    };
    DrawTextW(dc, &mut probe, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
    SelectObject(dc, old);
    r.bottom - r.top
}

unsafe fn measure_text(
    dc: HDC,
    font: windows::Win32::Graphics::Gdi::HFONT,
    text: &str,
    width: i32,
) -> i32 {
    let old = SelectObject(dc, HGDIOBJ(font.0));
    let mut buf: Vec<u16> = text.encode_utf16().collect();
    if buf.is_empty() {
        buf.push(b' ' as u16);
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width.max(10),
        bottom: 0,
    };
    DrawTextW(dc, &mut buf, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT);
    SelectObject(dc, old);
    r.bottom - r.top
}

struct Metrics {
    scale: f32,
    pad: i32,
    gap: i32,
    text_width: i32,
    orig_height: i32,
    /// Высота самой «пузырьковой» части без хвостика.
    bubble_height: i32,
}

/// Считает раскладку облачка: высота оригинала (не больше 2 строк), перевода и всего окна.
unsafe fn metrics(snap: &Snapshot, hwnd: HWND) -> Metrics {
    let scale = dpi_scale(hwnd);
    let pad = (14.0 * scale) as i32;
    let gap = (8.0 * scale) as i32;
    let text_width = (snap.width - 2 * pad).max(40);
    let f_orig = make_font(14.0, scale, 400);
    let f_trans = make_font(19.0, scale, 400);
    let dc = GetDC(None);
    let mem = CreateCompatibleDC(Some(dc));
    let orig_line = measure_line(mem, f_orig);
    let mut orig_height = 0;
    if !snap.original.is_empty() {
        let h = measure_text(mem, f_orig, &snap.original, text_width);
        orig_height = h.min(2 * orig_line);
    }
    let trans_text = body_text(snap);
    let trans_height = measure_text(mem, f_trans, trans_text, text_width).max(measure_line(mem, f_trans));
    let gap_after_orig = if orig_height > 0 { gap } else { 0 };
    let total = pad + orig_height + gap_after_orig + trans_height + pad;
    let _ = DeleteObject(HGDIOBJ(f_orig.0));
    let _ = DeleteObject(HGDIOBJ(f_trans.0));
    let _ = DeleteDC(mem);
    let _ = windows::Win32::Graphics::Gdi::ReleaseDC(None, dc);
    Metrics {
        scale,
        pad,
        gap,
        text_width,
        orig_height,
        bubble_height: total,
    }
}

fn body_text(snap: &Snapshot) -> &str {
    match snap.status {
        Status::Loading => "Перевожу…",
        Status::Error => {
            if snap.error.is_empty() {
                "Ошибка перевода"
            } else {
                &snap.error
            }
        }
        _ => {
            if snap.translation.is_empty() {
                "…"
            } else {
                &snap.translation
            }
        }
    }
}

fn body_color(snap: &Snapshot) -> COLORREF {
    match snap.status {
        Status::Loading => LOADING_COLOR,
        Status::Error => ERROR_COLOR,
        _ => TEXT_COLOR,
    }
}

fn work_area(pt: POINT) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

fn tail_height(scale: f32) -> i32 {
    (10.0 * scale).round() as i32
}

/// Позиционирует и перерисовывает облачко по текущему состоянию (в потоке цикла сообщений).
fn refresh(h: HWND) {
    let Some(snap) = snapshot() else { return };
    if !snap.visible {
        return;
    }
    unsafe {
        let m = metrics(&snap, h);
        let tail_h = tail_height(m.scale);
        let bubble_w = snap.width;
        let bubble_h = m.bubble_height;
        let win_h = bubble_h + tail_h;

        let ref_pt = match snap.target {
            Some((l, t, r, b)) if r > l && b > t => POINT {
                x: (l + r) / 2,
                y: (t + b) / 2,
            },
            _ => snap.anchor,
        };
        let work = work_area(ref_pt);
        let margin = 8;
        let min_x = work.left + margin;
        let max_x = (work.right - bubble_w - margin).max(min_x);

        let (x, y, at_bottom, tail_x);
        if let Some((l, t, r, b)) = snap.target.filter(|(l, t, r, b)| r > l && b > t) {
            // Привязка к иконке в трее: правый край облачка — по правому краю иконки,
            // облачко выше иконки (или ниже, если иконка в верхней части экрана),
            // хвостик указывает на центр иконки.
            let icon_cx = (l + r) / 2;
            x = (r - bubble_w).clamp(min_x, max_x);
            let icon_in_lower_half = (t + b) / 2 >= work.top + (work.bottom - work.top) / 2;
            if icon_in_lower_half {
                let above = t - bubble_h - tail_h;
                if above >= work.top + margin {
                    y = above;
                    at_bottom = true;
                } else {
                    y = work.top + margin;
                    at_bottom = false;
                }
            } else {
                let below = b + tail_h;
                if below + bubble_h + tail_h <= work.bottom - margin {
                    y = below;
                    at_bottom = false;
                } else {
                    y = work.bottom - margin - win_h;
                    at_bottom = true;
                }
            }
            tail_x = icon_cx.clamp(x + 16, x + bubble_w - 16);
        } else {
            // Оболочка не сообщила координаты иконки — как системный balloon:
            // правый нижний угол рабочей области, хвостик к правому краю.
            x = max_x;
            y = work.bottom - win_h - 12;
            at_bottom = true;
            tail_x = x + bubble_w - (28.0 * m.scale) as i32;
        }

        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, bubble_w, win_h, SWP_NOACTIVATE);
        if let Ok(mut guard) = STATE.lock() {
            if let Some(state) = guard.as_mut() {
                state.tail = Some((tail_x, at_bottom));
                if !state.placed_logged {
                    state.placed_logged = true;
                    ct_core::logging::info(&format!(
                        "облачко: окно ({x},{y}) {bubble_w}x{win_h}, хвост x={tail_x} {}",
                        if at_bottom { "снизу" } else { "сверху" }
                    ));
                }
            }
        }
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let _ = SetTimer(Some(h), TIMER_ID, 60, None);
        let _ = InvalidateRect(Some(h), None, false);
    }
}

fn paint(h: HWND) {
    let Some(snap) = snapshot() else { return };
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(h, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(h, &mut rc);
        let w = rc.right - rc.left;
        let ht = rc.bottom - rc.top;
        if w <= 0 || ht <= 0 {
            let _ = EndPaint(h, &ps);
            return;
        }
        let m = metrics(&snap, h);
        let tail_h = tail_height(m.scale);
        let tail_bottom = matches!(snap.tail, Some((_, true)));
        let top_off = if snap.tail.is_some() && !tail_bottom { tail_h } else { 0 };
        let bottom_off = if tail_bottom { tail_h } else { 0 };

        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, ht);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));

        // Фон — тёмный
        let white = CreateSolidBrush(BG_COLOR);
        FillRect(mem, &rc, white);
        let _ = SetBkMode(mem, TRANSPARENT);

        let f_orig = make_font(14.0, m.scale, 400);
        let f_trans = make_font(19.0, m.scale, 400);
        let mut y = top_off + m.pad;

        if !snap.original.is_empty() {
            SelectObject(mem, HGDIOBJ(f_orig.0));
            SetTextColor(mem, ORIG_COLOR);
            let mut buf: Vec<u16> = snap.original.encode_utf16().collect();
            let mut r = RECT {
                left: m.pad,
                top: y,
                right: m.pad + m.text_width,
                bottom: y + m.orig_height,
            };
            DrawTextW(mem, &mut buf, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_LEFT | DT_TOP);
            y += m.orig_height + m.gap;
        }

        SelectObject(mem, HGDIOBJ(f_trans.0));
        SetTextColor(mem, body_color(&snap));
        let mut buf: Vec<u16> = body_text(&snap).encode_utf16().collect();
        let mut r = RECT {
            left: m.pad,
            top: y,
            right: m.pad + m.text_width,
            bottom: ht - bottom_off - m.pad + 1,
        };
        DrawTextW(mem, &mut buf, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_LEFT | DT_TOP);

        // Хвостик-треугольник, указывающий на иконку в трее.
        if let Some((tx, at_bottom)) = snap.tail {
            let hw = (9.0 * m.scale).round() as i32;
            let pts = if at_bottom {
                [
                    POINT { x: tx - hw, y: ht - tail_h },
                    POINT { x: tx + hw, y: ht - tail_h },
                    POINT { x: tx, y: ht },
                ]
            } else {
                [
                    POINT { x: tx - hw, y: tail_h },
                    POINT { x: tx + hw, y: tail_h },
                    POINT { x: tx, y: 0 },
                ]
            };
            let old_brush = SelectObject(mem, HGDIOBJ(white.0));
            let _ = Polygon(mem, &pts);
            SelectObject(mem, old_brush);
        }
        let _ = DeleteObject(HGDIOBJ(white.0));

        let _ = BitBlt(hdc, 0, 0, w, ht, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(f_orig.0));
        let _ = DeleteObject(HGDIOBJ(f_trans.0));
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        let _ = EndPaint(h, &ps);
    }
}

fn hide_now(h: HWND) {
    unsafe {
        let _ = KillTimer(Some(h), TIMER_ID);
        let _ = ShowWindow(h, SW_HIDE);
    }
    if let Ok(mut guard) = STATE.lock() {
        if let Some(state) = guard.as_mut() {
            state.visible = false;
        }
    }
}

fn any_mouse_button_down() -> bool {
    unsafe {
        [0x01u8, 0x02, 0x04]
            .iter()
            .any(|vk| (GetAsyncKeyState(*vk as i32) as u16 & 0x8000) != 0)
    }
}

fn esc_down() -> bool {
    unsafe { (GetAsyncKeyState(0x1B) as u16 & 0x8000) != 0 }
}

fn timer_tick(h: HWND) {
    let Some(snap) = snapshot() else { return };
    if !snap.visible {
        return;
    }
    if snap.shown_at.elapsed() < INPUT_GRACE {
        return;
    }
    if esc_down() || any_mouse_button_down() || snap.shown_at.elapsed() >= AUTO_CLOSE {
        hide_now(h);
    }
}

unsafe extern "system" fn wnd_proc(h: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(h);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            hide_now(h);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ID {
                timer_tick(h);
            }
            LRESULT(0)
        }
        WM_POPUP_REFRESH => {
            refresh(h);
            LRESULT(0)
        }
        WM_POPUP_HIDE => {
            hide_now(h);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wparam, lparam) },
    }
}

/// Создаёт скрытое окно облачка. Вызывать один раз в потоке цикла сообщений
/// (до входа в цикл), чтобы окно получало сообщения из того же цикла, что и трей.
pub fn init() -> bool {
    if POPUP_HWND.load(Ordering::SeqCst) != 0 {
        return true;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return false;
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: POPUP_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let win = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            POPUP_CLASS,
            w!("Cursor Translate"),
            WS_POPUP,
            0,
            0,
            420,
            100,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(_) => return false,
        };
        // Скруглённые углы на Windows 11 (на 10 просто не сработает).
        let pref: u32 = DWMWCP_ROUND.0 as u32;
        let _ = DwmSetWindowAttribute(
            win,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        POPUP_HWND.store(win.0 as isize, Ordering::SeqCst);
        true
    }
}

/// Показывает облачко с оригиналом и «Перевожу…» у иконки в трее (`target` —
/// прямоугольник иконки, если оболочка его сообщает). Вызывается в момент
/// отправки текста в модель. Возвращает `false`, если окно не создано.
pub fn show_loading(
    original: &str,
    width_cfg: f32,
    target: Option<(i32, i32, i32, i32)>,
) -> bool {
    let Some(h) = hwnd() else { return false };
    let anchor = unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        pt
    };
    let scale = dpi_scale(h);
    let ref_pt = match target {
        Some((l, t, r, b)) => POINT {
            x: (l + r) / 2,
            y: (t + b) / 2,
        },
        None => anchor,
    };
    let work = work_area(ref_pt);
    let work_w = work.right - work.left;
    let width = ((width_cfg.max(200.0) * scale) as i32)
        .min(work_w - 40)
        .max(180);
    if let Ok(mut guard) = STATE.lock() {
        *guard = Some(State {
            original: original.trim().to_string(),
            translation: String::new(),
            error: String::new(),
            status: Status::Loading,
            width,
            anchor,
            target,
            tail: None,
            shown_at: Instant::now(),
            visible: true,
            placed_logged: false,
        });
    }
    ct_core::logging::info(&format!(
        "облачко: курсор ({},{}), трей {:?}, ширина {width}",
        anchor.x, anchor.y, target
    ));
    post(WM_POPUP_REFRESH);
    true
}

/// Дописывает порцию стрима.
pub fn append_delta(delta: &str) {
    if delta.is_empty() {
        return;
    }
    if let Ok(mut guard) = STATE.lock() {
        if let Some(state) = guard.as_mut() {
            if state.status == Status::Loading {
                state.status = Status::Streaming;
            }
            state.translation.push_str(delta);
            if state.status == Status::Streaming {
                // обновим shown_at, чтобы длинный перевод не закрылся на середине
                state.shown_at = Instant::now();
            }
        } else {
            return;
        }
    }
    post(WM_POPUP_REFRESH);
}

/// Перевод готов (стрим закончился).
pub fn set_done() {
    if let Ok(mut guard) = STATE.lock() {
        if let Some(state) = guard.as_mut() {
            state.status = Status::Done;
            state.shown_at = Instant::now();
        } else {
            return;
        }
    }
    post(WM_POPUP_REFRESH);
}

/// Ошибка перевода: показываем текст ошибки в облачке.
pub fn set_error(message: &str) {
    if let Ok(mut guard) = STATE.lock() {
        if let Some(state) = guard.as_mut() {
            state.status = Status::Error;
            state.error = message.to_string();
            state.shown_at = Instant::now();
        } else {
            return;
        }
    }
    post(WM_POPUP_REFRESH);
}

/// Скрывает облачко, если оно видно.
pub fn hide() {
    if let Ok(mut guard) = STATE.lock() {
        if let Some(state) = guard.as_mut() {
            state.visible = false;
        }
    }
    post(WM_POPUP_HIDE);
}
