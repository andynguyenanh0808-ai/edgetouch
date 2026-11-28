#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_keys;
mod hardware;
mod hid_touchpad;
mod keys;
mod mouse_hook;
mod osd;
mod panel;
mod state_machine;
mod tray;
mod zones;

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;

use hardware::{HardwareCmd, HardwareWorker};
use hid_touchpad::{now_ms, HidTouchpadParser};
use mouse_hook::{LOCK_CURSOR, SWALLOW_CORNER_CLICK};
use state_machine::{Action, Config, ControllerOutput, EdgeController, Event, State};
use tray::*;

const TIMER_ID: usize = 1;
const TICK_MS: u32 = 20;

struct App {
    parser: HidTouchpadParser,
    controller: EdgeController,
    worker: HardwareWorker,
    tray: Option<TrayIcon>,
    timer_on: bool,
    config_path: std::path::PathBuf,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn config_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("config.toml")))
        .unwrap_or_else(|| "config.toml".into())
}

/// Deferred UI work: runs after the APP borrow is released (OSD/keys/windows may re-enter wnd_proc).
enum Effect {
    Osd(String, Option<f32>),
    Keys(String),
    Claude,
    /// Playback action resolved against the foreground app (with a snapshot of the table).
    App(Action, Vec<app_keys::AppKeys>),
}

/// Posted to the main window with LPARAM = Box<String>: OSD text from a worker thread.
const WM_OSD_TEXT: u32 = WM_APP + 3;
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

impl App {
    fn enabled(&self) -> bool {
        self.controller.config.enabled
    }

    fn apply(&mut self, hwnd: HWND, out: ControllerOutput, effects: &mut Vec<Effect>) {
        LOCK_CURSOR.store(out.lock_cursor, Ordering::Release);
        SWALLOW_CORNER_CLICK.store(out.swallow_click, Ordering::Release);
        if let Some(ev) = out.event {
            self.handle_event(ev, effects);
        }
        // Tick timer runs only while the FSM is non-idle, so idle CPU stays at 0.
        let want = self.controller.state != State::Idle;
        if want != self.timer_on {
            unsafe {
                if want {
                    SetTimer(hwnd, TIMER_ID, TICK_MS, None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_ID);
                }
            }
            self.timer_on = want;
        }
    }

    fn handle_event(&mut self, ev: Event, effects: &mut Vec<Effect>) {
        let slot = match ev {
            Event::Level { side, .. } => side.slot(),
            Event::Fire(slot) => slot,
        };
        match (ev, self.controller.config.action(slot)) {
            (Event::Level { level, .. }, Action::Brightness) => {
                self.worker.send(HardwareCmd::SetBrightness(level));
                effects.push(Effect::Osd("BRIGHTNESS".into(), Some(level)));
            }
            (Event::Level { level, .. }, Action::Volume) => {
                self.worker.send(HardwareCmd::SetVolume(level));
                effects.push(Effect::Osd("VOLUME".into(), Some(level)));
            }
            (Event::Fire(_), Action::Claude) => {
                effects.push(Effect::Claude);
                effects.push(Effect::Osd("CLAUDE".into(), None));
            }
            (Event::Fire(_), Action::Keys(k)) => {
                effects.push(Effect::Keys(k.clone()));
                effects.push(Effect::Osd(k.to_ascii_uppercase(), None));
            }
            (Event::Fire(_), a) if a.app_column().is_some() => {
                effects.push(Effect::App(a.clone(), self.controller.config.app_keys.clone()));
            }
            _ => {}
        }
    }

    /// Replaces the running config (and writes it to disk when `save`).
    fn set_config(&mut self, hwnd: HWND, cfg: Config, save: bool, effects: &mut Vec<Effect>) {
        if save {
            if let Err(e) = cfg.save(&self.config_path) {
                effects.push(Effect::Osd(format!("SAVE FAILED: {e}"), None));
            }
        }
        let tip = if cfg.enabled { "EdgeTouch" } else { "EdgeTouch (off)" };
        if let Some(t) = self.tray.as_mut() {
            t.update_tip(tip);
        }
        self.controller = EdgeController::new(cfg);
        self.apply(hwnd, ControllerOutput::default(), effects);
    }
}

fn run_effects(effects: Vec<Effect>) {
    for e in effects {
        match e {
            Effect::Osd(label, level) => osd::show(&label, level),
            Effect::Keys(k) => match keys::parse_combo(&k) {
                Some(v) => keys::send_combo(&v),
                None => osd::show("UNKNOWN KEYS", None),
            },
            Effect::Claude => {
                // Off the UI thread: this thread also services the low-level mouse hook, and
                // enumerating windows or cold-starting Claude must not stall the cursor.
                std::thread::spawn(|| unsafe {
                    use windows::Win32::System::Com::*;
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // for ShellExecuteW
                    keys::activate_claude();
                    CoUninitialize();
                });
            }
            Effect::App(action, table) => {
                // Off the UI/hook thread: reads the foreground process and sends repeated keys.
                std::thread::spawn(move || {
                    let (exe, title) = keys::foreground_app();
                    let Some(plan) = app_keys::plan(&action, &exe, &title, &table) else { return };
                    let label = Box::into_raw(Box::new(plan.label.clone()));
                    let main = HWND(MAIN_HWND.load(Ordering::Acquire) as _);
                    if unsafe { PostMessageW(main, WM_OSD_TEXT, WPARAM(0), LPARAM(label as isize)) }.is_err() {
                        drop(unsafe { Box::from_raw(label) });
                    }
                    if let Some(combo) = plan.combo.as_deref().and_then(keys::parse_combo) {
                        for i in 0..plan.times {
                            if i > 0 {
                                std::thread::sleep(std::time::Duration::from_millis(30));
                            }
                            keys::send_combo(&combo);
                        }
                    }
                });
            }
        }
    }
}

/// Runs `f` on the app state, then performs the UI effects it queued.
fn with_app(f: impl FnOnce(&mut App, &mut Vec<Effect>)) {
    let mut effects = Vec::new();
    APP.with_borrow_mut(|a| {
        if let Some(a) = a {
            f(a, &mut effects);
        }
    });
    run_effects(effects);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg != 0 && msg == TASKBAR_CREATED.get() {
        // Explorer restarted: re-add the tray icon.
        with_app(|a, _| {
            a.tray = None;
            a.tray = TrayIcon::new(hwnd).ok();
        });
        return LRESULT(0);
    }
    match msg {
        WM_INPUT => {
            with_app(|a, fx| {
                let Some(frame) = a.parser.parse_raw_input(lparam) else { return };
                // Live finger dot on the ZONES page (works even while gestures are off).
                panel::set_finger(frame.tip_down.then_some((frame.x, frame.y)));
                if !a.enabled() {
                    return;
                }
                let before = a.controller.state;
                let out = a.controller.update(frame);
                // Debug log: only state transitions and events, not every frame.
                #[cfg(debug_assertions)]
                if std::mem::discriminant(&before) != std::mem::discriminant(&a.controller.state)
                    || out.event.is_some()
                {
                    println!(
                        "[x={:.3} y={:.3} tip={} conf={} n={}] {:?} -> {:?} ev={:?}",
                        frame.x, frame.y, frame.tip_down, frame.confidence,
                        frame.contact_count, before, a.controller.state, out.event
                    );
                }
                #[cfg(not(debug_assertions))]
                let _ = before;
                a.apply(hwnd, out, fx);
            });
            // DefWindowProc must still run for WM_INPUT so the system frees the input.
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            with_app(|a, fx| {
                let out = a.controller.tick(now_ms());
                #[cfg(debug_assertions)]
                if let Some(ev) = out.event {
                    println!("[tick] {ev:?}");
                }
                a.apply(hwnd, out, fx);
            });
            LRESULT(0)
        }
        WM_TRAYICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                open_panel(hwnd);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                // Read state first: the menu runs a modal loop that re-enters wnd_proc.
                let enabled = APP.with_borrow(|a| a.as_ref().map(|a| a.enabled()).unwrap_or(true));
                show_tray_menu(hwnd, !enabled);
            }
            LRESULT(0)
        }
        WM_OSD_TEXT => {
            let label = *Box::from_raw(lparam.0 as *mut String);
            osd::show(&label, None);
            LRESULT(0)
        }
        panel::WM_PANEL_SAVE => {
            let cfg = *Box::from_raw(lparam.0 as *mut Config);
            with_app(|a, fx| a.set_config(hwnd, cfg, true, fx));
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                IDM_SETTINGS => open_panel(hwnd),
                IDM_TOGGLE_PAUSE => {
                    let mut enabled = true;
                    with_app(|a, fx| {
                        let mut cfg = a.controller.config.clone();
                        cfg.enabled = !cfg.enabled;
                        enabled = cfg.enabled;
                        a.set_config(hwnd, cfg, true, fx);
                    });
                    panel::set_enabled(enabled);
                }
                IDM_RELOAD_CONFIG => with_app(|a, fx| {
                    let cfg = Config::load_from_file_or_default(&a.config_path);
                    a.set_config(hwnd, cfg, false, fx);
                }),
                IDM_EXIT => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn open_panel(hwnd: HWND) {
    let state = APP.with_borrow(|a| a.as_ref().map(|a| (a.controller.config.clone(), a.parser.aspect(), a.parser.info())));
    if let Some((cfg, aspect, info)) = state {
        // A typical 3:2 pad until the touchpad has sent its first report.
        panel::open(hwnd, &cfg, aspect.unwrap_or(1.5), info);
    }
}

fn main() {
    unsafe {
        // Single instance. Handle is intentionally kept open for the process lifetime.
        // `edgetouch --info`: print this laptop's touchpad(s) to the calling terminal and exit.
        if std::env::args().any(|a| a == "--info") {
            use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
            let pads = HidTouchpadParser::list_touchpads();
            let report = if pads.is_empty() {
                "No Windows Precision Touchpad found. EdgeTouch needs one: Settings > Bluetooth & devices > Touchpad says \"Your PC has a precision touchpad\".".to_string()
            } else {
                pads.join("\n")
            };
            // Release builds have no console of their own: use the calling terminal's, or a dialog.
            if cfg!(debug_assertions) || AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
                println!("{report}");
            } else {
                MessageBoxW(None, &windows::core::HSTRING::from(report), w!("EdgeTouch touchpad info"), MB_OK);
            }
            return;
        }

        let _mutex = CreateMutexW(None, true, w!("Global\\EdgeTouchMutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        // Crisp OSD/panel on scaled displays; px() converts layout units.
        let _ = SetProcessDPIAware();

        let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
        let class = w!("EdgeTouchWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));

        // Hidden top-level tool window (never shown). Not HWND_MESSAGE: message-only
        // windows cannot take foreground, which breaks tray popup-menu dismissal.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            PCWSTR::null(),
            WS_POPUP,
            0, 0, 0, 0,
            None,
            None,
            hinst,
            None,
        )
        .expect("CreateWindowExW");
        MAIN_HWND.store(hwnd.0 as isize, Ordering::Release);

        let path = config_path();
        let (worker, _worker_thread) = HardwareWorker::spawn();
        APP.set(Some(App {
            parser: HidTouchpadParser::new(),
            controller: EdgeController::new(Config::load_from_file_or_default(&path)),
            worker,
            tray: TrayIcon::new(hwnd).ok(),
            timer_on: false,
            config_path: path,
        }));

        if let Err(e) = HidTouchpadParser::register_raw_input(hwnd) {
            eprintln!("RegisterRawInputDevices failed: {e}");
            return;
        }
        let _hook = match mouse_hook::install_hook() {
            Ok(h) => h,
            Err(e) => {
                eprintln!("SetWindowsHookExW failed: {e}");
                return;
            }
        };

        if HidTouchpadParser::list_touchpads().is_empty() {
            osd::show("NO PRECISION TOUCHPAD FOUND", None);
        }
        if std::env::args().any(|a| a == "--settings") {
            open_panel(hwnd);
        }
        #[cfg(debug_assertions)]
        if std::env::args().any(|a| a == "--demo-osd") {
            osd::show("BRIGHTNESS", Some(0.64));
        }
        // Debug only: run a playback action against the current foreground app.
        #[cfg(debug_assertions)]
        if let Some(name) = std::env::args().skip_while(|a| a != "--demo-action").nth(1) {
            let table = APP.with_borrow(|a| a.as_ref().map(|a| a.controller.config.app_keys.clone())).unwrap_or_default();
            run_effects(vec![Effect::App(Action::parse(&name), table)]);
        }
        // Debug only: a fake finger for screenshots of the ZONES page.
        #[cfg(debug_assertions)]
        if std::env::args().any(|a| a == "--demo-finger") {
            panel::set_finger(Some((0.52, 0.05)));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Tab between the panel's edit boxes.
            if let Some(p) = panel::is_open() {
                if IsDialogMessageW(p, &msg).as_bool() {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Drop tray (NIM_DELETE) before the hook guard unhooks and clears flags.
        APP.set(None);
    }
}
