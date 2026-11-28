use crate::app_keys::AppKeys;
use crate::hid_touchpad::TouchFrame;

/// How long clicks stay swallowed after a gesture finger lifts (covers tap-to-click latency).
const CLICK_GRACE_MS: u64 = 300;
/// No frames for this long while sliding = lift packet lost; release the cursor.
const WATCHDOG_MS: u64 = 500;

/// The two vertical sliders, armed by double-tapping their top corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn slot(self) -> Slot {
        match self {
            Side::Left => Slot::Left,
            Side::Right => Slot::Right,
        }
    }
}

/// Every assignable gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Double-tap top-left corner, then slide the left edge.
    Left,
    /// Double-tap top-right corner, then slide the right edge.
    Right,
    /// Hold still > hold_ms in the left / middle / right third of the top strip.
    TopLeft,
    TopMid,
    TopRight,
    /// Triple-tap the top-left corner.
    CornerTriple,
}

impl Slot {
    pub const ALL: [Slot; 6] = [Slot::Left, Slot::Right, Slot::TopLeft, Slot::TopMid, Slot::TopRight, Slot::CornerTriple];
    pub fn idx(self) -> usize {
        self as usize
    }
    pub fn key(self) -> &'static str {
        match self {
            Slot::Left => "left_action",
            Slot::Right => "right_action",
            Slot::TopLeft => "top_left_hold",
            Slot::TopMid => "top_mid_hold",
            Slot::TopRight => "top_right_hold",
            Slot::CornerTriple => "top_left_triple",
        }
    }
}

/// What a gesture does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    None,
    /// Slider actions (only meaningful for Slot::Left / Slot::Right).
    Brightness,
    Volume,
    /// Bring the Claude desktop window to the front.
    Claude,
    /// Key combo, e.g. "ctrl+alt+t", "win+d", "volume_mute".
    Keys(String),
    /// Playback actions, resolved per foreground app through the app_keys table.
    SpeedUp,
    SpeedDown,
    SpeedReset,
    SkipForward,
    SkipNext,
}

impl Action {
    pub fn parse(s: &str) -> Self {
        let lower = s.trim().trim_matches('"').trim().to_ascii_lowercase();
        match lower.as_str() {
            "brightness" => Action::Brightness,
            "volume" => Action::Volume,
            "claude" => Action::Claude,
            "speed_up" => Action::SpeedUp,
            "speed_down" => Action::SpeedDown,
            "speed_reset" => Action::SpeedReset,
            "skip_forward" => Action::SkipForward,
            "skip_next" => Action::SkipNext,
            _ => match lower.strip_prefix("keys:") {
                Some(k) if !k.trim().is_empty() => Action::Keys(k.trim().to_string()),
                _ => Action::None,
            },
        }
    }

    pub fn to_config(&self) -> String {
        match self {
            Action::None => "none".into(),
            Action::Brightness => "brightness".into(),
            Action::Volume => "volume".into(),
            Action::Claude => "claude".into(),
            Action::Keys(k) => format!("keys:{k}"),
            Action::SpeedUp => "speed_up".into(),
            Action::SpeedDown => "speed_down".into(),
            Action::SpeedReset => "speed_reset".into(),
            Action::SkipForward => "skip_forward".into(),
            Action::SkipNext => "skip_next".into(),
        }
    }

    /// Column in the app_keys table for playback actions.
    pub fn app_column(&self) -> Option<usize> {
        match self {
            Action::SpeedUp => Some(0),
            Action::SpeedDown => Some(1),
            Action::SpeedReset => Some(2),
            Action::SkipForward => Some(3),
            Action::SkipNext => Some(4),
            _ => None,
        }
    }

    fn is_slider(&self) -> bool {
        matches!(self, Action::Brightness | Action::Volume)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Absolute slider position, mapped and quantized to 0.0..=1.0.
    Level { side: Side, level: f32 },
    /// A one-shot gesture completed (hold or triple-tap).
    Fire(Slot),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ControllerOutput {
    pub lock_cursor: bool,
    pub swallow_click: bool,
    pub event: Option<Event>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub enabled: bool,
    /// Indexed by Slot::idx().
    pub actions: [Action; 6],

    // Vertical edges: narrow entry corridor (re-touch) and wider active corridor (while sliding)
    pub entry_left_max_x: f32,
    pub entry_right_min_x: f32,
    pub active_left_max_x: f32,
    pub active_right_min_x: f32,

    // Top corners
    pub corner_left_max_x: f32,
    pub corner_right_min_x: f32,
    pub corner_max_y: f32,

    // Top strip, split into three equal holds
    pub top_strip_max_y: f32,
    /// Boundaries between the left|middle and middle|right holds (normalized x).
    pub top_split_1: f32,
    pub top_split_2: f32,
    /// Hold time per third: [left, middle, right].
    pub hold_ms: [u64; 3],
    pub hold_max_drift: f32,

    pub tap_max_duration_ms: u64,
    pub tap_max_drift: f32,
    pub double_tap_max_gap_ms: u64,
    /// Auto-disarm a slider after this long without touching its edge.
    pub armed_timeout_ms: u64,
    pub jitter_deadzone: f32,
    pub step_size: f32,
    /// This much of each end of a slider maps to exactly 0% / 100%.
    pub edge_margin: f32,
    /// Per-app keys for the playback actions (see app_keys.rs).
    pub app_keys: Vec<AppKeys>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            actions: [
                Action::Brightness,
                Action::Volume,
                Action::Keys("win+d".into()),
                Action::Keys("media_play".into()),
                Action::SkipNext,
                Action::Claude,
            ],
            entry_left_max_x: 0.065,
            entry_right_min_x: 0.935,
            active_left_max_x: 0.10,
            active_right_min_x: 0.90,
            corner_left_max_x: 0.085,
            corner_right_min_x: 0.915,
            corner_max_y: 0.20,
            top_strip_max_y: 0.12,
            top_split_1: 0.333,
            top_split_2: 0.667,
            hold_ms: [2000, 2000, 2000],
            // A resting finger rolls a few mm on a large glass pad; 4% cancelled real holds.
            hold_max_drift: 0.07,
            tap_max_duration_ms: 250,
            tap_max_drift: 0.03,
            double_tap_max_gap_ms: 350,
            armed_timeout_ms: 2500,
            jitter_deadzone: 0.008,
            step_size: 0.01,
            edge_margin: 0.05,
            app_keys: crate::app_keys::default_table(),
        }
    }
}

fn set<T: std::str::FromStr>(dst: &mut T, v: &str) {
    if let Ok(n) = v.trim_matches('"').parse() {
        *dst = n;
    }
}

impl Config {
    pub fn action(&self, slot: Slot) -> &Action {
        &self.actions[slot.idx()]
    }

    pub fn load_from_file_or_default(path: &std::path::Path) -> Self {
        let mut config = Self::default();
        if let Ok(content) = std::fs::read_to_string(path) {
            config.parse_lines(&content);
        } else {
            let _ = std::fs::write(path, config.to_toml());
        }
        config
    }

    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_toml())
    }

    pub fn parse_lines(&mut self, content: &str) {
        // Any app_keys line in the file replaces the built-in table as a whole.
        let mut app_keys = Vec::new();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            // First '=' only: app_keys values may contain '=' (e.g. VLC's speed reset key).
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if let Some(slot) = Slot::ALL.iter().find(|s| s.key() == k) {
                self.actions[slot.idx()] = Action::parse(v);
                continue;
            }
            match k {
                // Text between the first and last quote, so a trailing "# comment" is ignored.
                "app_keys" => {
                    let inner = match (v.find('"'), v.rfind('"')) {
                        (Some(a), Some(b)) if b > a => &v[a + 1..b],
                        _ => v,
                    };
                    app_keys.extend(AppKeys::parse_line(inner));
                }
                "top_split_1" => set(&mut self.top_split_1, v),
                "top_split_2" => set(&mut self.top_split_2, v),
                "enabled" => set(&mut self.enabled, v),
                "entry_left_max_x" => set(&mut self.entry_left_max_x, v),
                "entry_right_min_x" => set(&mut self.entry_right_min_x, v),
                "active_left_max_x" => set(&mut self.active_left_max_x, v),
                "active_right_min_x" => set(&mut self.active_right_min_x, v),
                "corner_left_max_x" => set(&mut self.corner_left_max_x, v),
                "corner_right_min_x" => set(&mut self.corner_right_min_x, v),
                "corner_max_y" => set(&mut self.corner_max_y, v),
                "top_strip_max_y" => set(&mut self.top_strip_max_y, v),
                "top_left_hold_ms" => set(&mut self.hold_ms[0], v),
                "top_mid_hold_ms" => set(&mut self.hold_ms[1], v),
                "top_right_hold_ms" => set(&mut self.hold_ms[2], v),
                "hold_max_drift" => set(&mut self.hold_max_drift, v),
                "tap_max_duration_ms" => set(&mut self.tap_max_duration_ms, v),
                "tap_max_drift" => set(&mut self.tap_max_drift, v),
                "double_tap_max_gap_ms" => set(&mut self.double_tap_max_gap_ms, v),
                "armed_timeout_ms" => set(&mut self.armed_timeout_ms, v),
                "jitter_deadzone" => set(&mut self.jitter_deadzone, v),
                "step_size" => set(&mut self.step_size, v),
                "edge_margin" => set(&mut self.edge_margin, v),
                _ => {}
            }
        }
        if !app_keys.is_empty() {
            self.app_keys = app_keys;
        }
        crate::zones::sanitize(self);
    }

    pub fn to_toml(&self) -> String {
        let a = |s: Slot| self.action(s).to_config();
        let mut out = format!(
            r#"# EdgeTouch configuration. Written by the Settings panel; hand edits are fine.
enabled = {}

# Actions: none | brightness | volume (sliders only) | claude | keys:<combo>
#          speed_up | speed_down | speed_reset | skip_forward | skip_next (per app, see app_keys)
# Combo examples: keys:ctrl+alt+t  keys:win+d  keys:volume_mute  keys:media_play  keys:f5
# Double-tap either top corner, then slide the left and/or right edge:
left_action = "{}"
right_action = "{}"
# Triple-tap the top-left corner:
top_left_triple = "{}"
# Hold still in the left / middle / right third of the top strip:
top_left_hold = "{}"
top_mid_hold = "{}"
top_right_hold = "{}"
# How long each third must be held (ms)
top_left_hold_ms = {}
top_mid_hold_ms = {}
top_right_hold_ms = {}
hold_max_drift = {}

# Auto-disarm the sliders after this long without touching an edge (ms)
armed_timeout_ms = {}

# Absolute slider: finger position = level. edge_margin at each end maps to 0% / 100%.
edge_margin = {}
step_size = {}
jitter_deadzone = {}

# Zones (normalized 0..1)
entry_left_max_x = {}
entry_right_min_x = {}
active_left_max_x = {}
active_right_min_x = {}
corner_left_max_x = {}
corner_right_min_x = {}
corner_max_y = {}
top_strip_max_y = {}
top_split_1 = {}
top_split_2 = {}

# Tap timing (ms) and drift tolerance
tap_max_duration_ms = {}
tap_max_drift = {}
double_tap_max_gap_ms = {}

# Per-app keys for the playback actions, one line per app (several lines allowed):
#   app_keys = "exe[,exe...][@title substring] | speed_up | speed_down | speed_reset | skip_forward | skip_next | repeat"
# Empty cell = no key for that app. repeat applies to speed_up/speed_down (YouTube: 4 x 0.25 = +1x).
# skip_next falls back to the system media_next key when the app has none.
# Unverified until tried by hand: kmplayer64/gom64, and the mpv, YouTube, Udemy and Netflix keys.
"#,
            self.enabled,
            a(Slot::Left),
            a(Slot::Right),
            a(Slot::CornerTriple),
            a(Slot::TopLeft),
            a(Slot::TopMid),
            a(Slot::TopRight),
            self.hold_ms[0],
            self.hold_ms[1],
            self.hold_ms[2],
            self.hold_max_drift,
            self.armed_timeout_ms,
            self.edge_margin,
            self.step_size,
            self.jitter_deadzone,
            self.entry_left_max_x,
            self.entry_right_min_x,
            self.active_left_max_x,
            self.active_right_min_x,
            self.corner_left_max_x,
            self.corner_right_min_x,
            self.corner_max_y,
            self.top_strip_max_y,
            self.top_split_1,
            self.top_split_2,
            self.tap_max_duration_ms,
            self.tap_max_drift,
            self.double_tap_max_gap_ms,
        );
        for e in &self.app_keys {
            out.push_str(&format!("app_keys = \"{}\"\n", e.to_line()));
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Idle,
    CornerTap1Down {
        side: Side,
        start_x: f32,
        start_y: f32,
        start_time_ms: u64,
        last_x: f32,
        last_y: f32,
    },
    CornerTap1Up {
        side: Side,
        up_time_ms: u64,
    },
    /// Entered on the 2nd tap. Slides if the side has a slider action; a quick 3rd tap
    /// on the top-left corner fires CornerTriple instead.
    Armed {
        side: Side,
        slider: bool,
        anchor_x: f32,
        anchor_y: f32,
        /// Level applies only after moving past the deadzone, so taps never jump the level.
        moved: bool,
        last_level: Option<f32>,
        is_sliding: bool,
        press_ms: u64,
        last_frame_ms: u64,
        lifted_time_ms: Option<u64>,
        /// Set when the last touch was a clean tap: the next press may complete a triple-tap.
        tap_up_ms: Option<u64>,
        /// The current touch is a 3rd tap candidate; fires on a clean release, not on press,
        /// so re-touching the corner to slide never opens Claude by accident.
        triple_pending: bool,
    },
    /// Finger resting in a top-strip third; fires after hold_ms.
    HoldPending {
        slot: Slot,
        start_x: f32,
        start_y: f32,
        start_ms: u64,
    },
    /// After a one-shot fired: swallow clicks until the finger lifts + grace.
    Swallow { last_frame_ms: u64, lifted: bool },
}

pub struct EdgeController {
    pub config: Config,
    pub state: State,
    prev_tip_down: bool,
}

fn used(c: &Config, s: Slot) -> bool {
    *c.action(s) != Action::None
}

fn side_slider(c: &Config, side: Side) -> bool {
    c.action(side.slot()).is_slider()
}

fn any_slider(c: &Config) -> bool {
    side_slider(c, Side::Left) || side_slider(c, Side::Right)
}

fn hold_ms_for(c: &Config, slot: Slot) -> u64 {
    match slot {
        Slot::TopLeft => c.hold_ms[0],
        Slot::TopMid => c.hold_ms[1],
        _ => c.hold_ms[2],
    }
}

fn corner_at(c: &Config, x: f32, y: f32) -> Option<Side> {
    if y > c.corner_max_y {
        return None;
    }
    // Either corner arms both edge sliders; corners only capture taps when there is a slider
    // to arm (or, top-left, the triple-tap).
    if x <= c.corner_left_max_x && (any_slider(c) || used(c, Slot::CornerTriple)) {
        return Some(Side::Left);
    }
    if x >= c.corner_right_min_x && any_slider(c) {
        return Some(Side::Right);
    }
    None
}

fn top_third_at(c: &Config, x: f32, y: f32) -> Option<Slot> {
    if y > c.top_strip_max_y {
        return None;
    }
    let slot = if x < c.top_split_1 {
        Slot::TopLeft
    } else if x < c.top_split_2 {
        Slot::TopMid
    } else {
        Slot::TopRight
    };
    used(c, slot).then_some(slot)
}

fn in_entry(c: &Config, side: Side, x: f32, y: f32) -> bool {
    match side {
        Side::Left => x <= c.entry_left_max_x || (x <= c.corner_left_max_x && y <= c.corner_max_y),
        Side::Right => x >= c.entry_right_min_x || (x >= c.corner_right_min_x && y <= c.corner_max_y),
    }
}

fn in_active(c: &Config, side: Side, x: f32) -> bool {
    match side {
        Side::Left => x <= c.active_left_max_x,
        Side::Right => x >= c.active_right_min_x,
    }
}

/// Absolute mapping: top of the edge = 1.0, bottom = 0.0.
fn level_for(c: &Config, y: f32) -> f32 {
    let m = c.edge_margin.clamp(0.0, 0.45);
    let l = ((1.0 - y - m) / (1.0 - 2.0 * m)).clamp(0.0, 1.0);
    let step = c.step_size.max(0.001);
    ((l / step).round() * step).clamp(0.0, 1.0)
}

const SWALLOW: ControllerOutput = ControllerOutput { lock_cursor: false, swallow_click: true, event: None };

impl EdgeController {
    pub fn new(config: Config) -> Self {
        Self { config, state: State::Idle, prev_tip_down: false }
    }

    #[cfg(test)]
    pub fn reset(&mut self) -> ControllerOutput {
        self.state = State::Idle;
        self.prev_tip_down = false;
        ControllerOutput::default()
    }

    fn fire(&mut self, slot: Slot, now_ms: u64, lifted: bool) -> ControllerOutput {
        self.state = State::Swallow { last_frame_ms: now_ms, lifted };
        ControllerOutput { event: Some(Event::Fire(slot)), ..SWALLOW }
    }

    fn reset_idle(&mut self) -> ControllerOutput {
        self.state = State::Idle;
        ControllerOutput::default()
    }

    /// Starts a gesture from Idle on a fresh single-finger press. Also used to re-dispatch a
    /// press that ended another state, so that press is not lost.
    fn press_from_idle(&mut self, f: &TouchFrame) -> ControllerOutput {
        self.state = State::Idle;
        if f.contact_count != 1 || !f.confidence {
            return ControllerOutput::default();
        }
        let cfg = &self.config;
        if let Some(side) = corner_at(cfg, f.x, f.y) {
            self.state = State::CornerTap1Down {
                side,
                start_x: f.x,
                start_y: f.y,
                start_time_ms: f.timestamp_ms,
                last_x: f.x,
                last_y: f.y,
            };
            return SWALLOW;
        }
        if let Some(slot) = top_third_at(cfg, f.x, f.y) {
            let ts = f.timestamp_ms;
            self.state = State::HoldPending { slot, start_x: f.x, start_y: f.y, start_ms: ts };
        }
        ControllerOutput::default()
    }

    pub fn tick(&mut self, now_ms: u64) -> ControllerOutput {
        let cfg = &self.config;
        match self.state {
            State::CornerTap1Down { start_time_ms, .. } => {
                if now_ms.saturating_sub(start_time_ms) > cfg.tap_max_duration_ms {
                    self.state = State::Idle;
                    return ControllerOutput::default();
                }
                SWALLOW
            }
            State::CornerTap1Up { up_time_ms, .. } => {
                if now_ms.saturating_sub(up_time_ms) > cfg.double_tap_max_gap_ms {
                    self.state = State::Idle;
                    return ControllerOutput::default();
                }
                SWALLOW
            }
            // Completes on ticks too: some pads stop reporting a perfectly still finger, and
            // cancelling on silence made real holds fail.
            State::HoldPending { slot, start_ms, .. } => {
                if now_ms.saturating_sub(start_ms) >= hold_ms_for(cfg, slot) {
                    return self.fire(slot, now_ms, false);
                }
                ControllerOutput::default()
            }
            State::Swallow { last_frame_ms, lifted } => {
                let limit = if lifted { CLICK_GRACE_MS } else { WATCHDOG_MS };
                if now_ms.saturating_sub(last_frame_ms) > limit {
                    self.state = State::Idle;
                    return ControllerOutput::default();
                }
                SWALLOW
            }
            State::Armed { side, ref mut is_sliding, last_frame_ms, ref mut lifted_time_ms, .. } if *is_sliding => {
                if now_ms.saturating_sub(last_frame_ms) > WATCHDOG_MS {
                    *is_sliding = false;
                    *lifted_time_ms = Some(now_ms);
                    return ControllerOutput::default();
                }
                ControllerOutput { lock_cursor: side_slider(cfg, side), ..SWALLOW }
            }
            State::Armed { slider, lifted_time_ms: Some(t), .. } => {
                // Without a slider the state only waits for the 3rd tap.
                let timeout = if slider { cfg.armed_timeout_ms } else { cfg.double_tap_max_gap_ms };
                if now_ms.saturating_sub(t) > timeout {
                    self.state = State::Idle;
                    return ControllerOutput::default();
                }
                ControllerOutput { swallow_click: now_ms.saturating_sub(t) <= CLICK_GRACE_MS, ..Default::default() }
            }
            _ => ControllerOutput::default(),
        }
    }

    pub fn update(&mut self, f: TouchFrame) -> ControllerOutput {
        // Multi-finger abort. Keep prev_tip_down as-is so the finger left behind after a
        // 2-finger gesture does not count as a fresh press.
        if f.contact_count > 1 {
            self.state = State::Idle;
            self.prev_tip_down = f.tip_down;
            return ControllerOutput::default();
        }

        let pressed = f.tip_down && !self.prev_tip_down;
        let released = !f.tip_down && self.prev_tip_down;
        self.prev_tip_down = f.tip_down;
        let ts = f.timestamp_ms;

        let cfg = &self.config;
        let mut out = ControllerOutput::default();

        match self.state {
            State::Idle => {
                if pressed {
                    return self.press_from_idle(&f);
                }
            }

            State::HoldPending { slot, start_x, start_y, start_ms } => {
                if !f.tip_down || (f.x - start_x).hypot(f.y - start_y) > cfg.hold_max_drift {
                    self.state = State::Idle;
                } else if ts.saturating_sub(start_ms) >= hold_ms_for(cfg, slot) {
                    return self.fire(slot, ts, false);
                }
            }

            State::CornerTap1Down { side, start_x, start_y, start_time_ms, ref mut last_x, ref mut last_y } => {
                if !f.confidence {
                    self.state = State::Idle;
                    return out;
                }
                let duration = ts.saturating_sub(start_time_ms);
                if released {
                    // Use the last touching position: lift frames may carry junk coordinates.
                    let drift = (*last_x - start_x).hypot(*last_y - start_y);
                    if duration <= cfg.tap_max_duration_ms && drift <= cfg.tap_max_drift {
                        self.state = State::CornerTap1Up { side, up_time_ms: ts };
                        out.swallow_click = true;
                    } else {
                        self.state = State::Idle;
                    }
                } else if f.tip_down {
                    *last_x = f.x;
                    *last_y = f.y;
                    let drift = (f.x - start_x).hypot(f.y - start_y);
                    if duration > cfg.tap_max_duration_ms || drift > cfg.tap_max_drift {
                        self.state = State::Idle;
                    } else {
                        out.swallow_click = true;
                    }
                }
            }

            State::CornerTap1Up { side, up_time_ms } => {
                if ts.saturating_sub(up_time_ms) > cfg.double_tap_max_gap_ms {
                    self.state = State::Idle;
                } else if pressed && f.contact_count == 1 && f.confidence {
                    if corner_at(cfg, f.x, f.y) == Some(side) {
                        // Arms both edges: `slider` = any edge slider is assigned.
                        let slider = any_slider(cfg);
                        let lock = side_slider(cfg, side);
                        self.state = State::Armed {
                            side,
                            slider,
                            anchor_x: f.x,
                            anchor_y: f.y,
                            moved: false,
                            last_level: None,
                            is_sliding: true,
                            press_ms: ts,
                            last_frame_ms: ts,
                            lifted_time_ms: None,
                            tap_up_ms: None,
                            triple_pending: false,
                        };
                        out.lock_cursor = lock;
                        out.swallow_click = true;
                    } else {
                        self.state = State::Idle;
                    }
                } else {
                    out.swallow_click = true;
                }
            }

            State::Swallow { ref mut last_frame_ms, ref mut lifted } => {
                if f.tip_down {
                    if pressed {
                        return self.press_from_idle(&f);
                    }
                    *last_frame_ms = ts;
                    out.swallow_click = true;
                } else {
                    if !*lifted {
                        *lifted = true;
                        *last_frame_ms = ts;
                    }
                    if ts.saturating_sub(*last_frame_ms) > CLICK_GRACE_MS {
                        self.state = State::Idle;
                    } else {
                        out.swallow_click = true;
                    }
                }
            }

            State::Armed {
                ref mut side,
                slider,
                ref mut anchor_x,
                ref mut anchor_y,
                ref mut moved,
                ref mut last_level,
                ref mut is_sliding,
                ref mut press_ms,
                ref mut last_frame_ms,
                ref mut lifted_time_ms,
                ref mut tap_up_ms,
                ref mut triple_pending,
            } => {
                *last_frame_ms = ts;

                // Enforce timeouts here too, in case no tick ran since the lift.
                if let Some(t) = *lifted_time_ms {
                    let timeout = if slider { cfg.armed_timeout_ms } else { cfg.double_tap_max_gap_ms };
                    if ts.saturating_sub(t) > timeout {
                        return if pressed { self.press_from_idle(&f) } else { self.reset_idle() };
                    }
                }

                if f.tip_down {
                    if pressed {
                        // A quick 3rd touch on the top-left corner may be a triple-tap; it is
                        // decided on release, so re-touching to slide still works.
                        let candidate = *side == Side::Left
                            && used(cfg, Slot::CornerTriple)
                            && tap_up_ms.is_some_and(|t| ts.saturating_sub(t) <= cfg.double_tap_max_gap_ms)
                            && corner_at(cfg, f.x, f.y) == Some(Side::Left);
                        // Both edges are armed: the touched edge decides which slider moves.
                        let edge = [Side::Left, Side::Right]
                            .into_iter()
                            .find(|s| side_slider(cfg, *s) && in_entry(cfg, *s, f.x, f.y));
                        match (candidate, edge) {
                            (true, _) => *side = Side::Left,
                            (false, Some(s)) => *side = s,
                            // Not ours: let the press start whatever it starts from Idle.
                            (false, None) => return self.press_from_idle(&f),
                        }
                        *triple_pending = candidate;
                        *last_level = None;
                        *is_sliding = true;
                        *lifted_time_ms = None;
                        *tap_up_ms = None;
                        *anchor_x = f.x;
                        *anchor_y = f.y;
                        *moved = false;
                        *press_ms = ts;
                        out.lock_cursor = side_slider(cfg, *side);
                        out.swallow_click = true;
                    } else if *is_sliding {
                        out.swallow_click = true;
                        // Taps may wobble up to tap_max_drift; only more than that is a slide,
                        // so a sloppy tap never jumps the level.
                        if !*moved && (f.x - *anchor_x).hypot(f.y - *anchor_y) > cfg.tap_max_drift {
                            *moved = true;
                            *triple_pending = false;
                        }
                        if side_slider(cfg, *side) {
                            // Leaving the active corridor while sliding disarms (no dead band).
                            if !in_active(cfg, *side, f.x) {
                                self.state = State::Idle;
                                return ControllerOutput::default();
                            }
                            out.lock_cursor = true;
                            if *moved {
                                let level = level_for(cfg, f.y);
                                if *last_level != Some(level) {
                                    *last_level = Some(level);
                                    out.event = Some(Event::Level { side: *side, level });
                                }
                            }
                        }
                    }
                } else {
                    // Lift: never compute a level from a lift frame (coordinates can jump).
                    let clean_tap = *is_sliding && !*moved && ts.saturating_sub(*press_ms) <= cfg.tap_max_duration_ms;
                    if clean_tap && *triple_pending {
                        return self.fire(Slot::CornerTriple, ts, true);
                    }
                    *triple_pending = false;
                    if clean_tap {
                        *tap_up_ms = Some(ts);
                    }
                    *is_sliding = false;
                    let t = *lifted_time_ms.get_or_insert(ts);
                    out.swallow_click = ts.saturating_sub(t) <= CLICK_GRACE_MS;
                }
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fr(ts: u64, n: u8, tip: bool, x: f32, y: f32) -> TouchFrame {
        TouchFrame { timestamp_ms: ts, contact_count: n, tip_down: tip, confidence: true, x, y }
    }

    /// Double-tap at (x, y): down 100, up 150, down 300. Returns the 3rd output.
    fn double_tap(c: &mut EdgeController, x: f32, y: f32) -> ControllerOutput {
        c.update(fr(100, 1, true, x, y));
        c.update(fr(150, 1, false, x, y));
        c.update(fr(300, 1, true, x, y))
    }

    fn level(out: ControllerOutput) -> (Side, f32) {
        match out.event {
            Some(Event::Level { side, level }) => (side, level),
            other => panic!("expected Level, got {other:?}"),
        }
    }

    fn with(slot: Slot, a: Action) -> Config {
        let mut c = Config::default();
        c.actions[slot.idx()] = a;
        c
    }

    #[test]
    fn center_touch_stays_idle() {
        let mut c = EdgeController::new(Config::default());
        assert_eq!(c.update(fr(100, 1, true, 0.5, 0.5)), ControllerOutput::default());
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn palm_low_confidence_ignored() {
        let mut c = EdgeController::new(Config::default());
        let f = TouchFrame { confidence: false, ..fr(100, 1, true, 0.05, 0.10) };
        assert_eq!(c.update(f), ControllerOutput::default());
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn single_corner_tap_does_not_arm() {
        let mut c = EdgeController::new(Config::default());
        assert!(c.update(fr(100, 1, true, 0.05, 0.10)).swallow_click);
        assert!(c.update(fr(150, 1, false, 0.05, 0.10)).swallow_click);
        assert!(!c.tick(560).swallow_click);
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn left_slider_uses_absolute_full_height_scale() {
        let mut c = EdgeController::new(Config::default());
        let out = double_tap(&mut c, 0.05, 0.10);
        assert!(out.lock_cursor && out.swallow_click);
        assert_eq!(out.event, None, "arming tap must not change the level");

        let (side, l) = level(c.update(fr(320, 1, true, 0.05, 0.50)));
        assert_eq!(side, Side::Left);
        assert!((l - 0.50).abs() < 1e-4, "middle of the pad = 50%, got {l}");
        assert!((level(c.update(fr(340, 1, true, 0.05, 0.01))).1 - 1.0).abs() < 1e-4, "top = 100%");
        assert!(level(c.update(fr(360, 1, true, 0.05, 0.99))).1.abs() < 1e-4, "bottom = 0%");
    }

    #[test]
    fn same_level_emits_once() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.95, 0.10);
        let (side, l) = level(c.update(fr(320, 1, true, 0.95, 0.30)));
        assert_eq!(side, Side::Right);
        assert!((l - 0.72).abs() < 1e-4, "(0.70-0.05)/0.90 = 0.722 -> 0.72, got {l}");
        assert_eq!(c.update(fr(330, 1, true, 0.95, 0.301)).event, None);
    }

    #[test]
    fn triple_tap_top_left_fires_claude_slot() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        assert!(c.update(fr(350, 1, false, 0.05, 0.10)).swallow_click);
        assert_eq!(c.update(fr(500, 1, true, 0.05, 0.10)).event, None, "decided on release");
        let out = c.update(fr(550, 1, false, 0.05, 0.10));
        assert_eq!(out.event, Some(Event::Fire(Slot::CornerTriple)));
        assert!(!out.lock_cursor && out.swallow_click);
        c.tick(1000);
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn sloppy_second_tap_neither_jumps_level_nor_blocks_triple() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        assert_eq!(c.update(fr(320, 1, true, 0.06, 0.11)).event, None, "wobble within tap drift");
        c.update(fr(350, 1, false, 0.06, 0.11));
        c.update(fr(500, 1, true, 0.05, 0.10));
        assert_eq!(c.update(fr(550, 1, false, 0.05, 0.10)).event, Some(Event::Fire(Slot::CornerTriple)));
    }

    #[test]
    fn quick_retouch_to_slide_does_not_open_claude() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        c.update(fr(350, 1, false, 0.05, 0.10));
        c.update(fr(500, 1, true, 0.05, 0.10));
        let (side, _) = level(c.update(fr(530, 1, true, 0.05, 0.50)));
        assert_eq!(side, Side::Left);
        assert_eq!(c.update(fr(600, 1, false, 0.05, 0.50)).event, None);
        assert!(matches!(c.state, State::Armed { .. }));
    }

    #[test]
    fn corner_without_any_slider_does_not_swallow() {
        let mut cfg = with(Slot::Right, Action::Keys("win+d".into()));
        cfg.actions[Slot::Left.idx()] = Action::None;
        let mut c = EdgeController::new(cfg);
        // y = 0.15: inside the corner zone but below the top strip.
        assert!(!c.update(fr(100, 1, true, 0.95, 0.15)).swallow_click);
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn either_corner_arms_both_edges() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.95, 0.15); // top-right corner
        c.update(fr(350, 1, false, 0.95, 0.15));
        // Left edge -> brightness.
        let out = c.update(fr(600, 1, true, 0.04, 0.50));
        assert!(out.lock_cursor);
        let (side, l) = level(c.update(fr(620, 1, true, 0.04, 0.20)));
        assert_eq!(side, Side::Left);
        assert!((l - 0.83).abs() < 1e-4, "(0.80-0.05)/0.90 = 0.833 -> 0.83, got {l}");
        c.update(fr(700, 1, false, 0.04, 0.20));
        // Right edge -> volume, same arming.
        c.update(fr(900, 1, true, 0.96, 0.60));
        let (side, _) = level(c.update(fr(920, 1, true, 0.96, 0.90)));
        assert_eq!(side, Side::Right);
    }

    #[test]
    fn press_that_ends_a_state_is_not_lost() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.95, 0.15);
        c.update(fr(350, 1, false, 0.95, 0.15));
        // A press on the top strip (not an edge) starts a hold instead of being dropped.
        c.update(fr(600, 1, true, 0.50, 0.05));
        assert!(matches!(c.state, State::HoldPending { slot: Slot::TopMid, .. }));
    }

    #[test]
    fn custom_top_splits_move_the_hold_boundaries() {
        let mut cfg = Config::default();
        cfg.top_split_1 = 0.20;
        cfg.top_split_2 = 0.50;
        for (x, slot) in [(0.15, Slot::TopLeft), (0.25, Slot::TopMid), (0.49, Slot::TopMid), (0.55, Slot::TopRight)] {
            let mut c = EdgeController::new(cfg.clone());
            c.update(fr(100, 1, true, x, 0.05));
            assert!(matches!(c.state, State::HoldPending { slot: s, .. } if s == slot), "x={x}");
        }
    }

    #[test]
    fn playback_actions_fire_from_holds() {
        let mut c = EdgeController::new(Config::default()); // top_right_hold = skip_next
        c.update(fr(100, 1, true, 0.80, 0.05));
        assert_eq!(c.tick(2150).event, Some(Event::Fire(Slot::TopRight)));
        assert_eq!(*c.config.action(Slot::TopRight), Action::SkipNext);
    }

    #[test]
    fn hold_time_is_per_zone() {
        let mut cfg = Config::default();
        cfg.hold_ms = [2000, 500, 4000];
        let mut c = EdgeController::new(cfg);
        c.update(fr(100, 1, true, 0.5, 0.05));
        assert_eq!(c.tick(550).event, None);
        assert_eq!(c.tick(650).event, Some(Event::Fire(Slot::TopMid)));
    }

    #[test]
    fn hold_tolerates_small_finger_roll_and_silence() {
        let mut c = EdgeController::new(Config::default());
        c.update(fr(100, 1, true, 0.50, 0.05));
        c.update(fr(600, 1, true, 0.54, 0.08)); // ~5% roll: still a hold
        // The pad goes quiet for a still finger; the hold must still complete.
        assert_eq!(c.tick(2150).event, Some(Event::Fire(Slot::TopMid)));
    }

    #[test]
    fn slow_third_touch_resumes_slider_not_triple() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        c.update(fr(350, 1, false, 0.05, 0.10));
        let out = c.update(fr(1200, 1, true, 0.05, 0.10));
        assert_eq!(out.event, None);
        assert!(out.lock_cursor, "late re-touch resumes the slider");
    }

    #[test]
    fn triple_tap_works_without_left_slider() {
        let mut c = EdgeController::new(with(Slot::Left, Action::None));
        let out = double_tap(&mut c, 0.05, 0.10);
        assert!(!out.lock_cursor, "no slider = no cursor lock");
        c.update(fr(350, 1, false, 0.05, 0.10));
        c.update(fr(500, 1, true, 0.05, 0.10));
        assert_eq!(c.update(fr(550, 1, false, 0.05, 0.10)).event, Some(Event::Fire(Slot::CornerTriple)));
    }

    #[test]
    fn hold_each_top_third_fires_after_2s() {
        for (x, slot) in [(0.2, Slot::TopLeft), (0.5, Slot::TopMid), (0.8, Slot::TopRight)] {
            let mut c = EdgeController::new(Config::default());
            assert!(!c.update(fr(100, 1, true, x, 0.05)).swallow_click, "holding must not eat clicks");
            for t in [1000, 1500] {
                assert_eq!(c.update(fr(t, 1, true, x + 0.01, 0.05)).event, None);
            }
            assert_eq!(c.tick(2000), ControllerOutput::default(), "1.9 s: not yet");
            let out = c.tick(2150);
            assert_eq!(out.event, Some(Event::Fire(slot)), "x={x}");
            assert!(out.swallow_click);
        }
    }

    #[test]
    fn hold_cancelled_by_moving_or_lifting() {
        let mut c = EdgeController::new(Config::default());
        c.update(fr(100, 1, true, 0.5, 0.05));
        c.update(fr(500, 1, true, 0.6, 0.05));
        assert_eq!(c.state, State::Idle, "moved");
        c.update(fr(600, 1, false, 0.6, 0.05));
        c.update(fr(700, 1, true, 0.5, 0.05));
        c.update(fr(900, 1, false, 0.5, 0.05));
        assert_eq!(c.tick(4000).event, None, "lifted");
    }

    #[test]
    fn unused_zones_do_not_swallow_or_hold() {
        let mut cfg = Config::default();
        cfg.actions = [Action::None, Action::None, Action::None, Action::None, Action::None, Action::None];
        let mut c = EdgeController::new(cfg);
        assert!(!c.update(fr(100, 1, true, 0.05, 0.10)).swallow_click);
        assert_eq!(c.state, State::Idle);
        c.update(fr(150, 1, false, 0.05, 0.10));
        c.update(fr(200, 1, true, 0.50, 0.05));
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn multi_finger_aborts() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        assert_eq!(c.update(fr(350, 2, true, 0.05, 0.20)), ControllerOutput::default());
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn finger_left_after_two_finger_gesture_is_not_a_tap() {
        let mut c = EdgeController::new(Config::default());
        c.update(fr(100, 2, true, 0.05, 0.10));
        c.update(fr(120, 1, true, 0.05, 0.10));
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn leaving_corridor_disarms() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        assert!(c.update(fr(350, 1, true, 0.085, 0.30)).lock_cursor);
        assert_eq!(c.update(fr(400, 1, true, 0.15, 0.30)), ControllerOutput::default());
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn lift_frame_never_emits() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        c.update(fr(350, 1, true, 0.05, 0.30));
        let out = c.update(fr(400, 1, false, 0.05, 0.90));
        assert_eq!(out.event, None);
        assert!(!out.lock_cursor);
    }

    #[test]
    fn auto_off_after_timeout() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        c.update(fr(320, 1, true, 0.05, 0.40));
        c.update(fr(400, 1, false, 0.05, 0.40));
        let out = c.update(fr(2000, 1, true, 0.05, 0.30));
        assert!(out.lock_cursor);
        assert_eq!(out.event, None, "re-touch must not jump before moving");
        c.update(fr(2100, 1, false, 0.05, 0.30));
        c.tick(4500);
        assert!(matches!(c.state, State::Armed { .. }));
        assert_eq!(c.tick(4700), ControllerOutput::default());
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn retouch_after_timeout_without_tick_disarms() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        c.update(fr(400, 1, false, 0.05, 0.10));
        assert!(!c.update(fr(5000, 1, true, 0.05, 0.50)).lock_cursor);
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn watchdog_releases_cursor() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.05, 0.10);
        assert!(c.update(fr(350, 1, true, 0.05, 0.30)).lock_cursor);
        assert!(!c.tick(951).lock_cursor);
        c.tick(4000);
        assert_eq!(c.state, State::Idle);
    }

    #[test]
    fn sloppy_first_tap_rejected() {
        let mut c = EdgeController::new(Config::default());
        c.update(fr(100, 1, true, 0.05, 0.10));
        assert!(!c.update(fr(400, 1, true, 0.05, 0.10)).swallow_click, "too long");
        assert_eq!(c.state, State::Idle);

        c.reset();
        c.update(fr(100, 1, true, 0.05, 0.10));
        c.update(fr(150, 1, true, 0.12, 0.18));
        assert_eq!(c.state, State::Idle, "too much drift");
    }

    #[test]
    fn tap_click_grace_after_armed_lift() {
        let mut c = EdgeController::new(Config::default());
        double_tap(&mut c, 0.95, 0.10);
        assert!(c.update(fr(350, 1, false, 0.95, 0.10)).swallow_click);
        assert!(!c.tick(800).swallow_click);
    }

    #[test]
    fn config_roundtrip_and_actions() {
        let mut cfg = Config::default();
        cfg.enabled = false;
        cfg.actions[Slot::TopMid.idx()] = Action::Keys("ctrl+alt+t".into());
        cfg.actions[Slot::Right.idx()] = Action::None;
        cfg.armed_timeout_ms = 2000;
        let mut back = Config::default();
        back.parse_lines(&cfg.to_toml());
        assert_eq!(back, cfg);

        assert_eq!(Action::parse("\"Brightness\""), Action::Brightness);
        assert_eq!(Action::parse("CLAUDE"), Action::Claude);
        assert_eq!(Action::parse("keys: win+d"), Action::Keys("win+d".into()));
        assert_eq!(Action::parse("garbage"), Action::None);
    }
}
