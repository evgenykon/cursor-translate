//! Разбор строки горячей клавиши (`Ctrl+Alt+T`) и её регистрация.

#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
#[cfg(windows)]
use windows::Win32::Foundation::HWND;

/// Идентификатор хоткея в очереди сообщений.
pub const HOTKEY_ID: i32 = 1;

/// Модификаторы и виртуальный код клавиши, разобранные из строки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
    pub key_name: String,
}

/// Разбирает `Ctrl+Alt+T`, `Ctrl+Shift+F1`, `Alt+Space` и т.п.
pub fn parse(spec: &str) -> Result<ParsedHotkey, String> {
    let mut hk = ParsedHotkey {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        vk: 0,
        key_name: String::new(),
    };
    let parts: Vec<&str> = spec.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("пустая горячая клавиша".into());
    }
    for (i, part) in parts.iter().enumerate() {
        let low = part.to_ascii_lowercase();
        let is_last = i == parts.len() - 1;
        match low.as_str() {
            "ctrl" | "control" => hk.ctrl = true,
            "alt" => hk.alt = true,
            "shift" => hk.shift = true,
            "win" | "super" | "meta" => hk.win = true,
            _ if is_last => {
                hk.vk = key_to_vk(part)?;
                hk.key_name = part.to_uppercase();
            }
            _ => return Err(format!("неизвестный модификатор: {part}")),
        }
    }
    if hk.vk == 0 {
        return Err(format!("в '{spec}' нет самой клавиши (нужно, например, Ctrl+Alt+T)"));
    }
    Ok(hk)
}

fn key_to_vk(key: &str) -> Result<u32, String> {
    let upper = key.to_uppercase();
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() || c.is_ascii_digit() {
            return Ok(c as u32);
        }
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Ok(0x70 + n - 1);
            }
        }
    }
    match upper.as_str() {
        "SPACE" => Ok(0x20),
        "TAB" => Ok(0x09),
        "ENTER" | "RETURN" => Ok(0x0D),
        "ESC" | "ESCAPE" => Ok(0x1B),
        "BACKSPACE" => Ok(0x08),
        "INSERT" | "INS" => Ok(0x2D),
        "DELETE" | "DEL" => Ok(0x2E),
        "HOME" => Ok(0x24),
        "END" => Ok(0x23),
        "PAGEUP" | "PGUP" => Ok(0x21),
        "PAGEDOWN" | "PGDN" => Ok(0x22),
        "LEFT" => Ok(0x25),
        "UP" => Ok(0x26),
        "RIGHT" => Ok(0x27),
        "DOWN" => Ok(0x28),
        other => Err(format!("неизвестная клавиша: {other}")),
    }
}

#[cfg(windows)]
impl ParsedHotkey {
    pub fn modifiers(&self) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT.0;
        if self.ctrl {
            m |= MOD_CONTROL.0;
        }
        if self.alt {
            m |= MOD_ALT.0;
        }
        if self.shift {
            m |= MOD_SHIFT.0;
        }
        if self.win {
            m |= MOD_WIN.0;
        }
        HOT_KEY_MODIFIERS(m)
    }

    /// Человекочитаемая подпись, например `Ctrl+Alt+T`.
    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(self.key_name.clone());
        parts.join("+")
    }
}

/// Регистрирует глобальную клавишу на скрытом окне `hwnd`.
#[cfg(windows)]
pub fn register(hwnd: HWND, hk: &ParsedHotkey) -> Result<(), String> {
    unsafe {
        RegisterHotKey(Some(hwnd), HOTKEY_ID, hk.modifiers(), hk.vk)
            .map_err(|e| format!("не удалось занять клавишу {}: {e}", hk.display()))
    }
}

/// Снимает регистрацию (при выходе; ОС снимает и сама при завершении процесса).
#[cfg(windows)]
pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey(Some(hwnd), HOTKEY_ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ctrl_alt_t() {
        let hk = parse("Ctrl+Alt+T").unwrap();
        assert!(hk.ctrl && hk.alt && !hk.shift && !hk.win);
        assert_eq!(hk.vk, 'T' as u32);
        assert_eq!(hk.display(), "Ctrl+Alt+T");
    }

    #[test]
    fn parses_ctrl_alt_space() {
        let hk = parse("Ctrl+Alt+Space").unwrap();
        assert!(hk.ctrl && hk.alt);
        assert_eq!(hk.vk, 0x20);
        assert_eq!(hk.display(), "Ctrl+Alt+SPACE");
    }

    #[test]
    fn parses_function_key_and_space() {
        assert_eq!(parse("Ctrl+Shift+F5").unwrap().vk, 0x74);
        assert_eq!(parse("Alt+Space").unwrap().vk, 0x20);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("").is_err());
        assert!(parse("Ctrl+Alt").is_err());
        assert!(parse("Ctrl+Alt+НетТакой").is_err());
    }
}
