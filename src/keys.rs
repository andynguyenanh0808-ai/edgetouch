use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Parses "ctrl+alt+t", "win+d", "volume_mute", "f5"... into virtual keys (press order).
pub fn parse_combo(s: &str) -> Option<Vec<VIRTUAL_KEY>> {
    let mut keys = Vec::new();
    for part in s.split('+') {
        keys.push(key(&part.trim().to_ascii_lowercase())?);
    }
    (!keys.is_empty()).then_some(keys)
}

fn key(p: &str) -> Option<VIRTUAL_KEY> {
    Some(match p {
        "ctrl" | "control" => VK_CONTROL,
        "alt" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" | "meta" => VK_LWIN,
        "enter" => VK_RETURN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "del" | "delete" => VK_DELETE,
        "insert" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pgup" | "pageup" => VK_PRIOR,
        "pgdn" | "pagedown" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "printscreen" => VK_SNAPSHOT,
        "volume_mute" | "mute" => VK_VOLUME_MUTE,
        "volume_up" => VK_VOLUME_UP,
        "volume_down" => VK_VOLUME_DOWN,
        "media_play" | "play_pause" => VK_MEDIA_PLAY_PAUSE,
        "media_next" => VK_MEDIA_NEXT_TRACK,
        "media_prev" => VK_MEDIA_PREV_TRACK,
        "media_stop" => VK_MEDIA_STOP,
        // Punctuation, by name or as the character itself (US layout positions).
        "period" | "." => VK_OEM_PERIOD,
        "comma" | "," => VK_OEM_COMMA,
        "lbracket" | "[" => VK_OEM_4,
        "rbracket" | "]" => VK_OEM_6,
        "equals" | "=" => VK_OEM_PLUS,
        "minus" | "-" => VK_OEM_MINUS,
        _ => {
            let b = p.as_bytes();
            if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
                VIRTUAL_KEY(b[0].to_ascii_uppercase() as u16)
            } else {
                let n: u16 = p.strip_prefix('f')?.parse().ok()?;
                if !(1..=24).contains(&n) {
                    return None;
                }
                VIRTUAL_KEY(VK_F1.0 + n - 1)
            }
        }
    })
}

/// Navigation keys live on the extended part of the keyboard; without the flag some apps
/// read them as numpad keys.
fn is_extended(vk: VIRTUAL_KEY) -> bool {
    [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_INSERT, VK_DELETE].contains(&vk)
}

/// Presses the keys in order, then releases them in reverse.
pub fn send_combo(keys: &[VIRTUAL_KEY]) {
    let mk = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        // An E0 prefix from VSC_EX marks extended keys (Win, media, ...) beyond the nav list.
        let vsc_ex = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC_EX) };
        if is_extended(vk) || vsc_ex & 0xFF00 == 0xE000 {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    // Players that read scan codes (mpv, PotPlayer) need it filled in.
                    wScan: unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| mk(k, false)).collect();
    inputs.extend(keys.iter().rev().map(|&k| mk(k, true)));
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Full lowercase image path of the process owning `hwnd`.
fn process_path(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let proc_ = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(proc_);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
    }
}

/// (process file name, window title) of the foreground window, e.g. ("vlc.exe", "movie.mkv - VLC").
pub fn foreground_app() -> (String, String) {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let hwnd = GetForegroundWindow();
        let exe = process_path(hwnd)
            .and_then(|p| p.rsplit('\\').next().map(str::to_string))
            .unwrap_or_default();
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        (exe, String::from_utf16_lossy(&buf[..n]))
    }
}

/// Brings the Claude desktop window to the front, launching the app if no window is found.
pub fn activate_claude() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn find(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Option<HWND>);
        if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return true.into();
        }
        let Some(path) = process_path(hwnd) else {
            return true.into();
        };
        // Desktop app only (Store or classic install), not the CLI's claude.exe.
        let desktop = path.ends_with("\\claude.exe")
            && (path.contains("\\windowsapps\\claude_") || path.contains("\\anthropicclaude\\"));
        if desktop {
            *out = Some(hwnd);
            return false.into(); // stop enumerating
        }
        true.into()
    }

    unsafe {
        let mut found: Option<HWND> = None;
        let _ = EnumWindows(Some(find), LPARAM(&mut found as *mut _ as isize));
        if let Some(hwnd) = found {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            // A background process may not take focus; sharing the foreground thread's input
            // state lifts that lock without injecting keys into whatever app is in front.
            let fg = GetForegroundWindow();
            let fg_thread = GetWindowThreadProcessId(fg, None);
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(me, fg_thread, false);
            }
            return true; // found; focus may still be refused, but the window is up
        }
        // Not running or hidden in the tray: the claude:// protocol starts it or makes the
        // single-instance app show its window.
        ShellExecuteW(None, w!("open"), w!("claude://"), None, None, SW_SHOWNORMAL).0 as isize > 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_combos() {
        assert_eq!(parse_combo("Ctrl + Alt + T"), Some(vec![VK_CONTROL, VK_MENU, VIRTUAL_KEY(b'T' as u16)]));
        assert_eq!(parse_combo("win+d"), Some(vec![VK_LWIN, VIRTUAL_KEY(b'D' as u16)]));
        assert_eq!(parse_combo("f12"), Some(vec![VK_F12]));
        assert_eq!(parse_combo("volume_mute"), Some(vec![VK_VOLUME_MUTE]));
        assert_eq!(parse_combo("ctrl+"), None);
        assert_eq!(parse_combo("f25"), None);
        assert_eq!(parse_combo("banana"), None);
    }

    #[test]
    fn parses_punctuation_names_and_characters() {
        assert_eq!(parse_combo("shift+period"), Some(vec![VK_SHIFT, VK_OEM_PERIOD]));
        assert_eq!(parse_combo("shift+comma"), Some(vec![VK_SHIFT, VK_OEM_COMMA]));
        assert_eq!(parse_combo("lbracket"), parse_combo("["));
        assert_eq!(parse_combo("rbracket"), Some(vec![VK_OEM_6]));
        assert_eq!(parse_combo("="), Some(vec![VK_OEM_PLUS]));
        assert_eq!(parse_combo("equals"), Some(vec![VK_OEM_PLUS]));
        assert_eq!(parse_combo("minus"), Some(vec![VK_OEM_MINUS]));
        assert_eq!(parse_combo("backspace"), Some(vec![VK_BACK]));
    }
}
