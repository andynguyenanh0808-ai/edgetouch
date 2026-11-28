use std::collections::HashMap;
use std::mem::size_of;
use std::sync::OnceLock;
use std::time::Instant;

/// Monotonic ms clock shared by HID frames and FSM ticks (wall clock can jump).
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;

#[cfg(test)]
mod tests {
    use super::logical_bounds;

    #[test]
    fn unsigned_logical_max_is_reinterpreted() {
        assert_eq!(logical_bounds(0, 4762, 16), (0, 4762));
        assert_eq!(logical_bounds(0, -1, 16), (0, 0xFFFF), "0xFFFF declared in 16 bits");
        assert_eq!(logical_bounds(-100, 100, 16), (-100, 100), "real signed range untouched");
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchFrame {
    pub timestamp_ms: u64,
    pub contact_count: u8,
    pub tip_down: bool,
    pub confidence: bool,
    pub x: f32, // 0.0 (left) ..= 1.0 (right)
    pub y: f32, // 0.0 (top)  ..= 1.0 (bottom)
}

#[derive(Debug, Clone)]
pub struct ContactLinkInfo {
    pub link_collection: u16,
    pub x_min: i32,
    pub x_max: i32,
    pub y_min: i32,
    pub y_max: i32,
}

#[allow(dead_code)]
pub struct CachedDevice {
    _preparsed_data: Box<[u8]>,
    pub phidp: PHIDP_PREPARSED_DATA,
    pub contact_count_present: bool,
    pub contact_count_collection: u16,
    pub contacts: Vec<ContactLinkInfo>,
    /// Pads without a Confidence usage (common on Synaptics/ELAN) never flag palms; treat
    /// every contact as a finger instead of as a palm.
    pub has_confidence: bool,
    pub default_x_min: i32,
    pub default_x_max: i32,
    pub default_y_min: i32,
    pub default_y_max: i32,
}

impl CachedDevice {
    pub fn describe(&self) -> String {
        format!(
            "{} x {} units, {} contact slots, contact count {}, confidence {}",
            self.default_x_max - self.default_x_min,
            self.default_y_max - self.default_y_min,
            self.contacts.len(),
            if self.contact_count_present { "yes" } else { "no" },
            if self.has_confidence { "yes" } else { "no (every touch treated as a finger)" },
        )
    }
}

/// HID logical ranges are signed; a descriptor that declares an unsigned maximum with the top
/// bit set (e.g. 0xFFFF in 16 bits) comes back negative. Reinterpret those as unsigned.
fn logical_bounds(min: i32, max: i32, bits: u16) -> (i32, i32) {
    if max >= min || !(1..=31).contains(&bits) {
        return (min, max);
    }
    let mask = (1u32 << bits) - 1;
    ((min as u32 & mask) as i32, (max as u32 & mask) as i32)
}

/// Tip Switch of one contact collection, as a button or (some pads) as a value.
unsafe fn tip_down_in(pp: PHIDP_PREPARSED_DATA, link: u16, scratch: &mut [u8], report: &[u8]) -> bool {
    let mut len = 16u32;
    let mut usages = [0u16; 16];
    if HidP_GetUsages(HidP_Input, 0x0D, link, usages.as_mut_ptr(), &mut len, pp, scratch).is_ok()
        && usages[..len as usize].contains(&0x42)
    {
        return true;
    }
    let mut val = 0u32;
    HidP_GetUsageValue(HidP_Input, 0x0D, link, 0x42, &mut val, pp, report).is_ok() && val != 0
}

#[repr(C, align(8))]
struct AlignedBuffer<const N: usize>([u8; N]);

pub struct HidTouchpadParser {
    device_cache: HashMap<usize, CachedDevice>,
    report_scratch: [u8; 1024],
    pub last_known_x: f32,
    pub last_known_y: f32,
}

impl HidTouchpadParser {
    pub fn new() -> Self {
        Self {
            device_cache: HashMap::new(),
            report_scratch: [0u8; 1024],
            last_known_x: 0.5,
            last_known_y: 0.5,
        }
    }

    /// Width / height of the first touchpad seen, in its logical units.
    pub fn aspect(&self) -> Option<f32> {
        let d = self.device_cache.values().next()?;
        let (w, h) = (d.default_x_max - d.default_x_min, d.default_y_max - d.default_y_min);
        (w > 0 && h > 0).then(|| w as f32 / h as f32)
    }

    /// One-line summary of the first touchpad seen (for the panel).
    pub fn info(&self) -> Option<String> {
        self.device_cache.values().next().map(CachedDevice::describe)
    }

    /// Every precision touchpad on this machine, described (for `--info`).
    pub fn list_touchpads() -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut n = 0u32;
            let sz = size_of::<RAWINPUTDEVICELIST>() as u32;
            GetRawInputDeviceList(None, &mut n, sz);
            let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
            let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, sz);
            if got == u32::MAX {
                return out;
            }
            for d in &list[..got as usize] {
                if d.dwType != RIM_TYPEHID {
                    continue;
                }
                let mut info = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
                let mut isz = info.cbSize;
                if GetRawInputDeviceInfoW(d.hDevice, RIDI_DEVICEINFO, Some(&mut info as *mut _ as *mut _), &mut isz) == u32::MAX {
                    continue;
                }
                let hid = info.Anonymous.hid;
                if hid.usUsagePage != 0x0D || hid.usUsage != 0x05 {
                    continue;
                }
                let mut name = [0u16; 512];
                let mut nsz = name.len() as u32;
                let len = GetRawInputDeviceInfoW(d.hDevice, RIDI_DEVICENAME, Some(name.as_mut_ptr() as *mut _), &mut nsz);
                let name = if len == u32::MAX { String::new() } else { String::from_utf16_lossy(&name[..len as usize]) };
                let caps = Self::query_device_caps(d.hDevice).map(|c| c.describe()).unwrap_or("caps unreadable".into());
                out.push(format!(
                    "Precision touchpad VID {:04X} PID {:04X}: {caps}\n  {}",
                    hid.dwVendorId, hid.dwProductId, name.trim_end_matches('\0')
                ));
            }
        }
        out
    }

    pub fn register_raw_input(hwnd: HWND) -> windows::core::Result<()> {
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x0D, // Digitizer
            usUsage: 0x05,     // Touch Pad (Precision Touchpad)
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        unsafe {
            RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32)
        }
    }

    pub fn parse_raw_input(&mut self, lparam: LPARAM) -> Option<TouchFrame> {
        unsafe {
            let hrawinput = HRAWINPUT(lparam.0 as _);
            let mut size = 0u32;
            let _ = GetRawInputData(
                hrawinput,
                RID_INPUT,
                None,
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            );

            if size == 0 {
                return None;
            }

            // 8-byte aligned buffer for RAWINPUT; batched reports may exceed the stack buffer,
            // and dropping them could lose a lift frame, so fall back to the heap.
            let mut buffer = AlignedBuffer::<1024>([0u8; 1024]);
            let mut heap: Vec<u64> = Vec::new();
            let buffer_ptr = if (size as usize) <= buffer.0.len() {
                buffer.0.as_mut_ptr()
            } else {
                heap.resize((size as usize).div_ceil(8), 0);
                heap.as_mut_ptr() as *mut u8
            };

            let read = GetRawInputData(
                hrawinput,
                RID_INPUT,
                Some(buffer_ptr as *mut _),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            );

            if read == u32::MAX {
                return None;
            }

            let read_bytes = read as usize;
            let min_header_size = size_of::<RAWINPUTHEADER>() + 8; // header + dwSizeHid + dwCount
            if read_bytes < min_header_size {
                return None;
            }

            let raw = &*(buffer_ptr as *const RAWINPUT);
            if raw.header.dwType != RIM_TYPEHID.0 {
                return None;
            }

            let dev_handle = raw.header.hDevice;
            let raw_data_ptr = raw.data.hid.bRawData.as_ptr();
            let size_hid = raw.data.hid.dwSizeHid as usize;
            let count = raw.data.hid.dwCount as usize;

            if size_hid == 0 || count == 0 {
                return None;
            }

            let total_hid_bytes = match size_hid.checked_mul(count) {
                Some(b) => b,
                None => return None,
            };

            let raw_data_offset = (raw_data_ptr as usize).saturating_sub(buffer_ptr as usize);
            if raw_data_offset.checked_add(total_hid_bytes).map_or(true, |end| end > read_bytes) {
                return None;
            }

            let key = dev_handle.0 as usize;
            if !self.device_cache.contains_key(&key) {
                if let Some(cached) = Self::query_device_caps(dev_handle) {
                    self.device_cache.insert(key, cached);
                } else {
                    return None;
                }
            }

            let device = self.device_cache.get(&key)?;
            let mut latest_frame = None;

            for i in 0..count {
                let report_offset = i * size_hid;
                let report_slice = std::slice::from_raw_parts(raw_data_ptr.add(report_offset), size_hid);

                if let Some(frame) = Self::extract_frame(
                    device,
                    report_slice,
                    &mut self.report_scratch,
                    &mut self.last_known_x,
                    &mut self.last_known_y,
                ) {
                    latest_frame = Some(frame);
                }
            }

            latest_frame
        }
    }

    unsafe fn extract_frame(
        device: &CachedDevice,
        report: &[u8],
        scratch: &mut [u8; 1024],
        last_known_x: &mut f32,
        last_known_y: &mut f32,
    ) -> Option<TouchFrame> {
        let timestamp_ms = now_ms();

        let pp = device.phidp;
        let mut report_recognized = false;

        // 1. Read Contact Count from LinkCollection = 0 (Root)
        let mut reported_contact_count: Option<u8> = None;
        if device.contact_count_present {
            let mut val = 0u32;
            let status = HidP_GetUsageValue(
                HidP_Input,
                0x0D, // Digitizer
                device.contact_count_collection,
                0x54, // Contact count
                &mut val,
                pp,
                report,
            );
            if status.is_ok() {
                reported_contact_count = Some(val as u8);
                report_recognized = true;
            }
        }

        // Copy report to scratch buffer for mutable HidP_GetUsages call
        let copy_len = report.len().min(scratch.len());
        scratch[..copy_len].copy_from_slice(&report[..copy_len]);
        let scratch_slice = &mut scratch[..copy_len];

        // 2. Scan active contacts (starting from LinkCollection 1..=N)
        let mut active_contacts_count: u8 = 0;
        let mut first_active_pos: Option<(f32, f32, bool)> = None;
        let mut fallback_pos: Option<(f32, f32)> = None;

        // Hybrid-mode pads send one report per finger: the first carries the total count and
        // the rest carry 0. A count-0 report with a finger down is such a continuation; the
        // first report already gave us the first finger and the total, so skip it rather than
        // read it as "all fingers up".
        if reported_contact_count == Some(0)
            && device.contacts.iter().any(|c| tip_down_in(pp, c.link_collection, scratch_slice, report))
        {
            return None;
        }

        // Only the first `Contact Count` slots are valid; the rest may hold stale data.
        let valid = reported_contact_count
            .map(|c| c as usize)
            .unwrap_or(device.contacts.len())
            .min(device.contacts.len());
        for contact in device.contacts.iter().take(valid) {
            let link = contact.link_collection;

            // Check Tip Switch (Usage 0x42) and Confidence (Usage 0x47)
            let mut usage_len = 16u32;
            let mut usages = [0u16; 16];
            let status = HidP_GetUsages(
                HidP_Input,
                0x0D, // Digitizer
                link,
                usages.as_mut_ptr(),
                &mut usage_len,
                pp,
                scratch_slice,
            );

            let mut tip_down = false;
            let mut confidence = false;
            if status.is_ok() {
                report_recognized = true;
                for u in &usages[..usage_len as usize] {
                    if *u == 0x42 {
                        tip_down = true;
                    }
                    if *u == 0x47 {
                        confidence = true;
                    }
                }
            }

            // Fallback for devices reporting Tip Switch / Confidence in ValueCaps instead of ButtonCaps
            if !tip_down {
                let mut val = 0u32;
                if HidP_GetUsageValue(HidP_Input, 0x0D, link, 0x42, &mut val, pp, report).is_ok() {
                    report_recognized = true;
                    tip_down = val != 0;
                }
            }
            if !confidence {
                let mut val = 0u32;
                if HidP_GetUsageValue(HidP_Input, 0x0D, link, 0x47, &mut val, pp, report).is_ok() {
                    report_recognized = true;
                    confidence = val != 0;
                }
            }
            if !device.has_confidence {
                confidence = true;
            }

            let mut x_val = 0u32;
            let mut y_val = 0u32;
            let x_res = HidP_GetUsageValue(HidP_Input, 0x01, link, 0x30, &mut x_val, pp, report);
            let y_res = HidP_GetUsageValue(HidP_Input, 0x01, link, 0x31, &mut y_val, pp, report);

            if x_res.is_ok() && y_res.is_ok() {
                let x_range = (contact.x_max - contact.x_min).max(1) as f32;
                let y_range = (contact.y_max - contact.y_min).max(1) as f32;

                let norm_x = ((x_val as i32 - contact.x_min) as f32 / x_range).clamp(0.0, 1.0);
                let norm_y = ((y_val as i32 - contact.y_min) as f32 / y_range).clamp(0.0, 1.0);

                if tip_down {
                    active_contacts_count += 1;
                    if first_active_pos.is_none() {
                        first_active_pos = Some((norm_x, norm_y, confidence));
                    }
                } else if fallback_pos.is_none() && (norm_x > 0.0 || norm_y > 0.0) {
                    fallback_pos = Some((norm_x, norm_y));
                }
            } else if tip_down {
                active_contacts_count += 1;
            }
        }

        // If not a single HID call recognized this report, it belongs to an incompatible Report ID
        if !report_recognized {
            return None;
        }

        let final_contact_count = reported_contact_count.unwrap_or(active_contacts_count);

        if let Some((x, y, conf)) = first_active_pos {
            *last_known_x = x;
            *last_known_y = y;
            Some(TouchFrame {
                timestamp_ms,
                contact_count: final_contact_count,
                tip_down: true,
                confidence: conf,
                x,
                y,
            })
        } else {
            let (x, y) = if let Some((fb_x, fb_y)) = fallback_pos {
                *last_known_x = fb_x;
                *last_known_y = fb_y;
                (fb_x, fb_y)
            } else {
                (*last_known_x, *last_known_y)
            };

            Some(TouchFrame {
                timestamp_ms,
                contact_count: final_contact_count,
                tip_down: false,
                confidence: true,
                x,
                y,
            })
        }
    }

    pub fn query_device_caps(dev_handle: HANDLE) -> Option<CachedDevice> {
        unsafe {
            let mut pp_size = 0u32;
            let _ = GetRawInputDeviceInfoW(
                dev_handle,
                RIDI_PREPARSEDDATA,
                None,
                &mut pp_size,
            );

            if pp_size == 0 {
                return None;
            }

            let mut pp_vec = vec![0u8; pp_size as usize];
            let r = GetRawInputDeviceInfoW(
                dev_handle,
                RIDI_PREPARSEDDATA,
                Some(pp_vec.as_mut_ptr() as *mut _),
                &mut pp_size,
            );

            if r == u32::MAX {
                return None;
            }

            let boxed_pp = pp_vec.into_boxed_slice();
            let phidp = PHIDP_PREPARSED_DATA(boxed_pp.as_ptr() as isize);

            let mut caps = HIDP_CAPS::default();
            if HidP_GetCaps(phidp, &mut caps).is_err() {
                return None;
            }

            let mut val_caps_len = caps.NumberInputValueCaps;
            if val_caps_len == 0 {
                return None;
            }

            let mut val_caps = vec![HIDP_VALUE_CAPS::default(); val_caps_len as usize];
            if HidP_GetValueCaps(HidP_Input, val_caps.as_mut_ptr(), &mut val_caps_len, phidp).is_err() {
                return None;
            }

            let mut contact_count_present = false;
            let mut contact_count_collection = 0u16;
            let mut has_confidence = false;

            // Confidence may be a button (usual) or a value.
            let mut btn_len = caps.NumberInputButtonCaps;
            if btn_len > 0 {
                let mut btn_caps = vec![HIDP_BUTTON_CAPS::default(); btn_len as usize];
                if HidP_GetButtonCaps(HidP_Input, btn_caps.as_mut_ptr(), &mut btn_len, phidp).is_ok() {
                    has_confidence = btn_caps[..btn_len as usize].iter().any(|b| {
                        let (lo, hi) = if b.IsRange.as_bool() {
                            (b.Anonymous.Range.UsageMin, b.Anonymous.Range.UsageMax)
                        } else {
                            (b.Anonymous.NotRange.Usage, b.Anonymous.NotRange.Usage)
                        };
                        b.UsagePage == 0x0D && lo <= 0x47 && hi >= 0x47
                    });
                }
            }

            // Map LinkCollection -> (x_min, x_max, y_min, y_max)
            let mut link_map: HashMap<u16, (Option<(i32, i32)>, Option<(i32, i32)>)> = HashMap::new();
            // Fallback only, for a contact collection without its own X/Y range; every real
            // range comes from the device's own descriptor below.
            let mut global_x_bounds = (0i32, 4095i32);
            let mut global_y_bounds = (0i32, 4095i32);

            for vc in &val_caps[..val_caps_len as usize] {
                let is_range = vc.IsRange.as_bool();
                let (usage_min, usage_max) = if is_range {
                    (vc.Anonymous.Range.UsageMin, vc.Anonymous.Range.UsageMax)
                } else {
                    (vc.Anonymous.NotRange.Usage, vc.Anonymous.NotRange.Usage)
                };
                let bounds = logical_bounds(vc.LogicalMin, vc.LogicalMax, vc.BitSize);

                if vc.UsagePage == 0x0D && usage_min <= 0x47 && usage_max >= 0x47 {
                    has_confidence = true;
                }

                // Contact Count: 0x0D / 0x54 (typically LinkCollection = 0)
                if vc.UsagePage == 0x0D && usage_min <= 0x54 && usage_max >= 0x54 {
                    contact_count_present = true;
                    contact_count_collection = vc.LinkCollection;
                }

                // X: 0x01 / 0x30
                if vc.UsagePage == 0x01 && usage_min <= 0x30 && usage_max >= 0x30 {
                    if vc.LinkCollection > 0 {
                        let entry = link_map.entry(vc.LinkCollection).or_insert((None, None));
                        entry.0 = Some(bounds);
                        global_x_bounds = bounds;
                    }
                }

                // Y: 0x01 / 0x31
                if vc.UsagePage == 0x01 && usage_min <= 0x31 && usage_max >= 0x31 {
                    if vc.LinkCollection > 0 {
                        let entry = link_map.entry(vc.LinkCollection).or_insert((None, None));
                        entry.1 = Some(bounds);
                        global_y_bounds = bounds;
                    }
                }
            }

            let mut contacts = Vec::new();
            for (link, (x_b, y_b)) in link_map {
                // LinkCollection 0 is typically top-level/root; contact collections are 1..=5
                if link > 0 {
                    let (x_min, x_max) = x_b.unwrap_or(global_x_bounds);
                    let (y_min, y_max) = y_b.unwrap_or(global_y_bounds);
                    contacts.push(ContactLinkInfo {
                        link_collection: link,
                        x_min,
                        x_max,
                        y_min,
                        y_max,
                    });
                }
            }

            contacts.sort_by_key(|c| c.link_collection);

            Some(CachedDevice {
                _preparsed_data: boxed_pp,
                phidp,
                contact_count_present,
                contact_count_collection,
                contacts,
                has_confidence,
                default_x_min: global_x_bounds.0,
                default_x_max: global_x_bounds.1,
                default_y_min: global_y_bounds.0,
                default_y_max: global_y_bounds.1,
            })
        }
    }
}
