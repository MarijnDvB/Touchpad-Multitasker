//! Raw Input for precision touchpads (HID usage page 0x0D, usage 0x05). Field
//! values are read with `HidP_*` + preparsed data; frame assembly and
//! normalisation live in the pure `hid` module.

use super::hid::{touching, AxisRange, Contact, FrameAssembler, RawContact};
use anyhow::Result;
use std::collections::HashMap;
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidP_GetCaps, HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps, HidP_Input, HIDP_CAPS,
    HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, RegisterRawInputDevices,
    HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER, RIDEV_INPUTSINK,
    RIDI_DEVICEINFO, RIDI_PREPARSEDDATA, RID_DEVICE_INFO, RID_INPUT, RIM_TYPEHID,
};

const PAGE_DIGITIZER: u16 = 0x0D;
const PAGE_GENERIC: u16 = 0x01;
const USAGE_TOUCHPAD: u16 = 0x05;
const USAGE_TIP: u16 = 0x42;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_CONTACT_COUNT: u16 = 0x54;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;

/// Registers `hwnd` for touchpad reports, also while we are not in the foreground.
pub fn register(hwnd: HWND) -> Result<()> {
    let dev = RAWINPUTDEVICE {
        usUsagePage: PAGE_DIGITIZER,
        usUsage: USAGE_TOUCHPAD,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    // SAFETY: one properly initialised device struct.
    unsafe { RegisterRawInputDevices(&[dev], std::mem::size_of::<RAWINPUTDEVICE>() as u32)? };
    let pads = count_touchpads();
    if pads == 0 {
        tracing::warn!("no precision touchpad found; only the hotkey will work");
    } else {
        tracing::info!("{pads} precision touchpad(s) found");
    }
    Ok(())
}

/// Number of HID devices that are precision touchpads.
pub fn count_touchpads() -> usize {
    // SAFETY: size query, then a fill of a buffer of that many entries; device
    // info is read into a properly sized local struct.
    unsafe {
        let mut n = 0u32;
        let sz = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
        GetRawInputDeviceList(None, &mut n, sz);
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, sz);
        if got == u32::MAX {
            return 0;
        }
        list.truncate(got as usize);
        list.iter()
            .filter(|d| d.dwType == RIM_TYPEHID)
            .filter(|d| {
                let mut info = RID_DEVICE_INFO {
                    cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32,
                    ..Default::default()
                };
                let mut size = info.cbSize;
                let r = GetRawInputDeviceInfoW(
                    Some(d.hDevice),
                    RIDI_DEVICEINFO,
                    Some(&mut info as *mut _ as *mut _),
                    &mut size,
                );
                r != u32::MAX
                    && info.Anonymous.hid.usUsagePage == PAGE_DIGITIZER
                    && info.Anonymous.hid.usUsage == USAGE_TOUCHPAD
            })
            .count()
    }
}

struct Device {
    /// u64 storage keeps the preparsed blob aligned.
    preparsed: Vec<u64>,
    /// Link collections that hold one finger each (they contain X and Y).
    fingers: Vec<u16>,
    count_link: u16,
    x: AxisRange,
    y: AxisRange,
    assembler: FrameAssembler,
}

impl Device {
    fn pp(&self) -> PHIDP_PREPARSED_DATA {
        PHIDP_PREPARSED_DATA(self.preparsed.as_ptr() as isize)
    }

    fn open(handle: HANDLE) -> Option<Device> {
        // SAFETY: size query then fill of a buffer of the reported size; all HidP
        // calls get that buffer as preparsed data and local out buffers.
        unsafe {
            let mut size = 0u32;
            GetRawInputDeviceInfoW(Some(handle), RIDI_PREPARSEDDATA, None, &mut size);
            if size == 0 {
                return None;
            }
            let mut preparsed = vec![0u64; (size as usize).div_ceil(8)];
            let got = GetRawInputDeviceInfoW(
                Some(handle),
                RIDI_PREPARSEDDATA,
                Some(preparsed.as_mut_ptr() as *mut _),
                &mut size,
            );
            if got == u32::MAX || got == 0 {
                return None;
            }
            let pp = PHIDP_PREPARSED_DATA(preparsed.as_ptr() as isize);
            let mut caps = HIDP_CAPS::default();
            if HidP_GetCaps(pp, &mut caps) != HIDP_STATUS_SUCCESS {
                return None;
            }
            let mut n = caps.NumberInputValueCaps;
            let mut vcaps = vec![HIDP_VALUE_CAPS::default(); n as usize];
            if HidP_GetValueCaps(HidP_Input, vcaps.as_mut_ptr(), &mut n, pp) != HIDP_STATUS_SUCCESS
            {
                return None;
            }
            vcaps.truncate(n as usize);
            let usage = |c: &HIDP_VALUE_CAPS| {
                if c.IsRange != 0 {
                    c.Anonymous.Range.UsageMin
                } else {
                    c.Anonymous.NotRange.Usage
                }
            };
            let mut fingers = Vec::new();
            let (mut x, mut y) = (None, None);
            let mut count_link = 0;
            for c in &vcaps {
                match (c.UsagePage, usage(c)) {
                    (PAGE_GENERIC, USAGE_X) => {
                        if !fingers.contains(&c.LinkCollection) {
                            fingers.push(c.LinkCollection);
                        }
                        x.get_or_insert(AxisRange {
                            min: c.LogicalMin,
                            max: c.LogicalMax,
                        });
                    }
                    (PAGE_GENERIC, USAGE_Y) => {
                        y.get_or_insert(AxisRange {
                            min: c.LogicalMin,
                            max: c.LogicalMax,
                        });
                    }
                    (PAGE_DIGITIZER, USAGE_CONTACT_COUNT) => count_link = c.LinkCollection,
                    _ => {}
                }
            }
            fingers.sort_unstable();
            let (x, y) = (x?, y?);
            tracing::info!(
                "touchpad {:?}: {} contact slots, x {:?}, y {:?}",
                handle.0,
                fingers.len(),
                x,
                y
            );
            Some(Device {
                preparsed,
                fingers,
                count_link,
                x,
                y,
                assembler: FrameAssembler::default(),
            })
        }
    }

    fn value(&self, page: u16, link: u16, usage: u16, report: &[u8]) -> Option<u32> {
        let mut v = 0u32;
        // SAFETY: preparsed data belongs to this device; report is a full report.
        let st = unsafe {
            HidP_GetUsageValue(
                HidP_Input,
                page,
                Some(link),
                usage,
                &mut v,
                self.pp(),
                report,
            )
        };
        (st == HIDP_STATUS_SUCCESS).then_some(v)
    }

    fn tip(&self, link: u16, report: &mut [u8]) -> bool {
        let mut usages = [0u16; 16];
        let mut len = usages.len() as u32;
        // SAFETY: local usage buffer of `len` entries; preparsed data of this device.
        let st = unsafe {
            HidP_GetUsages(
                HidP_Input,
                PAGE_DIGITIZER,
                Some(link),
                usages.as_mut_ptr(),
                &mut len,
                self.pp(),
                report,
            )
        };
        st == HIDP_STATUS_SUCCESS && usages[..len as usize].contains(&USAGE_TIP)
    }

    /// Parses one HID report; returns a complete frame if this report finished one.
    fn parse(&mut self, report: &mut [u8]) -> Option<Vec<RawContact>> {
        let mut slots = Vec::with_capacity(self.fingers.len());
        for &link in &self.fingers {
            let (Some(x), Some(y)) = (
                self.value(PAGE_GENERIC, link, USAGE_X, report),
                self.value(PAGE_GENERIC, link, USAGE_Y, report),
            ) else {
                continue;
            };
            let id = self
                .value(PAGE_DIGITIZER, link, USAGE_CONTACT_ID, report)
                .unwrap_or(link as u32);
            let tip = self.tip(link, report);
            slots.push(RawContact {
                id,
                tip,
                x: x as i32,
                y: y as i32,
            });
        }
        if slots.is_empty() {
            return None; // not a touch report (e.g. a different report id)
        }
        let count = self
            .value(PAGE_DIGITIZER, self.count_link, USAGE_CONTACT_COUNT, report)
            .unwrap_or(0);
        self.assembler.push(&slots, count)
    }
}

#[derive(Default)]
pub struct Touchpad {
    devices: HashMap<isize, Option<Device>>,
    buf: Vec<u8>,
}

impl Touchpad {
    /// Handles WM_INPUT. Returns the touching contacts of each completed frame.
    pub fn on_input(&mut self, lparam: LPARAM) -> Vec<Vec<Contact>> {
        let mut out = Vec::new();
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        // SAFETY: size query followed by a read into a buffer of that size; the
        // RAWINPUT view is only used within the bytes GetRawInputData wrote.
        unsafe {
            let h = HRAWINPUT(lparam.0 as *mut _);
            let mut size = 0u32;
            GetRawInputData(h, RID_INPUT, None, &mut size, header);
            if size == 0 {
                return out;
            }
            self.buf.resize(size as usize + 8, 0);
            let got = GetRawInputData(
                h,
                RID_INPUT,
                Some(self.buf.as_mut_ptr() as *mut _),
                &mut size,
                header,
            );
            if got == u32::MAX || got < header {
                return out;
            }
            let raw = &*(self.buf.as_ptr() as *const RAWINPUT);
            if raw.header.dwType != RIM_TYPEHID.0 {
                return out;
            }
            let key = raw.header.hDevice.0 as isize;
            let dev = self
                .devices
                .entry(key)
                .or_insert_with(|| Device::open(raw.header.hDevice));
            let Some(dev) = dev.as_mut() else {
                return out;
            };
            let hid = &raw.data.hid;
            let (each, count) = (hid.dwSizeHid as usize, hid.dwCount as usize);
            let start = hid.bRawData.as_ptr().offset_from(self.buf.as_ptr()) as usize;
            if each == 0 || start + each * count > got as usize {
                return out;
            }
            let mut reports = self.buf[start..start + each * count].to_vec();
            for report in reports.chunks_exact_mut(each) {
                if let Some(frame) = dev.parse(report) {
                    out.push(touching(&frame, dev.x, dev.y));
                }
            }
        }
        out
    }
}
