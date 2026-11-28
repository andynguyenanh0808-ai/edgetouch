use std::mem::size_of;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Shell::*;

pub const WM_TRAYICON: u32 = WM_APP + 1;

pub const IDM_HEADER: usize = 1000;
pub const IDM_TOGGLE_PAUSE: usize = 1001;
pub const IDM_RELOAD_CONFIG: usize = 1002;
pub const IDM_EXIT: usize = 1003;
pub const IDM_SETTINGS: usize = 1004;

pub struct TrayIcon {
    nid: NOTIFYICONDATAW,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> windows::core::Result<Self> {
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAYICON,
                ..Default::default()
            };

            // Use standard application icon
            let icon = LoadIconW(None, IDI_APPLICATION)?;
            nid.hIcon = icon;

            let tip = w!("EdgeTouch: touchpad edge controller");
            let tip_slice = tip.as_wide();
            let copy_len = tip_slice.len().min(nid.szTip.len() - 1);
            nid.szTip[..copy_len].copy_from_slice(&tip_slice[..copy_len]);
            nid.szTip[copy_len] = 0;

            let ok = Shell_NotifyIconW(NIM_ADD, &nid);
            if !ok.as_bool() {
                return Err(windows::core::Error::from_win32());
            }

            Ok(Self { nid })
        }
    }

}

/// Free function (not &self): TrackPopupMenu runs a modal loop that re-enters the wndproc.
pub fn show_tray_menu(hwnd: HWND, is_paused: bool) {
        unsafe {
            let menu = match CreatePopupMenu() {
                Ok(m) => m,
                Err(_) => return,
            };

            let _ = AppendMenuW(menu, MF_GRAYED | MF_STRING, IDM_HEADER, w!("EdgeTouch"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

            let _ = AppendMenuW(menu, MF_STRING | MF_DEFAULT, IDM_SETTINGS, w!("Settings…"));
            let pause_text = if is_paused { w!("Turn on") } else { w!("Turn off") };
            let _ = AppendMenuW(menu, MF_STRING, IDM_TOGGLE_PAUSE, pause_text);
            let _ = AppendMenuW(menu, MF_STRING, IDM_RELOAD_CONFIG, w!("Reload config.toml"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, IDM_EXIT, w!("Exit"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);

            // Required for context menu to disappear when clicking outside
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_BOTTOMALIGN | TPM_RIGHTALIGN,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            );
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
        }
}

impl TrayIcon {
    pub fn update_tip(&mut self, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let copy_len = wide.len().min(self.nid.szTip.len() - 1);
        self.nid.szTip[..copy_len].copy_from_slice(&wide[..copy_len]);
        self.nid.szTip[copy_len] = 0;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
        }
    }
}
