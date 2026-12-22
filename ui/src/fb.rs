//! The Linux framebuffer (/dev/fb0, from the vc4 KMS driver's fbdev
//! emulation), and the console handover so the kernel stops drawing on it.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;

use slint::platform::software_renderer::{PremultipliedRgbaColor, TargetPixel};

/// One 32-bit framebuffer pixel, as the vc4 driver lays it out (XRGB8888,
/// little-endian: blue first).
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Bgrx {
    b: u8,
    g: u8,
    r: u8,
    x: u8,
}

impl TargetPixel for Bgrx {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let keep = 255 - u16::from(c.alpha);
        let mix = |dst: u8, src: u8| (u16::from(dst) * keep / 255) as u8 + src;
        self.r = mix(self.r, c.red);
        self.g = mix(self.g, c.green);
        self.b = mix(self.b, c.blue);
    }

    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgrx { b, g, r, x: 0xff }
    }
}

pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    /// 16 (RGB565, the vc4 driver's default) or 32 (XRGB8888).
    pub bits_per_pixel: usize,
    stride: usize,
    map: *mut u8,
    len: usize,
    _file: File,
}

fn sysfs(name: &str) -> io::Result<String> {
    Ok(fs::read_to_string(format!("/sys/class/graphics/fb0/{name}"))?.trim().to_string())
}

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl Framebuffer {
    pub fn open() -> io::Result<Self> {
        let size = sysfs("virtual_size")?;
        let (w, h) = size.split_once(',').ok_or_else(|| bad(format!("virtual_size {size:?}")))?;
        let width: usize = w.parse().map_err(|_| bad(format!("width {w:?}")))?;
        let height: usize = h.parse().map_err(|_| bad(format!("height {h:?}")))?;
        let bpp = sysfs("bits_per_pixel")?;
        let bits_per_pixel: usize = match bpp.as_str() {
            "16" => 16,
            "32" => 32,
            _ => return Err(bad(format!("unsupported {bpp} bits per pixel"))),
        };
        let stride: usize = sysfs("stride")?.parse().map_err(|_| bad("stride".into()))?;

        let file = OpenOptions::new().read(true).write(true).open("/dev/fb0")?;
        let len = stride * height;
        // SAFETY: maps the framebuffer device; checked for failure below.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Framebuffer { width, height, bits_per_pixel, stride, map: map.cast(), len, _file: file })
    }

    pub fn info(&self) -> String {
        format!("{}×{} framebuffer, {}-bit", self.width, self.height, self.bits_per_pixel)
    }

    /// Copy rows [y0, y1) of a width×height pixel buffer to the screen.
    /// The pixel type must match bits_per_pixel.
    pub fn show_rows<T: Copy>(&mut self, pixels: &[T], y0: usize, y1: usize) {
        assert_eq!(std::mem::size_of::<T>() * 8, self.bits_per_pixel, "pixel format");
        let row_bytes = self.width * std::mem::size_of::<T>();
        for y in y0..y1.min(self.height) {
            let src = &pixels[y * self.width..(y + 1) * self.width];
            // SAFETY: row y lies inside the mapping (y < height, row_bytes <= stride),
            // and the pixel types are plain bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    src.as_ptr().cast::<u8>(),
                    self.map.add(y * self.stride),
                    row_bytes,
                );
            }
        }
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly what open() mapped.
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}

const KDSETMODE: libc::c_ulong = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;

/// Puts the console into graphics mode so the kernel stops drawing text and
/// the cursor over the UI. Back to text mode when dropped.
pub struct ConsoleGraphics(File);

impl ConsoleGraphics {
    pub fn enter() -> io::Result<Self> {
        let tty = OpenOptions::new().read(true).write(true).open("/dev/tty1")?;
        // SAFETY: KDSETMODE takes an int by value.
        if unsafe { libc::ioctl(tty.as_raw_fd(), KDSETMODE as _, KD_GRAPHICS) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(ConsoleGraphics(tty))
    }
}

impl Drop for ConsoleGraphics {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { libc::ioctl(self.0.as_raw_fd(), KDSETMODE as _, KD_TEXT) };
    }
}
