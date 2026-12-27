//! Захват выделенного текста: UI Automation → Ctrl+C (буфер сохраняется) → ошибка.
//! Вместе с текстом UIA отдаёт прямоугольник выделения — по нему облачко встаёт
//! так, чтобы не перекрывать выделенный текст.

use crate::clipboard;
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextRange, TreeScope_Descendants, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId, UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Откуда взялся текст.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Uia,
    Clipboard,
}

impl Source {
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::Uia => "uia",
            Source::Clipboard => "clipboard",
        }
    }
}

/// Прямоугольник выделенного текста в экранных координатах.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl SelectionRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn is_sane(&self) -> bool {
        self.width() > 0 && self.height() > 0 && self.left > -20_000 && self.top > -20_000
    }
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub text: String,
    pub source: Source,
    pub rect: Option<SelectionRect>,
}

/// Пытается получить выделенный текст в сфокусированном элементе через UI Automation.
/// Не трогает буфер обмена. `None` — приложение не поддерживает TextPattern
/// или ничего не выделено.
pub fn uia_selection() -> Option<(String, Option<SelectionRect>)> {
    match uia_selection_inner() {
        Ok(found) => Some(found),
        Err(why) => {
            ct_core::logging::info(&format!("uia: {why}"));
            None
        }
    }
}

fn variant_bool(value: bool) -> VARIANT {
    let mut var = VARIANT::default();
    unsafe {
        let inner: &mut windows::Win32::System::Variant::VARIANT_0_0 = &mut var.Anonymous.Anonymous;
        inner.vt = VT_BOOL;
        inner.Anonymous.boolVal = VARIANT_BOOL(if value { -1 } else { 0 });
    }
    var
}

fn variant_i32(value: i32) -> VARIANT {
    let mut var = VARIANT::default();
    unsafe {
        let inner: &mut windows::Win32::System::Variant::VARIANT_0_0 = &mut var.Anonymous.Anonymous;
        inner.vt = VT_I4;
        inner.Anonymous.lVal = value;
    }
    var
}

/// Объединяет прямоугольники диапазона (`GetBoundingRectangles` отдаёт массив
/// четверок double: x, y, width, height — по одной на строку).
fn range_rect(range: &IUIAutomationTextRange) -> Option<SelectionRect> {
    unsafe {
        let psa = range.GetBoundingRectangles().ok()?;
        if psa.is_null() {
            return None;
        }
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if SafeArrayAccessData(psa, &mut data).is_err() {
            let _ = SafeArrayDestroy(psa);
            return None;
        }
        let lb = SafeArrayGetLBound(psa, 1).unwrap_or(0);
        let ub = SafeArrayGetUBound(psa, 1).unwrap_or(-1);
        let count = if ub >= lb { (ub - lb + 1) as usize } else { 0 };
        let floats = data as *const f64;
        let mut acc: Option<SelectionRect> = None;
        let mut i = 0usize;
        while i + 3 < count {
            let x = *floats.add(i);
            let y = *floats.add(i + 1);
            let w = *floats.add(i + 2);
            let h = *floats.add(i + 3);
            i += 4;
            if w > 0.0 && h > 0.0 {
                let r = SelectionRect {
                    left: x.floor() as i32,
                    top: y.floor() as i32,
                    right: (x + w).ceil() as i32,
                    bottom: (y + h).ceil() as i32,
                };
                if r.is_sane() {
                    acc = Some(match acc {
                        None => r,
                        Some(a) => SelectionRect {
                            left: a.left.min(r.left),
                            top: a.top.min(r.top),
                            right: a.right.max(r.right),
                            bottom: a.bottom.max(r.bottom),
                        },
                    });
                }
            }
        }
        let _ = SafeArrayUnaccessData(psa);
        let _ = SafeArrayDestroy(psa);
        acc
    }
}

/// Текст выделения через `TextPattern` конкретного элемента + его прямоугольник.
fn selection_of(element: &IUIAutomationElement) -> Option<(String, Option<SelectionRect>)> {
    unsafe {
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = pattern.GetSelection().ok()?;
        let len = ranges.Length().ok()?;
        let mut out = String::new();
        let mut rect: Option<SelectionRect> = None;
        for i in 0..len {
            if let Ok(range) = ranges.GetElement(i) {
                if let Ok(text) = range.GetText(-1) {
                    out.push_str(&text.display().to_string());
                }
                if let Some(r) = range_rect(&range) {
                    rect = Some(match rect {
                        None => r,
                        Some(a) => SelectionRect {
                            left: a.left.min(r.left),
                            top: a.top.min(r.top),
                            right: a.right.max(r.right),
                            bottom: a.bottom.max(r.bottom),
                        },
                    });
                }
            }
        }
        Some((out, rect))
    }
}

fn uia_selection_inner() -> Result<(String, Option<SelectionRect>), String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Result<(String, Option<SelectionRect>), String> {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance: {e}"))?;

            // 1. Сфокусированный элемент: в EDIT/RICHEDIT/Word/Notepad TextPattern
            // уже содержит выделение.
            if let Ok(focused) = automation.GetFocusedElement() {
                if let Some((text, rect)) = selection_of(&focused) {
                    if !text.trim().is_empty() {
                        return Ok((text, rect));
                    }
                }
            }

            // 2. Chromium/Electron: фокус остаётся на окне-панели, а TextPattern
            // живёт на вложенном Document. Ищем первый элемент под окном,
            // у которого есть TextPattern.
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return Err("нет активного окна".into());
            }
            let root = automation
                .ElementFromHandle(hwnd)
                .map_err(|e| format!("ElementFromHandle: {e}"))?;
            if let Some((text, rect)) = selection_of(&root) {
                if !text.trim().is_empty() {
                    return Ok((text, rect));
                }
            }
            // Сначала Document (Chromium/Electron), затем любой элемент с TextPattern.
            let candidates = [
                (UIA_ControlTypePropertyId, variant_i32(UIA_DocumentControlTypeId.0)),
                (UIA_IsTextPatternAvailablePropertyId, variant_bool(true)),
            ];
            for (prop, value) in candidates {
                let Ok(condition) = automation.CreatePropertyCondition(prop, &value) else {
                    continue;
                };
                if let Ok(el) = root.FindFirst(TreeScope_Descendants, &condition) {
                    if let Some((text, rect)) = selection_of(&el) {
                        if !text.trim().is_empty() {
                            return Ok((text, rect));
                        }
                    }
                }
            }
            Err("в активном окне нет элемента с выделенным текстом".into())
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}

/// Полный захват: UIA, затем Ctrl+C с возвратом буфера.
pub fn capture_selection(max_chars: usize) -> Result<Capture, String> {
    let raw = match uia_selection() {
        Some((text, rect)) => Capture {
            text,
            source: Source::Uia,
            rect,
        },
        None => match clipboard::copy_selection(350) {
            Some(text) => Capture {
                text,
                source: Source::Clipboard,
                rect: None,
            },
            None => return Err("Не удалось получить выделенный текст".into()),
        },
    };
    let (clamped, cut) = ct_core::lang::clamp_text(raw.text.trim(), max_chars);
    if cut {
        ct_core::logging::info(&format!(
            "выделенный текст длиннее {max_chars} символов — обрезан"
        ));
    }
    Ok(Capture {
        text: clamped,
        source: raw.source,
        rect: raw.rect,
    })
}
