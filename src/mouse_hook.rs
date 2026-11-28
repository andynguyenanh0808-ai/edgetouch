use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub static LOCK_CURSOR: AtomicBool = AtomicBool::new(false);
pub static SWALLOW_CORNER_CLICK: AtomicBool = AtomicBool::new(false);

static SWALLOWED_L_DOWN: AtomicBool = AtomicBool::new(false);
static SWALLOWED_R_DOWN: AtomicBool = AtomicBool::new(false);

static HOOK_HANDLE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

pub struct MouseHookGuard;

impl Drop for MouseHookGuard {
    fn drop(&mut self) {
        uninstall_hook();
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = wparam.0 as u32;

        if msg == WM_MOUSEMOVE {
            if LOCK_CURSOR.load(Ordering::Acquire) {
                return LRESULT(1);
            }
        } else if msg == WM_LBUTTONDOWN {
            if SWALLOW_CORNER_CLICK.load(Ordering::Acquire) {
                SWALLOWED_L_DOWN.store(true, Ordering::Release);
                return LRESULT(1);
            }
        } else if msg == WM_LBUTTONUP {
            // Only swallow an UP whose DOWN we swallowed, else the button sticks down.
            if SWALLOWED_L_DOWN.swap(false, Ordering::AcqRel) {
                return LRESULT(1);
            }
        } else if msg == WM_RBUTTONDOWN {
            if SWALLOW_CORNER_CLICK.load(Ordering::Acquire) {
                SWALLOWED_R_DOWN.store(true, Ordering::Release);
                return LRESULT(1);
            }
        } else if msg == WM_RBUTTONUP {
            if SWALLOWED_R_DOWN.swap(false, Ordering::AcqRel) {
                return LRESULT(1);
            }
        }
    }

    let raw_hhook = HOOK_HANDLE.load(Ordering::Acquire);
    CallNextHookEx(HHOOK(raw_hhook), n_code, wparam, lparam)
}

pub fn install_hook() -> windows::core::Result<MouseHookGuard> {
    unsafe {
        let hook = SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(low_level_mouse_proc),
            None,
            0,
        )?;
        HOOK_HANDLE.store(hook.0, Ordering::Release);
        Ok(MouseHookGuard)
    }
}

pub fn uninstall_hook() {
    let prev = HOOK_HANDLE.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !prev.is_null() {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(prev));
        }
    }
    SWALLOWED_L_DOWN.store(false, Ordering::Release);
    SWALLOWED_R_DOWN.store(false, Ordering::Release);
    LOCK_CURSOR.store(false, Ordering::Release);
    SWALLOW_CORNER_CLICK.store(false, Ordering::Release);
}
