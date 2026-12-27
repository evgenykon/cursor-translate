//! Windows-часть Cursor Translate: трей, горячая клавиша, захват выделенного текста,
//! облачко с переводом у курсора.

#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod popup;
#[cfg(windows)]
pub mod tray;
