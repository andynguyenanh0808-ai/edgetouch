use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::IO::DeviceIoControl;

/// Absolute targets, 0.0..=1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HardwareCmd {
    SetBrightness(f32),
    SetVolume(f32),
}

#[repr(C)]
struct DisplayBrightness {
    policy: u8,
    ac: u8,
    dc: u8,
}

pub struct HardwareWorker {
    sender: Sender<HardwareCmd>,
}

impl HardwareWorker {
    pub fn spawn() -> (Self, thread::JoinHandle<()>) {
        let (tx, rx) = channel::<HardwareCmd>();
        let handle = thread::spawn(move || worker_loop(rx));
        (Self { sender: tx }, handle)
    }

    pub fn send(&self, cmd: HardwareCmd) {
        let _ = self.sender.send(cmd);
    }
}

fn worker_loop(rx: Receiver<HardwareCmd>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    {
        // Scoped so COM objects are released before CoUninitialize.
        let mut audio = AudioController::new();
        while let Ok(first) = rx.recv() {
            // Coalesce bursts: only the newest target per device matters (brightness IOCTL is slow).
            let (mut bright, mut vol) = (None, None);
            for cmd in std::iter::once(first).chain(rx.try_iter()) {
                match cmd {
                    HardwareCmd::SetBrightness(l) => bright = Some(l),
                    HardwareCmd::SetVolume(l) => vol = Some(l),
                }
            }
            if let Some(l) = vol {
                audio.set_volume(l);
            }
            if let Some(l) = bright {
                set_brightness(l);
            }
        }
    }
    unsafe {
        CoUninitialize();
    }
}

struct AudioController {
    enumerator: Option<IMMDeviceEnumerator>,
}

impl AudioController {
    fn new() -> Self {
        let enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        Self { enumerator }
    }

    /// Re-resolved every call so a default-device switch (headphones/HDMI) is followed.
    fn endpoint(&mut self) -> Option<IAudioEndpointVolume> {
        if self.enumerator.is_none() {
            *self = Self::new();
        }
        unsafe {
            let dev = self.enumerator.as_ref()?.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
        }
    }

    fn set_volume(&mut self, level: f32) {
        let Some(endpoint) = self.endpoint() else {
            self.enumerator = None; // retry creating it next time
            return;
        };
        let level = level.clamp(0.0, 1.0);
        unsafe {
            let _res = endpoint.SetMasterVolumeLevelScalar(level, std::ptr::null());
            #[cfg(debug_assertions)]
            println!("  volume -> {:.0}% : {:?}", level * 100.0, _res);
            if level > 0.0 && endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false) {
                let _ = endpoint.SetMute(false, std::ptr::null());
            }
        }
    }
}

fn set_brightness(level: f32) {
    let percent = (level.clamp(0.0, 1.0) * 100.0).round() as u8;
    unsafe {
        let h_lcd = CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        );
        match h_lcd {
            Ok(handle) if !handle.is_invalid() => {
                // policy 3 = DISPLAYPOLICY_BOTH: set the AC and DC levels together.
                let target = DisplayBrightness { policy: 3, ac: percent, dc: percent };
                let mut bytes_returned = 0u32;
                let _res = DeviceIoControl(
                    handle,
                    0x0023049C, // IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS
                    Some(&target as *const _ as *const _),
                    std::mem::size_of::<DisplayBrightness>() as u32,
                    None,
                    0,
                    Some(&mut bytes_returned),
                    None,
                );
                #[cfg(debug_assertions)]
                println!("  brightness -> {percent}% : {:?}", _res);
                let _ = CloseHandle(handle);
            }
            _other => {
                #[cfg(debug_assertions)]
                println!("  brightness: cannot open \\\\.\\LCD: {:?}", _other.err());
            }
        }
    }
}
