//! Cursor Translate: точка входа.
//! Без аргументов — трей-приложение. С аргументами — headless-режимы для проверки:
//!   --translate "текст" [--to ru|en]   перевод без GUI
//!   --capture [--clipboard]           захват выделенного текста в активном окне
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ct_core::openrouter::Translator;
use ct_core::{config::Config, logging};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        run_tray();
        return;
    }
    match args[0].as_str() {
        "--translate" => {
            let Some(text) = args.get(1) else {
                eprintln!("использование: cursor-translate --translate \"текст\" [--to ru|en]");
                std::process::exit(2);
            };
            let to = value_of(&args, "--to");
            std::process::exit(cmd_translate(text, to.as_deref()));
        }
        "--capture" => std::process::exit(cmd_capture(&args)),
        "--help" | "-h" => {
            println!("cursor-translate [--translate \"текст\" [--to ru|en] | --capture | --help]");
        }
        other => {
            eprintln!("неизвестный аргумент: {other}");
            std::process::exit(2);
        }
    }
}

fn value_of(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn cmd_translate(text: &str, to: Option<&str>) -> i32 {
    let cfg = Config::load_or_create();
    let translator = match Translator::new(cfg) {
        Ok(t) => t,
        Err(e) => {
            logging::error(&format!("--translate: {e}"));
            eprintln!("{e}");
            return 1;
        }
    };
    let result = translator.translate(text, to, &mut |_delta| {});
    match result {
        Ok(tr) => {
            println!("model: {}", tr.model);
            println!("ttft: {:.2} s", tr.ttft_s);
            println!("total: {:.2} s", tr.total_s);
            println!("text: {}", tr.text);
            0
        }
        Err(e) => {
            logging::error(&format!("--translate: {e}"));
            eprintln!("ошибка: {e}");
            1
        }
    }
}

fn cmd_capture(args: &[String]) -> i32 {
    #[cfg(windows)]
    {
        let force_clipboard = args.iter().any(|a| a == "--clipboard");
        let result = if force_clipboard {
            match ct_windows::clipboard::copy_selection(1000) {
                Some(text) => Ok(ct_windows::capture::Capture {
                    text,
                    source: ct_windows::capture::Source::Clipboard,
                }),
                None => Err("Не удалось получить выделенный текст через Ctrl+C".to_string()),
            }
        } else {
            ct_windows::capture::capture_selection(10_000)
        };
        match result {
            Ok(cap) => {
                println!("source: {}", cap.source.as_str());
                println!("text: {}", cap.text);
                0
            }
            Err(e) => {
                eprintln!("ошибка: {e}");
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("захват пока реализован только для Windows");
        1
    }
}

#[cfg(windows)]
mod tray_app {
    use ct_core::config::Config;
    use ct_core::logging;
    use ct_core::openrouter::{TranslateError, Translation, Translator};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    pub enum Engine {
        Ready(Translator),
        NoKey(String),
    }

    impl Engine {
        fn translate(&self, text: &str) -> Result<Translation, TranslateError> {
            match self {
                Engine::Ready(t) => t.translate(text, None, &mut |_delta| {}),
                Engine::NoKey(msg) => Err(TranslateError(msg.clone())),
            }
        }
    }

    fn short(text: &str, max_chars: usize) -> String {
        if text.chars().count() <= max_chars {
            return text.to_string();
        }
        let cut: String = text.chars().take(max_chars).collect();
        format!("{cut}…")
    }

    pub fn run() {
        logging::info(&format!(
            "Cursor Translate v{} запускается",
            env!("CARGO_PKG_VERSION")
        ));
        let cfg = Config::load_or_create();
        if !ct_windows::tray::acquire_single_instance("Local\\CursorTranslate") {
            logging::warn("уже запущена другая копия — выхожу");
            return;
        }

        let engine = Arc::new(match Translator::new(cfg.clone()) {
            Ok(t) => Engine::Ready(t),
            Err(e) => {
                logging::error(&format!("перевод не настроен: {e}"));
                Engine::NoKey(e.0)
            }
        });
        let busy = Arc::new(AtomicBool::new(false));

        let on_trigger = {
            let engine = engine.clone();
            let cfg = cfg.clone();
            let busy = busy.clone();
            move || {
                if busy.swap(true, Ordering::SeqCst) {
                    logging::info("запрос уже выполняется — пропускаю нажатие");
                    return;
                }
                let engine = engine.clone();
                let cfg = cfg.clone();
                let busy = busy.clone();
                std::thread::spawn(move || {
                    process_trigger(&engine, &cfg);
                    busy.store(false, Ordering::SeqCst);
                });
            }
        };

        if let Err(e) =
            ct_windows::tray::run(&cfg.hotkey, Box::new(on_trigger), logging::log_path())
        {
            logging::error(&format!("трей не запустился: {e}"));
            ct_windows::tray::notify("Cursor Translate", &format!("Ошибка запуска: {e}"));
            std::process::exit(1);
        }
        logging::info("выход по команде из трея");
    }

    fn process_trigger(engine: &Engine, cfg: &Config) {
        logging::info("нажата горячая клавиша / пункт меню");
        let started = std::time::Instant::now();
        let capture = match ct_windows::capture::capture_selection(cfg.max_chars) {
            Ok(c) => c,
            Err(e) => {
                logging::error(&format!("захват: {e}"));
                ct_windows::tray::set_tooltip("Cursor Translate — нет выделенного текста");
                ct_windows::tray::notify("Cursor Translate", &e);
                return;
            }
        };
        logging::info(&format!(
            "захват[{}] за {} мс: {}",
            capture.source.as_str(),
            started.elapsed().as_millis(),
            capture.text
        ));
        ct_windows::tray::set_tooltip("Cursor Translate — перевожу…");
        match engine.translate(&capture.text) {
            Ok(tr) => {
                logging::info(&format!(
                    "перевод[{}] ttft {:.2}s всего {:.2}s: {}",
                    tr.model, tr.ttft_s, tr.total_s, tr.text
                ));
                ct_windows::tray::set_tooltip(&format!(
                    "Cursor Translate — {}",
                    short(&tr.text, 60)
                ));
                ct_windows::tray::notify("Cursor Translate", &short(&tr.text, 200));
            }
            Err(e) => {
                logging::error(&format!("перевод: {e}"));
                ct_windows::tray::set_tooltip("Cursor Translate — ошибка перевода");
                ct_windows::tray::notify("Cursor Translate", &short(&e.0, 200));
            }
        }
    }
}

#[cfg(windows)]
fn run_tray() {
    tray_app::run();
}

#[cfg(not(windows))]
fn run_tray() {
    eprintln!("трей пока реализован только для Windows");
    std::process::exit(1);
}
