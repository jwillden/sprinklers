//! The hardware watchdog (safety rule 4). Once opened, the board resets unless
//! it's fed at least every timeout. If zoned crashes or hangs, the Pi reboots
//! and config.txt holds every relay off from power-on.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;

use crate::{info, warn, Result};

/// _IOWR('W', 6, int)
const WDIOC_SETTIMEOUT: libc::c_ulong = 0xC004_5706;

pub struct Watchdog {
    file: File,
}

impl Watchdog {
    pub fn open(path: &str, timeout_secs: libc::c_int) -> Result<Self> {
        let file = OpenOptions::new().write(true).open(path)?;
        let mut t = timeout_secs;
        // SAFETY: WDIOC_SETTIMEOUT reads and writes back one int.
        let r = unsafe { libc::ioctl(file.as_raw_fd(), WDIOC_SETTIMEOUT as _, &mut t) };
        if r < 0 {
            warn!("watchdog: couldn't set timeout: {}", std::io::Error::last_os_error());
        } else {
            info!("watchdog armed, {t}s timeout");
        }
        Ok(Watchdog { file })
    }

    pub fn feed(&mut self) -> Result<()> {
        self.file.write_all(b"\0")?;
        Ok(())
    }

    /// Stop the watchdog on a deliberate shutdown, after the relays are off.
    /// Dropping a Watchdog without this leaves it running, so the board resets.
    pub fn disarm(mut self) {
        let _ = self.file.write_all(b"V");
        info!("watchdog disarmed");
    }
}
