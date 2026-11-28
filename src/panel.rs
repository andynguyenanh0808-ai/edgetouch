//! Settings panel: custom-drawn, minimal dark style (mono caps, flat blocks, segmented choices).
//! Two pages: SETTINGS (actions, timings) and ZONES (drag the touchpad zones, live finger dot).
use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::keys::parse_combo;
use crate::osd::px;
use crate::state_machine::{Action, Config, Slot};
use crate::zones::{self, Handle, Zone};

/// Posted to the owner with LPARAM = Box<Config> (owner takes ownership).
pub const WM_PANEL_SAVE: u32 = WM_APP + 2;

const BG: COLORREF = rgb(28, 28, 28);
const DIVIDER: COLORREF = rgb(44, 44, 44);
const TEXT: COLORREF = rgb(228, 228, 228);
const DIM: COLORREF = rgb(160, 160, 160);
const MUTED: COLORREF = rgb(96, 96, 96);
const BLOCK: COLORREF = rgb(52, 52, 52);
const BLOCK_ON: COLORREF = rgb(78, 78, 78);
const ERROR: COLORREF = rgb(255, 110, 100);

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

// Layout in 96-dpi units.
const CLIENT_W: i32 = 880;
const CLIENT_H: i32 = 680;
const LX: i32 = 48;
const LW: i32 = 368;
const RX: i32 = 480;
const RW: i32 = 352;
const ROW_H: i32 = 48;
const TIMEOUT_MIN: u64 = 1000;
const TIMEOUT_MAX: u64 = 5000;
const HOLD_W: i32 = 96;
const HOLD_MIN: u64 = 500;
const HOLD_MAX: u64 = 5000;
// ZONES page: the touchpad drawing fits in this box.
const PAD_TOP: i32 = 96;
const PAD_MAX_H: i32 = 470;
const BUTTONS_Y_ZONES: i32 = 592;

/// Edit boxes, in this order: triple-tap, then the three top-strip holds.
const EDIT_SLOTS: [Slot; 4] = [Slot::CornerTriple, Slot::TopLeft, Slot::TopMid, Slot::TopRight];
const SLIDER_CHOICES: [(&str, Action); 3] = [("OFF", Action::None), ("BRIGHT", Action::Brightness), ("VOLUME", Action::Volume)];
/// Panel words for the playback actions (typed in the edit boxes).
const PLAYBACK_WORDS: [(&str, Action); 5] = [
    ("SPEED+", Action::SpeedUp),
    ("SPEED-", Action::SpeedDown),
    ("SPEED=", Action::SpeedReset),
    ("SKIP", Action::SkipForward),
    ("NEXT", Action::SkipNext),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Settings,
    Zones,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Page(Page),
    Enabled(bool),
    SliderChoice(Slot, usize),
    Timeout,
    /// Hold-time bar for top-strip third 0/1/2.
    Hold(usize),
    Save,
    Close,
    ResetZones,
    /// A zone edge being dragged on the ZONES page.
    Zone(Handle),
}

struct Panel {
    hwnd: HWND,
    owner: HWND,
    cfg: Config,
    edits: [HWND; 4],
    edit_brush: HBRUSH,
    font: HFONT,
    page: Page,
    /// Touchpad width / height.
    aspect: f32,
    /// The bar or zone edge being dragged.
    dragging: Option<Hit>,
    /// Zone edge under the mouse (ZONES page).
    hover: Option<Handle>,
    /// Live finger position, normalized (ZONES page).
    finger: Option<(f32, f32)>,
    /// Detected touchpad summary, if it has reported yet.
    device: Option<String>,
    status: Option<(String, bool)>, // (message, is_error)
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

fn rc(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: px(x), top: px(y), right: px(x + w), bottom: px(y + h) }
}

fn section_y(i: i32) -> i32 {
    104 + i * 108
}

fn hold_row_y(row: usize) -> i32 {
    section_y(1) + 28 + row as i32 * (ROW_H + 12)
}

fn edit_block(i: usize) -> RECT {
    match i {
        0 => rc(RX, section_y(0) + 28, RW, ROW_H),
        // Hold rows: keycaps | key field | hold-time bar
        _ => rc(RX + 96, hold_row_y(i - 1), RW - 96 - HOLD_W - 4, ROW_H),
    }
}

fn hold_bar(row: usize) -> RECT {
    rc(RX + RW - HOLD_W, hold_row_y(row), HOLD_W, ROW_H)
}

fn layout(page: Page) -> Vec<(RECT, Hit)> {
    let mut v = vec![
        (rc(LX, 28, 118, 40), Hit::Page(Page::Settings)),
        (rc(LX + 120, 28, 118, 40), Hit::Page(Page::Zones)),
    ];
    match page {
        Page::Settings => {
            let seg = |n: i32, i: i32, y: i32| rc(LX + i * LW / n, y, LW / n - if i < n - 1 { 2 } else { 0 }, ROW_H);
            v.push((seg(2, 0, section_y(0) + 28), Hit::Enabled(true)));
            v.push((seg(2, 1, section_y(0) + 28), Hit::Enabled(false)));
            for (row, slot) in [(1, Slot::Left), (2, Slot::Right)] {
                for i in 0..3 {
                    v.push((seg(3, i, section_y(row) + 28), Hit::SliderChoice(slot, i as usize)));
                }
            }
            v.push((rc(LX, section_y(3) + 28, LW, ROW_H), Hit::Timeout));
            for row in 0..3 {
                v.push((hold_bar(row), Hit::Hold(row)));
            }
            v.push((rc(LX, 560, 128, 44), Hit::Save));
            v.push((rc(LX + 144, 560, 128, 44), Hit::Close));
        }
        Page::Zones => {
            v.push((rc(LX, BUTTONS_Y_ZONES, 128, 44), Hit::Save));
            v.push((rc(LX + 144, BUTTONS_Y_ZONES, 128, 44), Hit::Close));
            v.push((rc(LX + 288, BUTTONS_Y_ZONES, 208, 44), Hit::ResetZones));
        }
    }
    v
}

/// The touchpad drawing on the ZONES page, at its real aspect ratio.
fn pad_rect(aspect: f32) -> RECT {
    let max_w = CLIENT_W - 2 * LX;
    let w = (PAD_MAX_H as f32 * aspect).min(max_w as f32).round() as i32;
    let h = (w as f32 / aspect).round() as i32;
    rc((CLIENT_W - w) / 2, PAD_TOP, w, h)
}

/// Normalized touchpad point -> client pixels.
fn to_px(pad: &RECT, x: f32, y: f32) -> (i32, i32) {
    let w = (pad.right - pad.left) as f32;
    let h = (pad.bottom - pad.top) as f32;
    (pad.left + (x * w).round() as i32, pad.top + (y * h).round() as i32)
}

fn to_norm(pad: &RECT, x: i32, y: i32) -> (f32, f32) {
    let w = (pad.right - pad.left) as f32;
    let h = (pad.bottom - pad.top) as f32;
    (((x - pad.left) as f32 / w).clamp(0.0, 1.0), ((y - pad.top) as f32 / h).clamp(0.0, 1.0))
}

fn zone_rect(pad: &RECT, x0: f32, y0: f32, x1: f32, y1: f32) -> RECT {
    let (l, t) = to_px(pad, x0, y0);
    let (r, b) = to_px(pad, x1, y1);
    RECT { left: l, top: t, right: r, bottom: b }
}

fn zone_rects(c: &Config, pad: &RECT) -> [(Zone, RECT); 7] {
    let s = c.top_strip_max_y;
    [
        (Zone::LeftEdge, zone_rect(pad, 0.0, 0.0, c.active_left_max_x, 1.0)),
        (Zone::RightEdge, zone_rect(pad, c.active_right_min_x, 0.0, 1.0, 1.0)),
        (Zone::HoldL, zone_rect(pad, 0.0, 0.0, c.top_split_1, s)),
        (Zone::HoldM, zone_rect(pad, c.top_split_1, 0.0, c.top_split_2, s)),
        (Zone::HoldR, zone_rect(pad, c.top_split_2, 0.0, 1.0, s)),
        (Zone::CornerL, zone_rect(pad, 0.0, 0.0, c.corner_left_max_x, c.corner_max_y)),
        (Zone::CornerR, zone_rect(pad, c.corner_right_min_x, 0.0, 1.0, c.corner_max_y)),
    ]
}

/// Which zones a handle belongs to (for highlighting).
fn handle_zones(h: Handle) -> &'static [Zone] {
    match h {
        Handle::LeftEdge => &[Zone::LeftEdge],
        Handle::RightEdge => &[Zone::RightEdge],
        Handle::StripBottom => &[Zone::HoldL, Zone::HoldM, Zone::HoldR],
        Handle::Split1 => &[Zone::HoldL, Zone::HoldM],
        Handle::Split2 => &[Zone::HoldM, Zone::HoldR],
        Handle::CornerL => &[Zone::CornerL],
        Handle::CornerR => &[Zone::CornerR],
    }
}

/// The draggable edge under client point (x, y), most specific first.
fn handle_at(c: &Config, pad: &RECT, x: i32, y: i32) -> Option<Handle> {
    let t = px(6);
    let inside_y = y >= pad.top - t && y <= pad.bottom + t;
    let (clx, cy) = to_px(pad, c.corner_left_max_x, c.corner_max_y);
    let (crx, _) = to_px(pad, c.corner_right_min_x, c.corner_max_y);
    let near = |px_: i32, py_: i32| (x - px_).abs() <= t + px(3) && (y - py_).abs() <= t + px(3);
    if near(clx, cy) {
        return Some(Handle::CornerL);
    }
    if near(crx, cy) {
        return Some(Handle::CornerR);
    }
    let (_, strip_y) = to_px(pad, 0.0, c.top_strip_max_y);
    let in_strip = y >= pad.top && y <= strip_y;
    for (h, v) in [(Handle::Split1, c.top_split_1), (Handle::Split2, c.top_split_2)] {
        if in_strip && (x - to_px(pad, v, 0.0).0).abs() <= t {
            return Some(h);
        }
    }
    if (y - strip_y).abs() <= t && x >= pad.left && x <= pad.right {
        return Some(Handle::StripBottom);
    }
    if inside_y && (x - to_px(pad, c.active_left_max_x, 0.0).0).abs() <= t {
        return Some(Handle::LeftEdge);
    }
    if inside_y && (x - to_px(pad, c.active_right_min_x, 0.0).0).abs() <= t {
        return Some(Handle::RightEdge);
    }
    None
}

pub fn is_open() -> Option<HWND> {
    PANEL.with_borrow(|p| p.as_ref().map(|p| p.hwnd))
}

/// Keeps an open panel in sync when the tray toggles pause.
pub fn set_enabled(enabled: bool) {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.cfg.enabled = enabled;
            unsafe {
                let _ = InvalidateRect(p.hwnd, None, false);
            }
        }
    });
}

/// Live finger position from the touchpad (None = no finger). Repaints only the ZONES drawing.
pub fn set_finger(pos: Option<(f32, f32)>) {
    PANEL.with(|cell| {
        let Ok(mut p) = cell.try_borrow_mut() else { return };
        let Some(p) = p.as_mut() else { return };
        if p.finger == pos {
            return;
        }
        p.finger = pos;
        if p.page != Page::Zones {
            return;
        }
        let mut r = pad_rect(p.aspect);
        let m = px(12);
        r = RECT { left: r.left - m, top: r.top - m, right: r.right + m, bottom: r.bottom + m };
        unsafe {
            let _ = InvalidateRect(p.hwnd, Some(&r), false);
        }
    });
}

fn action_text(a: &Action) -> String {
    if let Some((w, _)) = PLAYBACK_WORDS.iter().find(|(_, pa)| pa == a) {
        return (*w).into();
    }
    match a {
        Action::Claude => "CLAUDE".into(),
        Action::Keys(k) => k.to_ascii_uppercase(),
        _ => String::new(),
    }
}

pub fn open(owner: HWND, cfg: &Config, aspect: f32, device: Option<String>) {
    if let Some(hwnd) = is_open() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("EdgeTouchPanel");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc); // fails harmlessly if already registered

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut wr = RECT { left: 0, top: 0, right: px(CLIENT_W), bottom: px(CLIENT_H) };
        let _ = AdjustWindowRectEx(&mut wr, style, false, WINDOW_EX_STYLE(0));
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        let x = (GetSystemMetrics(SM_CXSCREEN) - ww) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - wh) / 2;
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0), class, w!("EdgeTouch"), style, x, y, ww, wh, None, None, hinst, None,
        ) else {
            return;
        };
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);

        let font = crate::osd::mono_font(13);
        let mut edits = [HWND::default(); 4];
        for (i, slot) in EDIT_SLOTS.iter().enumerate() {
            let b = edit_block(i);
            let e = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                &HSTRING::from(action_text(cfg.action(*slot))),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE((ES_AUTOHSCROLL | ES_UPPERCASE) as u32),
                b.left + px(20),
                b.top + (b.bottom - b.top - px(20)) / 2,
                b.right - b.left - px(40),
                px(20),
                hwnd,
                HMENU((100 + i) as _),
                hinst,
                None,
            )
            .unwrap_or_default();
            SendMessageW(e, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            // EM_SETCUEBANNER: grey placeholder while empty.
            SendMessageW(e, 0x1501, WPARAM(1), LPARAM(w!("OFF").as_ptr() as isize));
            edits[i] = e;
        }

        PANEL.set(Some(Panel {
            hwnd,
            owner,
            cfg: cfg.clone(),
            edits,
            edit_brush: CreateSolidBrush(BLOCK),
            font,
            page: Page::Settings,
            aspect: aspect.clamp(0.5, 3.0),
            dragging: None,
            hover: None,
            finger: None,
            device,
            status: None,
        }));
        // The first ShowWindow of a process obeys the launcher's show state (e.g. a "minimized"
        // shortcut); the second call makes the panel always open normally.
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe fn fill(dc: HDC, r: &RECT, c: COLORREF) {
    let b = CreateSolidBrush(c);
    FillRect(dc, r, b);
    let _ = DeleteObject(b);
}

unsafe fn frame(dc: HDC, r: &RECT, c: COLORREF) {
    let t = px(2).max(1);
    fill(dc, &RECT { bottom: r.top + t, ..*r }, c);
    fill(dc, &RECT { top: r.bottom - t, ..*r }, c);
    fill(dc, &RECT { right: r.left + t, ..*r }, c);
    fill(dc, &RECT { left: r.right - t, ..*r }, c);
}

unsafe fn text(dc: HDC, s: &str, r: RECT, c: COLORREF, align: DRAW_TEXT_FORMAT) {
    if s.is_empty() {
        return; // DrawTextW with an empty slice never returned here
    }
    SetTextColor(dc, c);
    let mut w: Vec<u16> = s.encode_utf16().collect();
    let mut r = r;
    DrawTextW(dc, &mut w, &mut r, align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
}

/// A fill bar showing `ms` within min..max, labelled in seconds (as in the reference "19/24").
unsafe fn bar(dc: HDC, r: RECT, ms: u64, min: u64, max: u64, pad: i32) {
    fill(dc, &r, BLOCK);
    let frac = (ms.clamp(min, max) - min) as f32 / (max - min) as f32;
    let fw = ((r.right - r.left) as f32 * frac).round() as i32;
    fill(dc, &RECT { right: r.left + fw, ..r }, BLOCK_ON);
    let s = format!("{:.1}S", ms as f32 / 1000.0);
    text(dc, &s, RECT { left: r.left + px(pad), ..r }, TEXT, DT_LEFT);
}

unsafe fn label(dc: HDC, s: &str, x: i32, y: i32) {
    text(dc, s, rc(x, y, 400, 20), TEXT, DT_LEFT);
}

/// A keycap: square outline with a centred glyph, bright when active (as in the reference).
unsafe fn keycap(dc: HDC, s: &str, r: RECT, active: bool) {
    let c = if active { TEXT } else { DIVIDER };
    frame(dc, &r, c);
    text(dc, s, r, if active { TEXT } else { MUTED }, DT_CENTER);
}

unsafe fn paint(dc: HDC, p: &Panel) {
    let mut client = RECT::default();
    let _ = GetClientRect(p.hwnd, &mut client);
    fill(dc, &client, BG);

    let old = SelectObject(dc, p.font);
    SetBkMode(dc, TRANSPARENT);
    SetTextCharacterExtra(dc, px(3));

    // Shared: page tabs and buttons.
    for (r, hit) in layout(p.page) {
        match hit {
            Hit::Page(pg) => {
                let sel = p.page == pg;
                fill(dc, &r, if sel { BLOCK_ON } else { BLOCK });
                let name = if pg == Page::Settings { "SETTINGS" } else { "ZONES" };
                text(dc, name, RECT { left: r.left + px(16), ..r }, if sel { TEXT } else { DIM }, DT_LEFT);
            }
            Hit::Save | Hit::Close | Hit::ResetZones => {
                frame(dc, &r, TEXT);
                let name = match hit {
                    Hit::Save => "SAVE",
                    Hit::Close => "CLOSE",
                    _ => "RESET ZONES",
                };
                text(dc, name, r, TEXT, DT_CENTER);
            }
            _ => {}
        }
    }

    match p.page {
        Page::Settings => paint_settings(dc, p),
        Page::Zones => paint_zones(dc, p),
    }
    if let Some((msg, err)) = &p.status {
        let r = match p.page {
            Page::Settings => rc(LX, 628, LW, 20),
            Page::Zones => rc(LX + 520, BUTTONS_Y_ZONES, 300, 44),
        };
        text(dc, msg, r, if *err { ERROR } else { DIM }, DT_LEFT);
    }
    SelectObject(dc, old);
}

unsafe fn paint_settings(dc: HDC, p: &Panel) {
    fill(dc, &rc(RX - 32, 40, 1, CLIENT_H - 80), DIVIDER);
    label(dc, "STATUS", LX, section_y(0));
    label(dc, "LEFT EDGE", LX, section_y(1));
    label(dc, "RIGHT EDGE", LX, section_y(2));
    label(dc, "AUTO-OFF", LX, section_y(3));

    for (r, hit) in layout(Page::Settings) {
        match hit {
            Hit::Enabled(on) => {
                let sel = p.cfg.enabled == on;
                fill(dc, &r, if sel { BLOCK_ON } else { BLOCK });
                let t = RECT { left: r.left + px(20), ..r };
                text(dc, if on { "ON" } else { "OFF" }, t, if sel { TEXT } else { DIM }, DT_LEFT);
            }
            Hit::SliderChoice(slot, i) => {
                let sel = *p.cfg.action(slot) == SLIDER_CHOICES[i].1;
                fill(dc, &r, if sel { BLOCK_ON } else { BLOCK });
                let t = RECT { left: r.left + px(20), ..r };
                text(dc, SLIDER_CHOICES[i].0, t, if sel { TEXT } else { DIM }, DT_LEFT);
            }
            Hit::Timeout => bar(dc, r, p.cfg.armed_timeout_ms, TIMEOUT_MIN, TIMEOUT_MAX, 20),
            Hit::Hold(row) => bar(dc, r, p.cfg.hold_ms[row], HOLD_MIN, HOLD_MAX, 14),
            _ => {}
        }
    }

    // ---- Right column: TRIGGERS
    label(dc, "TRIGGERS", RX, 40);
    label(dc, "TOP-LEFT CORNER  TAP x3", RX, section_y(0));
    label(dc, "TOP EDGE  HOLD", RX, section_y(1));
    for i in 0..4 {
        fill(dc, &edit_block(i), BLOCK);
    }
    for (row, name) in ["L", "M", "R"].iter().enumerate() {
        let b = edit_block(row + 1);
        let cy = b.top + (b.bottom - b.top - px(26)) / 2;
        for k in 0..3 {
            let x = b.left - px(96) + k as i32 * px(29);
            let glyph = if k == row { *name } else { "" };
            keycap(dc, glyph, RECT { left: x, top: cy, right: x + px(26), bottom: cy + px(26) }, k == row);
        }
    }

    label(dc, "GESTURES", RX, 452);
    let gestures = [
        ("2x", "TAP CORNER, SLIDE EDGES"),
        ("3x", "TAP TOP-LEFT CORNER"),
        ("2S", "HOLD STILL ON TOP EDGE"),
        ("UP", "TOP 100%  BOTTOM 0%"),
    ];
    for (i, (cap, desc)) in gestures.iter().enumerate() {
        let y = 484 + i as i32 * 34;
        keycap(dc, cap, rc(RX, y, 44, 26), true);
        text(dc, desc, rc(RX + 64, y, RW - 64, 26), TEXT, DT_LEFT);
    }
    text(dc, "KEYS: CLAUDE  WIN+D  CTRL+ALT+T", rc(RX, 620, RW, 20), MUTED, DT_LEFT);
    text(dc, "      NEXT  SKIP  SPEED+  SPEED-", rc(RX, 642, RW, 20), MUTED, DT_LEFT);
}

unsafe fn paint_zones(dc: HDC, p: &Panel) {
    let c = &p.cfg;
    text(dc, "DRAG EDGES  DOT = YOUR FINGER", rc(LX + 272, 28, 520, 40), MUTED, DT_LEFT);

    let pad = pad_rect(p.aspect);
    fill(dc, &pad, BLOCK);
    let device = p.device.as_deref().map(str::to_uppercase).unwrap_or("TOUCH THE PAD TO DETECT IT".into());
    let info_r = RECT { top: pad.bottom + px(4), bottom: pad.bottom + px(22), ..pad };
    text(dc, &device, info_r, MUTED, DT_LEFT | DT_END_ELLIPSIS);
    let rects = zone_rects(c, &pad);

    let finger_zone = p.finger.and_then(|(x, y)| zones::zone_at(c, x, y));
    let active_handle = match p.dragging {
        Some(Hit::Zone(h)) => Some(h),
        _ => p.hover,
    };
    let lit = |z: Zone| finger_zone == Some(z) || active_handle.is_some_and(|h| handle_zones(h).contains(&z));

    // Finger zone is filled, then outlines: dim ones first so bright ones sit on top.
    if let Some(z) = finger_zone {
        if let Some((_, r)) = rects.iter().find(|(zz, _)| *zz == z) {
            fill(dc, r, BLOCK_ON);
        }
    }
    for bright in [false, true] {
        for (z, r) in &rects {
            if lit(*z) == bright {
                frame(dc, r, if bright { TEXT } else { MUTED });
            }
        }
    }

    // Labels.
    let mid_y = |y0: f32, y1: f32| {
        let (_, a) = to_px(&pad, 0.0, y0);
        let (_, b) = to_px(&pad, 0.0, y1);
        (a, b)
    };
    let (lt, lb) = mid_y(0.45, 0.55);
    let lx = to_px(&pad, c.active_left_max_x, 0.0).0;
    let rx = to_px(&pad, c.active_right_min_x, 0.0).0;
    let col = |z: Zone| if lit(z) { TEXT } else { DIM };
    text(dc, "LEFT", RECT { left: pad.left, top: lt, right: lx, bottom: lb }, col(Zone::LeftEdge), DT_CENTER);
    text(dc, "RIGHT", RECT { left: rx, top: lt, right: pad.right, bottom: lb }, col(Zone::RightEdge), DT_CENTER);
    for (z, name) in [(Zone::HoldL, "HOLD L"), (Zone::HoldM, "HOLD M"), (Zone::HoldR, "HOLD R")] {
        let r = rects.iter().find(|(zz, _)| *zz == z).unwrap().1;
        text(dc, name, r, col(z), DT_CENTER);
    }
    // Corner tags sit in the part of the corner below the strip.
    let (_, strip_b) = to_px(&pad, 0.0, c.top_strip_max_y);
    for (z, name) in [(Zone::CornerL, "x2x3"), (Zone::CornerR, "x2")] {
        let r = rects.iter().find(|(zz, _)| *zz == z).unwrap().1;
        let t = RECT { top: strip_b.max(r.top), ..r };
        if t.bottom - t.top >= px(16) {
            text(dc, name, t, col(z), DT_CENTER);
        }
    }

    // Value readout next to the edge being dragged.
    if let Some(Hit::Zone(h)) = p.dragging {
        let pct = |v: f32| format!("{:.1}%", v * 100.0);
        let (s, x, y) = match h {
            Handle::LeftEdge => (pct(c.active_left_max_x), lx + px(10), lb + px(24)),
            Handle::RightEdge => (pct(1.0 - c.active_right_min_x), rx - px(100), lb + px(24)),
            Handle::StripBottom => (pct(c.top_strip_max_y), (pad.left + pad.right) / 2 - px(40), strip_b + px(8)),
            Handle::Split1 => (pct(c.top_split_1), to_px(&pad, c.top_split_1, 0.0).0 - px(40), strip_b + px(8)),
            Handle::Split2 => (pct(c.top_split_2), to_px(&pad, c.top_split_2, 0.0).0 - px(40), strip_b + px(8)),
            Handle::CornerL => {
                let (x, y) = to_px(&pad, c.corner_left_max_x, c.corner_max_y);
                (format!("{} x {}", pct(c.corner_left_max_x), pct(c.corner_max_y)), x + px(10), y + px(6))
            }
            Handle::CornerR => {
                let (x, y) = to_px(&pad, c.corner_right_min_x, c.corner_max_y);
                (format!("{} x {}", pct(1.0 - c.corner_right_min_x), pct(c.corner_max_y)), x - px(190), y + px(6))
            }
        };
        let r = RECT { left: x, top: y, right: x + px(200), bottom: y + px(22) };
        fill(dc, &RECT { right: r.left + px(8) + s.len() as i32 * px(11), ..r }, BG);
        text(dc, &s, RECT { left: r.left + px(4), ..r }, TEXT, DT_LEFT);
    }

    // Live finger dot.
    if let Some((x, y)) = p.finger {
        let (cx, cy) = to_px(&pad, x, y);
        let rad = px(7);
        let brush = CreateSolidBrush(TEXT);
        let old_b = SelectObject(dc, brush);
        let old_p = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = Ellipse(dc, cx - rad, cy - rad, cx + rad + 1, cy + rad + 1);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        let _ = DeleteObject(brush);
    }
}

/// Sets the dragged bar's value from the mouse x.
fn drag_bar(cfg: &mut Config, hit: Hit, x: i32) {
    let (r, min, max) = match hit {
        Hit::Timeout => (rc(LX, 0, LW, 1), TIMEOUT_MIN, TIMEOUT_MAX),
        Hit::Hold(row) => (hold_bar(row), HOLD_MIN, HOLD_MAX),
        _ => return,
    };
    let frac = ((x - r.left) as f32 / (r.right - r.left) as f32).clamp(0.0, 1.0);
    let ms = min as f32 + frac * (max - min) as f32;
    let ms = ((ms / 100.0).round() * 100.0) as u64;
    match hit {
        Hit::Timeout => cfg.armed_timeout_ms = ms,
        Hit::Hold(row) => cfg.hold_ms[row] = ms,
        _ => {}
    }
}

/// Applies a drag (bar or zone edge) at client point (x, y).
fn drag_to(p: &mut Panel, hit: Hit, x: i32, y: i32) {
    match hit {
        Hit::Zone(h) => {
            let (nx, ny) = to_norm(&pad_rect(p.aspect), x, y);
            zones::apply_drag(&mut p.cfg, h, nx, ny);
        }
        _ => drag_bar(&mut p.cfg, hit, x),
    }
}

/// Reads the edit boxes into the config; returns an error message for an invalid combo.
unsafe fn collect(p: &Panel) -> Result<Config, String> {
    let mut cfg = p.cfg.clone();
    for (i, slot) in EDIT_SLOTS.iter().enumerate() {
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(p.edits[i], &mut buf).max(0) as usize;
        let s = String::from_utf16_lossy(&buf[..n]).trim().to_ascii_uppercase();
        cfg.actions[slot.idx()] = match s.as_str() {
            "" | "OFF" | "NONE" => Action::None,
            "CLAUDE" => Action::Claude,
            w if PLAYBACK_WORDS.iter().any(|(pw, _)| *pw == w) => {
                PLAYBACK_WORDS.iter().find(|(pw, _)| *pw == w).unwrap().1.clone()
            }
            k if parse_combo(k).is_some() => Action::Keys(k.to_ascii_lowercase()),
            k => return Err(format!("UNKNOWN KEYS: {k}")),
        };
    }
    Ok(cfg)
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}

fn resize_cursor(h: Handle) -> PCWSTR {
    match h {
        Handle::LeftEdge | Handle::RightEdge | Handle::Split1 | Handle::Split2 => IDC_SIZEWE,
        Handle::StripBottom => IDC_SIZENS,
        Handle::CornerL => IDC_SIZENWSE,
        Handle::CornerR => IDC_SIZENESW,
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            // Double-buffered to avoid flicker while dragging.
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, client.right, client.bottom);
            let old = SelectObject(mem, bmp);
            PANEL.with_borrow(|p| {
                if let Some(p) = p {
                    paint(mem, p);
                }
            });
            let _ = BitBlt(dc, 0, 0, client.right, client.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let dc = HDC(wparam.0 as _);
            SetTextColor(dc, TEXT);
            SetBkColor(dc, BLOCK);
            let brush = PANEL.with(|p| p.try_borrow().ok().and_then(|p| p.as_ref().map(|p| p.edit_brush)));
            LRESULT(brush.map(|b| b.0 as isize).unwrap_or(0))
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            let handle = PANEL.with_borrow(|p| {
                p.as_ref().filter(|p| p.page == Page::Zones).and_then(|p| handle_at(&p.cfg, &pad_rect(p.aspect), pt.x, pt.y))
            });
            match handle {
                Some(h) => {
                    SetCursor(LoadCursorW(None, resize_cursor(h)).unwrap_or_default());
                    LRESULT(1)
                }
                None => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd); // leave any edit box
            let (x, y) = lparam_xy(lparam);
            let mut close = false;
            let mut show_edits: Option<bool> = None;
            let mut edits = [HWND::default(); 4];
            PANEL.with_borrow_mut(|p| {
                let Some(p) = p else { return };
                edits = p.edits;
                let mut hit = layout(p.page)
                    .into_iter()
                    .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                    .map(|h| h.1);
                if hit.is_none() && p.page == Page::Zones {
                    hit = handle_at(&p.cfg, &pad_rect(p.aspect), x, y).map(Hit::Zone);
                }
                match hit {
                    Some(Hit::Page(pg)) => {
                        if p.page != pg {
                            p.page = pg;
                            p.hover = None;
                            p.status = None;
                            show_edits = Some(pg == Page::Settings);
                        }
                    }
                    Some(Hit::Enabled(on)) => p.cfg.enabled = on,
                    Some(Hit::SliderChoice(slot, i)) => p.cfg.actions[slot.idx()] = SLIDER_CHOICES[i].1.clone(),
                    Some(h @ (Hit::Timeout | Hit::Hold(_) | Hit::Zone(_))) => {
                        drag_to(p, h, x, y);
                        p.dragging = Some(h);
                        SetCapture(hwnd);
                    }
                    Some(Hit::ResetZones) => {
                        zones::reset(&mut p.cfg);
                        p.status = Some(("ZONES RESET  SAVE TO KEEP".into(), false));
                    }
                    Some(Hit::Save) => match collect(p) {
                        Ok(cfg) => {
                            p.cfg = cfg.clone();
                            let boxed = Box::into_raw(Box::new(cfg));
                            if PostMessageW(p.owner, WM_PANEL_SAVE, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                                drop(Box::from_raw(boxed));
                            }
                            p.status = Some(("SAVED".into(), false));
                        }
                        Err(e) => p.status = Some((e, true)),
                    },
                    Some(Hit::Close) => close = true,
                    None => {}
                }
            });
            // Window calls outside the borrow: they can re-enter panel_proc.
            if let Some(show) = show_edits {
                for e in edits {
                    let _ = ShowWindow(e, if show { SW_SHOW } else { SW_HIDE });
                }
            }
            if close {
                let _ = DestroyWindow(hwnd);
            } else {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = lparam_xy(lparam);
            let repaint = PANEL.with_borrow_mut(|p| {
                let Some(p) = p else { return false };
                if let Some(h) = p.dragging {
                    drag_to(p, h, x, y);
                    return true;
                }
                if p.page == Page::Zones {
                    let hover = handle_at(&p.cfg, &pad_rect(p.aspect), x, y);
                    if hover != p.hover {
                        p.hover = hover;
                        return true;
                    }
                }
                false
            });
            if repaint {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        // Capture lost mid-drag (alt-tab, popup): stop dragging, same as a button release.
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
            // try_borrow: SetCapture inside a borrow sends WM_CAPTURECHANGED here re-entrantly.
            PANEL.with(|cell| {
                if let Ok(mut p) = cell.try_borrow_mut() {
                    if let Some(p) = p.as_mut() {
                        p.dragging = None;
                    }
                }
            });
            let _ = ReleaseCapture();
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(p) = PANEL.take() {
                let _ = DeleteObject(p.edit_brush);
                let _ = DeleteObject(p.font);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
