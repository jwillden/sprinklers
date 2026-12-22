//! Logging to syslog (/var/log/messages on hobbes) and stderr.

use std::ffi::CString;

pub use libc::{LOG_ERR, LOG_INFO, LOG_WARNING};

pub fn init() {
    // SAFETY: the ident is a static C string, as openlog requires.
    unsafe { libc::openlog(c"zoned".as_ptr(), libc::LOG_PID, libc::LOG_DAEMON) };
}

pub fn write(priority: libc::c_int, msg: &str) {
    eprintln!("{msg}");
    if let Ok(c) = CString::new(msg.replace('\0', "")) {
        // SAFETY: both pointers are valid NUL-terminated strings.
        unsafe { libc::syslog(priority, c"%s".as_ptr(), c.as_ptr()) };
    }
}

#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => { $crate::log::write($crate::log::LOG_INFO, &format!($($arg)*)) };
}

#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => { $crate::log::write($crate::log::LOG_WARNING, &format!($($arg)*)) };
}

#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => { $crate::log::write($crate::log::LOG_ERR, &format!($($arg)*)) };
}
