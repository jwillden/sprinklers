//! Touch input straight from the kernel's evdev interface. The panel's
//! controller (hid-multitouch) also reports a single-touch pointer: ABS_X,
//! ABS_Y and BTN_TOUCH, which is all a tap-and-drag UI needs.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::sync::mpsc::Sender;
use std::thread;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const BTN_TOUCH: u16 = 0x14a;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

/// A touch event in screen pixels.
#[derive(Debug, Clone, Copy)]
pub struct Touch {
    pub phase: Phase,
    pub x: f32,
    pub y: f32,
    /// Raw controller coordinates, for checking the calibration.
    pub raw: (i32, i32),
}

#[repr(C)]
#[derive(Default)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// _IOR('E', 0x40 + axis, struct input_absinfo)
fn eviocgabs(axis: u16) -> libc::c_ulong {
    0x8018_4540 + libc::c_ulong::from(axis)
}

fn abs_range(file: &File, axis: u16) -> Option<(i32, i32)> {
    let mut info = AbsInfo::default();
    // SAFETY: EVIOCGABS fills one input_absinfo.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), eviocgabs(axis) as _, &mut info) };
    (r >= 0 && info.maximum > info.minimum).then_some((info.minimum, info.maximum))
}

pub struct TouchDevice {
    file: File,
    path: String,
    x_range: (i32, i32),
    y_range: (i32, i32),
}

impl TouchDevice {
    /// The first input device that reports absolute X and Y.
    pub fn find() -> io::Result<Self> {
        for n in 0..16 {
            let path = format!("/dev/input/event{n}");
            let Ok(file) = OpenOptions::new().read(true).open(&path) else { continue };
            if let (Some(x_range), Some(y_range)) = (abs_range(&file, ABS_X), abs_range(&file, ABS_Y)) {
                return Ok(TouchDevice { file, path, x_range, y_range });
            }
        }
        Err(io::Error::new(io::ErrorKind::NotFound, "no touchscreen in /dev/input"))
    }

    pub fn info(&self) -> String {
        format!("touch {} x {:?} y {:?}", self.path, self.x_range, self.y_range)
    }

    /// Read events on a thread and send touches, scaled to width×height.
    pub fn spawn(mut self, width: usize, height: usize, tx: Sender<Touch>) {
        let scale = |v: i32, (lo, hi): (i32, i32), size: usize| {
            let f = (v - lo) as f32 / (hi - lo) as f32;
            (f * (size as f32 - 1.0)).clamp(0.0, size as f32 - 1.0)
        };
        thread::spawn(move || {
            let (mut x, mut y) = (0, 0);
            let (mut down, mut was_down) = (false, false);
            let mut buf = [0u8; 24];
            loop {
                if let Err(e) = self.file.read_exact(&mut buf) {
                    eprintln!("touch: {e}");
                    return;
                }
                // struct input_event on 64-bit: 16-byte timeval, u16 type, u16 code, i32 value.
                let kind = u16::from_ne_bytes([buf[16], buf[17]]);
                let code = u16::from_ne_bytes([buf[18], buf[19]]);
                let value = i32::from_ne_bytes([buf[20], buf[21], buf[22], buf[23]]);
                match (kind, code) {
                    (EV_ABS, ABS_X) => x = value,
                    (EV_ABS, ABS_Y) => y = value,
                    (EV_KEY, BTN_TOUCH) => down = value != 0,
                    (EV_SYN, SYN_REPORT) => {
                        let phase = match (was_down, down) {
                            (false, true) => Phase::Down,
                            (true, true) => Phase::Move,
                            (true, false) => Phase::Up,
                            (false, false) => continue,
                        };
                        was_down = down;
                        let t = Touch {
                            phase,
                            x: scale(x, self.x_range, width),
                            y: scale(y, self.y_range, height),
                            raw: (x, y),
                        };
                        if tx.send(t).is_err() {
                            return;
                        }
                    }
                    _ => {}
                }
            }
        });
    }
}
