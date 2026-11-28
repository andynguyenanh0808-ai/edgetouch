//! Per-app keys for the playback actions (speed up/down/reset, skip forward, next).
//! Pure logic: the foreground app is detected and keys are sent elsewhere (main.rs, keys.rs).
use crate::state_machine::Action;

/// speed_up, speed_down, speed_reset, skip_forward, skip_next
pub const COLS: usize = 5;

/// One table row: which app(s) it covers and the key for each playback action.
#[derive(Debug, Clone, PartialEq)]
pub struct AppKeys {
    /// Lowercase process names, e.g. "vlc.exe".
    pub exes: Vec<String>,
    /// Window-title substring as written (matched case-insensitively), e.g. "YouTube".
    pub title: Option<String>,
    pub keys: [Option<String>; COLS],
    /// Presses per gesture for speed_up / speed_down.
    pub repeat: u32,
}

/// Built-in table (A3). Kept as config lines so the default and the parser share one path.
const DEFAULT_LINES: &[&str] = &[
    "vlc.exe | ] | [ | = | alt+right | n | 1",
    "mpv.exe | ] | [ | backspace | right | enter | 1",
    "potplayermini64.exe,potplayermini.exe | c | x | z | right | pgdn | 1",
    "wmplayer.exe | ctrl+shift+g | ctrl+shift+s | ctrl+shift+n | | media_next | 1",
    // unverified: KMPlayer / GOM keys assumed to match PotPlayer's.
    "kmplayer64.exe,gom64.exe | c | x | z | right | pgdn | 1",
    // Listed before YouTube: a title match takes the first matching row, and YouTube Music has
    // no speed keys (next falls back to media_next).
    "chrome.exe,msedge.exe,zen.exe,firefox.exe,browser.exe@YouTube Music | | | | | | 1",
    "chrome.exe,msedge.exe,zen.exe,firefox.exe,browser.exe@YouTube | shift+period | shift+comma | | l | shift+n | 4",
    "chrome.exe,msedge.exe,zen.exe,firefox.exe,browser.exe@Udemy | shift+right | shift+left | | right | | 1",
    "chrome.exe,msedge.exe,zen.exe,firefox.exe,browser.exe@Netflix | | | | right | | 1",
    // Other sites: no letter keys (they would type into web text fields); add
    // "| d | s | r |" here in config.toml if you use the Video Speed Controller extension.
    "chrome.exe,msedge.exe,zen.exe,firefox.exe,browser.exe | | | | right | media_next | 1",
];

pub fn default_table() -> Vec<AppKeys> {
    DEFAULT_LINES.iter().filter_map(|l| AppKeys::parse_line(l)).collect()
}

impl AppKeys {
    /// "exe[,exe][@title] | up | down | reset | skip | next | repeat" (repeat optional, default 1).
    pub fn parse_line(line: &str) -> Option<Self> {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 1 + COLS {
            return None;
        }
        let (apps, title) = match cells[0].split_once('@') {
            Some((a, t)) if !t.trim().is_empty() => (a, Some(t.trim().to_string())),
            Some((a, _)) => (a, None),
            None => (cells[0], None),
        };
        let exes: Vec<String> = apps
            .split(',')
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        if exes.is_empty() {
            return None;
        }
        let mut keys: [Option<String>; COLS] = Default::default();
        for (i, k) in keys.iter_mut().enumerate() {
            let c = cells[1 + i];
            *k = (!c.is_empty()).then(|| c.to_ascii_lowercase());
        }
        let repeat = cells.get(1 + COLS).and_then(|r| r.parse().ok()).unwrap_or(1).clamp(1, 20);
        Some(Self { exes, title, keys, repeat })
    }

    pub fn to_line(&self) -> String {
        let mut s = self.exes.join(",");
        if let Some(t) = &self.title {
            s.push('@');
            s.push_str(t);
        }
        for k in &self.keys {
            s.push_str(" | ");
            s.push_str(k.as_deref().unwrap_or(""));
        }
        s.push_str(&format!(" | {}", self.repeat));
        s
    }
}

/// The row for this app: a row whose title matches wins over the app's generic row.
pub fn lookup<'a>(table: &'a [AppKeys], exe: &str, title: &str) -> Option<&'a AppKeys> {
    let exe = exe.to_ascii_lowercase();
    let title = title.to_lowercase();
    let for_app = || table.iter().filter(|e| e.exes.iter().any(|x| *x == exe));
    for_app()
        .find(|e| e.title.as_ref().is_some_and(|t| title.contains(&t.to_lowercase())))
        .or_else(|| for_app().find(|e| e.title.is_none()))
}

/// What a playback gesture does in the current foreground app.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Key combo to send, or None to send nothing.
    pub combo: Option<String>,
    pub times: u32,
    /// OSD text, e.g. "SKIP · VLC", "NO KEY: NOTEPAD".
    pub label: String,
}

fn verb(col: usize) -> &'static str {
    ["SPEED +", "SPEED -", "SPEED 1X", "SKIP", "NEXT"][col]
}

/// "vlc.exe" -> "VLC"; "" -> "?".
fn app_name(exe: &str) -> String {
    let stem = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let stem = stem.strip_suffix(".exe").or_else(|| stem.strip_suffix(".EXE")).unwrap_or(stem);
    if stem.is_empty() { "?".into() } else { stem.to_uppercase() }
}

/// Decides the keys for `action` in the app `exe` whose foreground window title is `title`.
/// Apps not in the table get no keys (so typing apps like Notepad are never typed into),
/// except skip_next, which falls back to the system-wide media_next key.
pub fn plan(action: &Action, exe: &str, title: &str, table: &[AppKeys]) -> Option<Plan> {
    let col = action.app_column()?;
    let row = lookup(table, exe, title);
    let name = match row.and_then(|r| r.title.as_ref()) {
        Some(t) => t.to_uppercase(),
        None => app_name(exe),
    };
    if let Some(key) = row.and_then(|r| r.keys[col].clone()) {
        let times = if col < 2 { row.map_or(1, |r| r.repeat) } else { 1 };
        return Some(Plan { combo: Some(key), times, label: format!("{} · {}", verb(col), name) });
    }
    if col == 4 {
        return Some(Plan { combo: Some("media_next".into()), times: 1, label: "NEXT · MEDIA".into() });
    }
    Some(Plan { combo: None, times: 0, label: format!("NO KEY: {name}") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::parse_combo;

    #[test]
    fn parses_config_lines() {
        let e = AppKeys::parse_line("chrome.exe@YouTube | shift+period | shift+comma | | l | shift+n | 4").unwrap();
        assert_eq!(e.exes, vec!["chrome.exe"]);
        assert_eq!(e.title.as_deref(), Some("YouTube"));
        assert_eq!(e.keys[0].as_deref(), Some("shift+period"));
        assert_eq!(e.keys[2], None, "empty cell = no key");
        assert_eq!(e.repeat, 4);
        assert_eq!(AppKeys::parse_line(&e.to_line()), Some(e));

        let v = AppKeys::parse_line("VLC.exe | ] | [ | = | alt+right | n").unwrap();
        assert_eq!(v.exes, vec!["vlc.exe"]);
        assert_eq!(v.repeat, 1, "repeat optional");
        assert_eq!(AppKeys::parse_line("vlc.exe | ]"), None, "too few cells");
    }

    #[test]
    fn every_default_key_parses() {
        let table = default_table();
        assert_eq!(table.len(), DEFAULT_LINES.len());
        for row in &table {
            for k in row.keys.iter().flatten() {
                assert!(parse_combo(k).is_some(), "{k} in {}", row.to_line());
            }
        }
    }

    #[test]
    fn lookup_by_process_and_title() {
        let t = default_table();
        let yt = lookup(&t, "chrome.exe", "Lofi beats - YouTube - Google Chrome").unwrap();
        assert_eq!(yt.title.as_deref(), Some("YouTube"));
        let music = lookup(&t, "chrome.exe", "Song - YouTube Music").unwrap();
        assert_eq!(music.title.as_deref(), Some("YouTube Music"));
        assert_eq!(plan(&Action::SpeedUp, "chrome.exe", "Song - YouTube Music", &t).unwrap().combo, None);
        let other = lookup(&t, "msedge.exe", "Some blog - Microsoft Edge").unwrap();
        assert_eq!(other.title, None, "generic browser row");
        assert_eq!(lookup(&t, "VLC.EXE", "movie.mkv").unwrap().keys[3].as_deref(), Some("alt+right"));
        assert!(lookup(&t, "notepad.exe", "notes.txt").is_none());
    }

    #[test]
    fn plans_keys_labels_and_repeat() {
        let t = default_table();
        let p = plan(&Action::SkipForward, "vlc.exe", "movie", &t).unwrap();
        assert_eq!(p, Plan { combo: Some("alt+right".into()), times: 1, label: "SKIP · VLC".into() });
        let p = plan(&Action::SpeedUp, "chrome.exe", "x - YouTube", &t).unwrap();
        assert_eq!((p.combo.as_deref(), p.times, p.label.as_str()), (Some("shift+period"), 4, "SPEED + · YOUTUBE"));
        // repeat only applies to the speed actions
        assert_eq!(plan(&Action::SkipForward, "chrome.exe", "x - YouTube", &t).unwrap().times, 1);
    }

    #[test]
    fn unknown_app_gets_no_keys() {
        let t = default_table();
        let p = plan(&Action::SpeedUp, "notepad.exe", "notes.txt - Notepad", &t).unwrap();
        assert_eq!(p.combo, None);
        assert_eq!(p.label, "NO KEY: NOTEPAD");
        // Known app without that key: also nothing (wmplayer has no skip_forward).
        assert_eq!(plan(&Action::SkipForward, "wmplayer.exe", "", &t).unwrap().combo, None);
    }

    #[test]
    fn skip_next_falls_back_to_media_next() {
        let t = default_table();
        for (exe, title) in [("spotify.exe", "Spotify Premium"), ("notepad.exe", "x"), ("chrome.exe", "Udemy course")] {
            let p = plan(&Action::SkipNext, exe, title, &t).unwrap();
            assert_eq!(p.combo.as_deref(), Some("media_next"), "{exe}");
        }
        assert_eq!(plan(&Action::SkipNext, "vlc.exe", "", &t).unwrap().combo.as_deref(), Some("n"));
    }

    #[test]
    fn non_playback_actions_have_no_plan() {
        assert_eq!(plan(&Action::Claude, "vlc.exe", "", &default_table()), None);
    }
}
