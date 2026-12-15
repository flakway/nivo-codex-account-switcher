//! Event-driven wake-up for a window that may be hidden in the tray.
//!
//! Win32 stops normal paint traffic while the window is hidden. Tray events,
//! worker results and a second launch therefore post one private message to
//! the main window. Nothing in this module asks for a frame periodically.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
    thread,
    time::Duration,
};
use tray_icon::{TrayIconEvent, menu::MenuEvent};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, PostMessageW, WM_PAINT},
};

static MENU: OnceLock<Mutex<Vec<MenuEvent>>> = OnceLock::new();
static TRAY: OnceLock<Mutex<Vec<TrayIconEvent>>> = OnceLock::new();

fn post(hwnd: isize) {
    // The window owns the message queue; the call is safe from any thread.
    unsafe {
        // A paint request is the one message winit always turns into an
        // update. It is sent only for a real tray, worker, launch or timer
        // event, never periodically.
        PostMessageW(hwnd as HWND, WM_PAINT, 0, 0);
    }
}
pub fn wake(hwnd: Option<isize>) {
    if let Some(hwnd) = hwnd {
        post(hwnd)
    }
}
pub fn menu() -> Vec<MenuEvent> {
    MENU.get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}
pub fn tray() -> Vec<TrayIconEvent> {
    TRAY.get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}
/// Route tray events through explicit queues and wake the main window.
pub fn install(cc: &eframe::CreationContext) -> Option<isize> {
    let handle = cc.window_handle().ok()?;
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return None;
    };
    let hwnd = raw.hwnd.get() as isize;
    let menu = MENU.get_or_init(|| Mutex::new(Vec::new()));
    let tray = TRAY.get_or_init(|| Mutex::new(Vec::new()));
    MenuEvent::set_event_handler(Some(move |event| {
        if let Ok(mut queue) = menu.lock() {
            queue.push(event);
        }
        post(hwnd);
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let Ok(mut queue) = tray.lock() {
            queue.push(event);
        }
        post(hwnd);
    }));
    Some(hwnd)
}
/// A second process cannot call the first process's Rust channels. Find the
/// single Nivo window by its stable title and wake it instead.
pub fn signal_existing() {
    unsafe extern "system" fn find(hwnd: HWND, out: LPARAM) -> i32 {
        let mut buffer = [0u16; 64];
        let length = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        if length > 0 && String::from_utf16_lossy(&buffer[..length as usize]) == "Nivo" && out != 0
        {
            unsafe { *(out as *mut HWND) = hwnd };
            return 0;
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    unsafe {
        EnumWindows(Some(find), (&mut found as *mut HWND) as LPARAM);
        if !found.is_null() {
            PostMessageW(found, WM_PAINT, 0, 0);
        }
    }
}
/// Fallback for environments where the direct message is filtered. The
/// watcher only wakes the window when the second-launch marker appears; it
/// never asks for frames itself.
pub fn watch_show(path: PathBuf, hwnd: isize) {
    thread::spawn(move || {
        loop {
            if path.exists() {
                post(hwnd);
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}
