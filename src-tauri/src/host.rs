//! The in-window player surface: a plain black native child window inside Kuro's main
//! window, which mpv draws into (`--wid`). HTML can't be drawn on top of a native
//! window, so the UI leaves a hole for it (the player "stage") and reports where.
//! Keyboard focus stays with the webview, which passes keys on to mpv (Player.svelte).
//!
//! All functions must run on the main (UI) thread, which owns Kuro's windows.

use serde::Deserialize;

/// Physical pixels, relative to the main window's client area (= the webview).
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg(windows)]
mod imp {
    use super::Bounds;
    use std::ptr::{null, null_mut};
    use std::sync::Once;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOP, IDC_ARROW, LoadCursorW, RegisterClassW,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_VISIBLE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Create the player surface inside `parent` (Kuro's main window).
    pub fn create(parent: isize, b: Bounds) -> Option<isize> {
        static REGISTER: Once = Once::new();
        let class = wide("KuroPlayerSurface");
        unsafe {
            let instance = GetModuleHandleW(null());
            REGISTER.call_once(|| {
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(window_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: null_mut(),
                    hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                    hbrBackground: GetStockObject(BLACK_BRUSH),
                    lpszMenuName: null(),
                    lpszClassName: class.as_ptr(),
                };
                RegisterClassW(&wc);
            });
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                b.x,
                b.y,
                b.width.max(1),
                b.height.max(1),
                parent as HWND,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            // Above the webview, which is a sibling child window.
            set_bounds(hwnd as isize, b);
            Some(hwnd as isize)
        }
    }

    pub fn set_bounds(surface: isize, b: Bounds) {
        unsafe {
            SetWindowPos(
                surface as HWND,
                HWND_TOP,
                b.x,
                b.y,
                b.width.max(1),
                b.height.max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn destroy(surface: isize) {
        unsafe {
            DestroyWindow(surface as HWND);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! Not implemented yet: on other platforms mpv opens its own window.
    use super::Bounds;
    pub fn create(_parent: isize, _b: Bounds) -> Option<isize> {
        None
    }
    pub fn set_bounds(_surface: isize, _b: Bounds) {}
    pub fn destroy(_surface: isize) {}
}

pub use imp::*;
