//! Some headsets and keyboard drivers send WM_APPCOMMAND directly to the
//! active window. Rune handles ordinary key events separately.
use super::Music;
use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rune::{AppHandle, MediaKey, WindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::SystemServices::{
        APPCOMMAND_MEDIA_NEXTTRACK, APPCOMMAND_MEDIA_PAUSE, APPCOMMAND_MEDIA_PLAY,
        APPCOMMAND_MEDIA_PLAY_PAUSE, APPCOMMAND_MEDIA_PREVIOUSTRACK, APPCOMMAND_MEDIA_STOP,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{FAPPCOMMAND_MASK, WM_APPCOMMAND, WM_NCDESTROY},
    },
};

pub fn listen(window: &WindowHandle, app: AppHandle<Music>) {
    let Some(native) = window.native_window() else {
        return;
    };
    let Ok(handle) = native.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    let data = Box::into_raw(Box::new(app));
    // SAFETY: on_ready runs on the window thread. The subclass owns this
    // handle until WM_NCDESTROY, unless registration failed.
    unsafe {
        if SetWindowSubclass(win.hwnd.get() as HWND, Some(commands), 0, data as usize) == 0 {
            drop(Box::from_raw(data));
        }
    }
}

unsafe extern "system" fn commands(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let app = data as *mut AppHandle<Music>;
    if message == WM_APPCOMMAND {
        let key = match (l as u32 >> 16) & !FAPPCOMMAND_MASK {
            APPCOMMAND_MEDIA_PLAY_PAUSE => Some(MediaKey::PlayPause),
            APPCOMMAND_MEDIA_NEXTTRACK => Some(MediaKey::Next),
            APPCOMMAND_MEDIA_PREVIOUSTRACK => Some(MediaKey::Previous),
            APPCOMMAND_MEDIA_PLAY => Some(MediaKey::Play),
            APPCOMMAND_MEDIA_PAUSE => Some(MediaKey::Pause),
            APPCOMMAND_MEDIA_STOP => Some(MediaKey::Stop),
            _ => None,
        };
        if let Some(key) = key {
            // SAFETY: the subclass is still installed. Queue the update so
            // this callback never borrows the UI while Rune is dispatching.
            unsafe { &*app }.update(move |s, _| {
                s.m.media_key(key);
            });
            return 1;
        }
    } else if message == WM_NCDESTROY {
        // SAFETY: remove the callback before releasing its sole allocation.
        unsafe {
            RemoveWindowSubclass(window, Some(commands), id);
            drop(Box::from_raw(app));
        }
    }
    // SAFETY: pass the original arguments to the remaining window procedures.
    unsafe { DefSubclassProc(window, message, w, l) }
}
