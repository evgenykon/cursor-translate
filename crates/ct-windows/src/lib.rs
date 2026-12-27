//! Windows-часть Cursor Translate: трей, горячая клавиша, захват выделенного текста.
//! Попап (M1) появится в `popup`.

#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod tray;
