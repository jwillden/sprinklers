//! Whether the system clock has been synced (safety rule 5). There's no RTC,
//! so until chrony syncs over the network the clock may be far off.
//!
//! chronyd marks the kernel clock synchronized only with `rtcsync` in
//! chrony.conf; without it this always reports unsynced.

const TIME_ERROR: libc::c_int = 5;
const STA_UNSYNC: libc::c_int = 0x0040;

pub fn kernel_clock_synced() -> bool {
    // SAFETY: adjtimex with modes = 0 only reads the kernel's clock state.
    let mut tx: libc::timex = unsafe { std::mem::zeroed() };
    let state = unsafe { libc::adjtimex(&mut tx) };
    state >= 0 && state != TIME_ERROR && tx.status & STA_UNSYNC == 0
}
