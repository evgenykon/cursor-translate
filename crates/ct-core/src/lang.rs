//! Определение языка и выбор направления перевода.

/// Есть ли в тексте кириллица.
pub fn has_cyrillic(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32, 0x0400..=0x04FF | 0x0500..=0x052F)
    })
}

/// Язык, на который переводим: `auto` → English для русского/кириллицы,
/// иначе Russian. `ru`/`en` — принудительно.
pub fn target_language(target_lang: &str, text: &str) -> &'static str {
    match target_lang.trim().to_ascii_lowercase().as_str() {
        "ru" | "russian" => "Russian",
        "en" | "english" => "English",
        _ => {
            if has_cyrillic(text) {
                "English"
            } else {
                "Russian"
            }
        }
    }
}

/// Обрезает текст до `max_chars` символов, добавляя пометку.
pub fn clamp_text(text: &str, max_chars: usize) -> (String, bool) {
    let count = text.chars().count();
    if count <= max_chars {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(max_chars).collect();
    (format!("{cut}…"), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_direction() {
        assert_eq!(target_language("auto", "Hello world"), "Russian");
        assert_eq!(target_language("auto", "Привет, мир"), "English");
        assert_eq!(target_language("ru", "Hello"), "Russian");
        assert_eq!(target_language("en", "Привет"), "English");
    }

    #[test]
    fn clamps_long_text() {
        let (t, cut) = clamp_text("абвгд", 3);
        assert!(cut);
        assert_eq!(t, "абв…");
        let (t2, cut2) = clamp_text("abc", 3);
        assert!(!cut2);
        assert_eq!(t2, "abc");
    }
}
