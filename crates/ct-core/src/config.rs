use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Настройки приложения. Лежат в `%APPDATA%\CursorTranslate\config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Глобальная горячая клавиша, например `Ctrl+Alt+Space`.
    pub hotkey: String,
    /// `auto` (кириллица → English, иначе → Russian), `ru` или `en`.
    pub target_lang: String,
    /// Цепочка бесплатных моделей OpenRouter: первая рабочая и отвечает.
    pub models: Vec<String>,
    pub max_tokens: u32,
    pub reasoning_effort: String,
    /// Сколько секунд не пробовать модель, получившую 429/5xx.
    pub cooldown_s: u64,
    /// Максимальная длина выделенного текста, символы.
    pub max_chars: usize,
    pub timeout_ms: u64,
    pub popup_width: f32,
    /// Ключ OpenRouter. Обычно пустой: берётся из окружения или openrouter-tray.
    pub api_key: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+Space".into(),
            target_lang: "auto".into(),
            models: vec![
                "nvidia/nemotron-3.5-super-vl:free".into(),
                "prime-intellect/intellect-4:free".into(),
                "recursive/flint-v1.1:free".into(),
                "google/gemma-4-31b-it:free".into(),
                "z-ai/glm-5.3:free".into(),
            ],
            max_tokens: 800,
            reasoning_effort: "minimal".into(),
            cooldown_s: 60,
            max_chars: 200,
            timeout_ms: 20_000,
            popup_width: 420.0,
            api_key: String::new(),
        }
    }
}

/// `%APPDATA%\CursorTranslate` (или `CURSOR_TRANSLATE_HOME`, если задан — для тестов).
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CURSOR_TRANSLATE_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(appdata).join("CursorTranslate")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

impl Config {
    /// Читает конфиг; если файла нет — создаёт со значениями по умолчанию.
    pub fn load_or_create() -> Self {
        let path = config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            match serde_json::from_str::<Config>(&raw) {
                Ok(cfg) => return cfg,
                Err(e) => {
                    crate::logging::warn(&format!("config.json не разобран: {e}; беру значения по умолчанию"));
                }
            }
        }
        let cfg = Config::default();
        cfg.save();
        cfg
    }

    pub fn save(&self) {
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match serde_json::to_string_pretty(self) {
            Ok(text) => {
                if let Err(e) = fs::write(&path, text) {
                    crate::logging::warn(&format!("не удалось записать {}: {e}", path.display()));
                }
            }
            Err(e) => crate::logging::warn(&format!("config не сериализуется: {e}")),
        }
    }

    /// Ключ OpenRouter: свой конфиг → `OPENROUTER_API_KEY` → `openrouter-tray`.
    pub fn resolve_api_key(&self) -> Option<String> {
        if !self.api_key.trim().is_empty() {
            return Some(self.api_key.trim().to_string());
        }
        if let Ok(key) = std::env::var("OPENROUTER_API_KEY") {
            if !key.trim().is_empty() {
                return Some(key.trim().to_string());
            }
        }
        let appdata = std::env::var("APPDATA").ok()?;
        let tray_cfg = PathBuf::from(appdata).join("OpenRouterTray").join("config.json");
        let raw = fs::read_to_string(tray_cfg).ok()?;
        let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let key = v.get("api_key")?.as_str()?.trim().to_string();
        if key.is_empty() {
            None
        } else {
            Some(key)
        }
    }
}
