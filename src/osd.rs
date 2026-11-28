//! On-screen level bar shown while sliding (topmost, click-through, no focus steal).
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const HIDE_TIMER: usize = 1;
const SHOW_MS: u32 = 1200;

struct Osd {
    hwnd: HWND,
    label: String,
    level: Option<f32>,
}

thread_local! {
    static OSD: RefCell<Option<Osd>> = const { RefCell::new(None) };
    static DPI: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// Scales a 96-dpi pixel value to the system DPI (process is DPI-aware).
pub fn px(v: i32) -> i32 {
    let mut dpi = DPI.get();
    if dpi == 0 {
        unsafe {
            let dc = GetDC(None);
            dpi = GetDeviceCaps(dc, LOGPIXELSX).max(96);
            ReleaseDC(None, dc);
        }
        DPI.set(dpi);
    }
    v * dpi / 96
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

/// Monospace UI font shared by the OSD and the panel (falls back to Consolas via GDI substitution).
pub fn mono_font(size: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -px(size), 0, 0, 0,
            400,
            0, 0, 0,
            DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32, CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
            0,
            w!("Cascadia Mono"),
        )
    }
}

fn create() -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("EdgeTouchOSD");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(osd_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            PCWSTR::null(),
            WS_POPUP,
            0, 0, px(300), px(64),
            None, None, hinst, None,
        )
        .unwrap_or_default();
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 240, LWA_ALPHA);
        hwnd
    }
}

/// Shows `label` and an optional 0..1 level bar; auto-hides after SHOW_MS.
pub fn show(label: &str, level: Option<f32>) {
    let hwnd = OSD.with_borrow_mut(|o| {
        let o = o.get_or_insert_with(|| Osd { hwnd: create(), label: String::new(), level: None });
        o.label = label.to_string();
        o.level = level;
        o.hwnd
    });
    unsafe {
        // Bottom-centre of the monitor under the cursor.
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let (w, h) = (px(300), px(64));
        let x = wa.left + (wa.right - wa.left - w) / 2;
        let y = wa.bottom - h - px(90);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(hwnd, None, false);
        SetTimer(hwnd, HIDE_TIMER, SHOW_MS, None);
    }
}

unsafe extern "system" fn osd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == HIDE_TIMER => {
            let _ = KillTimer(hwnd, HIDE_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);

            // Same flat, mono-caps look as the settings panel.
            let bg = CreateSolidBrush(rgb(28, 28, 28));
            FillRect(dc, &rc, bg);
            let _ = DeleteObject(bg);

            let (label, level) = OSD.with_borrow(|o| {
                o.as_ref().map(|o| (o.label.clone(), o.level)).unwrap_or_default()
            });

            let font = mono_font(13);
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT);
            SetTextCharacterExtra(dc, px(3));
            SetTextColor(dc, rgb(228, 228, 228));

            let pad = px(16);
            match level {
                Some(l) => {
                    let mut text_rc = RECT { left: pad, top: px(8), right: rc.right - pad, bottom: px(36) };
                    let mut t: Vec<u16> = label.encode_utf16().collect();
                    DrawTextW(dc, &mut t, &mut text_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    // Right-aligned text ignores character extra when measuring, so draw it untracked.
                    SetTextCharacterExtra(dc, 0);
                    let mut p: Vec<u16> = format!("{:.0}%", l * 100.0).encode_utf16().collect();
                    DrawTextW(dc, &mut p, &mut text_rc, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

                    let track = RECT { left: pad, top: px(42), right: rc.right - pad, bottom: px(52) };
                    let tb = CreateSolidBrush(rgb(52, 52, 52));
                    FillRect(dc, &track, tb);
                    let _ = DeleteObject(tb);
                    let fill_w = ((track.right - track.left) as f32 * l.clamp(0.0, 1.0)).round() as i32;
                    let fill = RECT { right: track.left + fill_w, ..track };
                    let fb = CreateSolidBrush(rgb(228, 228, 228));
                    FillRect(dc, &fill, fb);
                    let _ = DeleteObject(fb);
                }
                None => {
                    let mut text_rc = RECT { left: pad, right: rc.right - pad, ..rc };
                    let mut t: Vec<u16> = label.encode_utf16().collect();
                    DrawTextW(dc, &mut t, &mut text_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                }
            }

            SelectObject(dc, old);
            let _ = DeleteObject(font);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
