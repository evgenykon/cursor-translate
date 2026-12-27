//! Захват выделенного текста: UI Automation → Ctrl+C (буфер сохраняется) → ошибка.

use crate::clipboard;
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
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

#[derive(Debug, Clone)]
pub struct Capture {
    pub text: String,
    pub source: Source,
}

/// Пытается получить выделенный текст в сфокусированном элементе через UI Automation.
/// Не трогает буфер обмена. `None` — приложение не поддерживает TextPattern
/// или ничего не выделено.
pub fn uia_selection() -> Option<String> {
    match uia_selection_inner() {
        Ok(text) => Some(text),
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

/// Текст выделения через `TextPattern` конкретного элемента.
fn selection_of(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = pattern.GetSelection().ok()?;
        let len = ranges.Length().ok()?;
        let mut out = String::new();
        for i in 0..len {
            if let Ok(range) = ranges.GetElement(i) {
                if let Ok(text) = range.GetText(-1) {
                    out.push_str(&text.display().to_string());
                }
            }
        }
        Some(out)
    }
}

fn uia_selection_inner() -> Result<String, String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Result<String, String> {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance: {e}"))?;

            // 1. Сфокусированный элемент: в EDIT/RICHEDIT/Word/Notepad TextPattern
            // уже содержит выделение.
            if let Ok(focused) = automation.GetFocusedElement() {
                if let Some(text) = selection_of(&focused) {
                    if !text.trim().is_empty() {
                        return Ok(text);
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
            if let Some(text) = selection_of(&root) {
                if !text.trim().is_empty() {
                    return Ok(text);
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
                    if let Some(text) = selection_of(&el) {
                        if !text.trim().is_empty() {
                            return Ok(text);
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
        Some(text) => Capture {
            text,
            source: Source::Uia,
        },
        None => match clipboard::copy_selection(350) {
            Some(text) => Capture {
                text,
                source: Source::Clipboard,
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
    })
}
