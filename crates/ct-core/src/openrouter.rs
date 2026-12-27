//! Клиент OpenRouter: бесплатные модели (`:free`), SSE-стрим, ротация моделей
//! с cooldown, LRU-кэш переводов.

use crate::config::Config;
use crate::lang;
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";
const CACHE_CAP: usize = 100;

#[derive(Debug, Clone)]
pub struct Translation {
    pub text: String,
    pub model: String,
    pub from_cache: bool,
    /// Время до первого токена (сек), 0 для кэша.
    pub ttft_s: f64,
    pub total_s: f64,
}

#[derive(Debug, Clone)]
pub struct TranslateError(pub String);

impl std::fmt::Display for TranslateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

enum AttemptErr {
    /// Модель временно недоступна — можно пробовать следующую.
    Retryable(String),
    /// Ошибка не про модель (нет ключа, сеть, 401) — дальше пробовать бессмысленно.
    Fatal(String),
}

pub struct Translator {
    cfg: Config,
    api_key: String,
    cooldown: Mutex<HashMap<String, Instant>>,
    cache: Mutex<Vec<(String, String)>>,
}

fn prompt(target: &str) -> String {
    format!(
        "You are a translation engine. Translate the user's text into {target}. Output only the translation, no explanations, no quotes."
    )
}

impl Translator {
    pub fn new(cfg: Config) -> Result<Self, TranslateError> {
        let api_key = cfg
            .resolve_api_key()
            .ok_or_else(|| TranslateError("Нет ключа OpenRouter".into()))?;
        Ok(Self {
            cfg,
            api_key,
            cooldown: Mutex::new(HashMap::new()),
            cache: Mutex::new(Vec::new()),
        })
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    fn cache_key(text: &str, target: &str) -> String {
        format!("{target}\u{1}{text}")
    }

    fn cache_get(&self, key: &str) -> Option<String> {
        let cache = self.cache.lock().ok()?;
        cache.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    fn cache_put(&self, key: String, value: String) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|(k, _)| k != &key);
            cache.push((key, value));
            while cache.len() > CACHE_CAP {
                cache.remove(0);
            }
        }
    }

    fn in_cooldown(&self, model: &str) -> bool {
        let now = Instant::now();
        self.cooldown
            .lock()
            .ok()
            .and_then(|mut map| {
                map.retain(|_, until| *until > now);
                map.get(model).copied()
            })
            .is_some_and(|until| until > now)
    }

    fn mark_cooldown(&self, model: &str) {
        if let Ok(mut map) = self.cooldown.lock() {
            map.insert(model.to_string(), Instant::now() + Duration::from_secs(self.cfg.cooldown_s));
        }
    }

    /// Переводит текст, вызывая `on_delta` по мере прихода токенов.
    /// Возвращает готовый перевод либо ошибку с понятным текстом.
    pub fn translate(
        &self,
        text: &str,
        target_lang_override: Option<&str>,
        on_delta: &mut dyn FnMut(&str),
    ) -> Result<Translation, TranslateError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(TranslateError("Нет текста для перевода".into()));
        }
        let (clipped, _was_cut) = lang::clamp_text(text, self.cfg.max_chars);
        let target = target_lang_override
            .filter(|s| !s.trim().is_empty())
            .map(|s| lang::target_language(s, text).to_string())
            .unwrap_or_else(|| lang::target_language(&self.cfg.target_lang, text).to_string());

        let key = Self::cache_key(&clipped, &target);
        if let Some(hit) = self.cache_get(&key) {
            on_delta(&hit);
            return Ok(Translation {
                text: hit,
                model: "cache".into(),
                from_cache: true,
                ttft_s: 0.0,
                total_s: 0.0,
            });
        }

        let started = Instant::now();
        let mut last_err = String::from("нет доступных моделей");
        let mut tried = 0usize;
        for model in &self.cfg.models {
            if self.in_cooldown(model) {
                continue;
            }
            tried += 1;
            match self.attempt(model, &clipped, &target, on_delta) {
                Ok((out, ttft)) => {
                    if out.trim().is_empty() {
                        last_err = format!("{model}: пустой ответ");
                        self.mark_cooldown(model);
                        continue;
                    }
                    self.cache_put(key, out.clone());
                    return Ok(Translation {
                        text: out,
                        model: model.clone(),
                        from_cache: false,
                        ttft_s: ttft,
                        total_s: started.elapsed().as_secs_f64(),
                    });
                }
                Err(AttemptErr::Retryable(msg)) => {
                    crate::logging::warn(&format!("модель {model} недоступна: {msg}"));
                    self.mark_cooldown(model);
                    last_err = format!("{model}: {msg}");
                }
                Err(AttemptErr::Fatal(msg)) => {
                    return Err(TranslateError(msg));
                }
            }
        }
        if tried == 0 {
            return Err(TranslateError(
                "Перевод недоступен, попробуйте через минуту".into(),
            ));
        }
        Err(TranslateError(format!(
            "Перевод недоступен, попробуйте через минуту ({last_err})"
        )))
    }

    fn attempt(
        &self,
        model: &str,
        text: &str,
        target: &str,
        on_delta: &mut dyn FnMut(&str),
    ) -> Result<(String, f64), AttemptErr> {
        let body = json!({
            "model": model,
            "messages": [
                {"role": "system", "content": prompt(target)},
                {"role": "user", "content": text}
            ],
            "stream": true,
            "temperature": 0,
            "max_tokens": self.cfg.max_tokens,
            "reasoning": {"effort": self.cfg.reasoning_effort, "exclude": true}
        });
        let timeout = Duration::from_millis(self.cfg.timeout_ms.max(1000));
        let resp = ureq::post(ENDPOINT)
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .set("Content-Type", "application/json")
            .set("HTTP-Referer", "https://github.com/evgenykon/cursor-translate")
            .set("X-Title", "Cursor Translate")
            .timeout(timeout)
            .send_json(body);

        let started = Instant::now();
        let resp = match resp {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let body_text = r.into_string().unwrap_or_default();
                let short: String = body_text.chars().take(200).collect();
                return Err(match code {
                    429 | 404 | 408 => AttemptErr::Retryable(format!("HTTP {code} {short}")),
                    500..=599 => AttemptErr::Retryable(format!("HTTP {code} {short}")),
                    401 | 403 => AttemptErr::Fatal(format!("OpenRouter отклонил ключ (HTTP {code})")),
                    400 => AttemptErr::Fatal(format!("OpenRouter: плохой запрос (HTTP 400) {short}")),
                    _ => AttemptErr::Retryable(format!("HTTP {code} {short}")),
                });
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(AttemptErr::Retryable(format!("сеть: {t}")));
            }
        };

        let reader = BufReader::new(resp.into_reader());
        let mut out = String::new();
        let mut ttft: Option<f64> = None;
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(e) => {
                    let msg = e.to_string();
                    if out.is_empty() {
                        return Err(AttemptErr::Retryable(format!("обрыв потока: {msg}")));
                    }
                    break;
                }
            };
            let line = line.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else {
                continue;
            };
            if let Some(err) = v.get("error") {
                let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("ошибка провайдера")
                    .to_string();
                if out.is_empty() {
                    return Err(match code {
                        429 | 500..=599 | 404 | 408 => AttemptErr::Retryable(format!("HTTP {code} {msg}")),
                        _ => AttemptErr::Retryable(format!("{msg} ({code})")),
                    });
                }
                crate::logging::warn(&format!("{model}: ошибка в середине потока: {msg}"));
                break;
            }
            if let Some(content) = v
                .pointer("/choices/0/delta/content")
                .and_then(|c| c.as_str())
            {
                if !content.is_empty() {
                    if ttft.is_none() {
                        ttft = Some(started.elapsed().as_secs_f64());
                    }
                    out.push_str(content);
                    on_delta(content);
                }
            }
        }
        if out.is_empty() {
            return Err(AttemptErr::Retryable("пустой ответ".into()));
        }
        Ok((out.trim().to_string(), ttft.unwrap_or_else(|| started.elapsed().as_secs_f64())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_mentions_target() {
        assert!(prompt("Russian").contains("into Russian"));
    }

    #[test]
    fn cache_roundtrip() {
        let cfg = Config::default();
        let t = Translator {
            cfg,
            api_key: "test".into(),
            cooldown: Mutex::new(HashMap::new()),
            cache: Mutex::new(Vec::new()),
        };
        assert!(t.cache_get("k").is_none());
        t.cache_put("k".into(), "v".into());
        assert_eq!(t.cache_get("k").as_deref(), Some("v"));
    }
}
