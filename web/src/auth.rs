//! Phone logins. A phone logs in once with the PIN and gets a random session
//! token in a cookie. Each session remembers the PIN it was made with, so
//! changing the PIN (from the touch screen) logs every phone out. Sessions
//! are saved to /data, so restarting zoneweb doesn't log anyone out.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use zoned::pin;

/// Wrong PINs allowed before logins pause. After that every wrong PIN pauses
/// logins again, each pause twice as long as the last (30 s, 1 min, 2 min,
/// ... up to an hour), so guessing the PIN from the internet takes years.
/// Only a correct PIN resets the count. Phones already logged in aren't
/// affected by a pause.
pub const MAX_FAILURES: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(30);
pub const MAX_LOCKOUT: Duration = Duration::from_secs(60 * 60);
/// Oldest sessions are dropped past this many.
pub const MAX_SESSIONS: usize = 20;

#[derive(Debug, PartialEq)]
pub enum LoginError {
    WrongPin,
    /// Too many wrong PINs; seconds until logins are allowed again.
    Locked(u64),
    /// No PIN could be read or made.
    NoPin,
}

struct Session {
    token: String,
    pin: String,
}

pub struct Auth {
    pin_path: PathBuf,
    sessions_path: PathBuf,
    sessions: Vec<Session>,
    failures: u32,
    locked_until: Option<Instant>,
}

/// How long logins pause after the `failures`th wrong PIN in a row.
pub fn lockout(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(MAX_FAILURES).min(16);
    (LOCKOUT * 2u32.pow(doublings)).min(MAX_LOCKOUT)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Auth {
    pub fn new(pin_path: &Path, sessions_path: &Path) -> Self {
        if let Err(e) = pin::get_or_create(pin_path) {
            eprintln!("zoneweb: no PIN at {}: {e}", pin_path.display());
        }
        let sessions = std::fs::read_to_string(sessions_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(token, pin)| Session { token: token.into(), pin: pin.into() })
            .collect();
        Auth {
            pin_path: pin_path.into(),
            sessions_path: sessions_path.into(),
            sessions,
            failures: 0,
            locked_until: None,
        }
    }

    pub fn login(&mut self, attempt: &str, now: Instant) -> Result<String, LoginError> {
        if let Some(until) = self.locked_until {
            if now < until {
                return Err(LoginError::Locked((until - now).as_secs() + 1));
            }
            self.locked_until = None;
        }
        let pin = pin::read(&self.pin_path).ok_or(LoginError::NoPin)?;
        if attempt.trim() != pin {
            self.failures += 1;
            if self.failures >= MAX_FAILURES {
                self.locked_until = Some(now + lockout(self.failures));
            }
            return Err(LoginError::WrongPin);
        }
        self.failures = 0;
        let token = hex(&pin::random_bytes::<16>().map_err(|_| LoginError::NoPin)?);
        self.sessions.push(Session { token: token.clone(), pin });
        if self.sessions.len() > MAX_SESSIONS {
            self.sessions.remove(0);
        }
        self.save();
        Ok(token)
    }

    /// True if `token` is a session made with the current PIN.
    pub fn check(&self, token: &str) -> bool {
        let Some(pin) = pin::read(&self.pin_path) else { return false };
        self.sessions.iter().any(|s| s.token == token && s.pin == pin)
    }

    pub fn logout(&mut self, token: &str) {
        let before = self.sessions.len();
        self.sessions.retain(|s| s.token != token);
        if self.sessions.len() != before {
            self.save();
        }
    }

    fn save(&mut self) {
        // Drop sessions made with an old PIN while we're here.
        if let Some(pin) = pin::read(&self.pin_path) {
            self.sessions.retain(|s| s.pin == pin);
        }
        let text: String = self.sessions.iter().map(|s| format!("{} {}\n", s.token, s.pin)).collect();
        let tmp = self.sessions_path.with_extension("tmp");
        let result = std::fs::write(&tmp, text)
            .and_then(|()| std::fs::File::open(&tmp)?.sync_all())
            .and_then(|()| std::fs::rename(&tmp, &self.sessions_path));
        if let Err(e) = result {
            eprintln!("zoneweb: couldn't save {}: {e}", self.sessions_path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockouts_double_up_to_an_hour() {
        assert_eq!(lockout(MAX_FAILURES), LOCKOUT);
        assert_eq!(lockout(MAX_FAILURES + 1), LOCKOUT * 2);
        assert_eq!(lockout(MAX_FAILURES + 3), LOCKOUT * 8);
        assert_eq!(lockout(MAX_FAILURES + 7), MAX_LOCKOUT);
        assert_eq!(lockout(u32::MAX), MAX_LOCKOUT);
    }

    #[test]
    fn logins() {
        let dir = std::env::temp_dir().join(format!("zoneweb-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (pin_path, sessions_path) = (dir.join("web-pin"), dir.join("web-sessions"));
        let mut auth = Auth::new(&pin_path, &sessions_path);
        let pin = pin::read(&pin_path).expect("PIN made on start");
        let t0 = Instant::now();

        let token = auth.login(&pin, t0).unwrap();
        assert!(auth.check(&token));
        assert!(!auth.check("nope"));

        // Saved: a restarted zoneweb still knows the phone.
        let mut auth = Auth::new(&pin_path, &sessions_path);
        assert!(auth.check(&token));

        // Five wrong PINs pause logins, even with the right PIN.
        let wrong = if pin == "000000" { "111111" } else { "000000" };
        for _ in 0..MAX_FAILURES {
            assert_eq!(auth.login(wrong, t0), Err(LoginError::WrongPin));
        }
        assert!(matches!(auth.login(&pin, t0), Err(LoginError::Locked(_))));
        // After the pause, one more wrong PIN pauses again, for twice as long.
        let t1 = t0 + LOCKOUT;
        assert_eq!(auth.login(wrong, t1), Err(LoginError::WrongPin));
        assert!(matches!(auth.login(&pin, t1 + LOCKOUT), Err(LoginError::Locked(_))));
        assert!(auth.login(&pin, t1 + LOCKOUT * 2).is_ok());
        // A correct PIN resets the count: five more tries before a pause.
        let t2 = t1 + LOCKOUT * 2;
        for _ in 0..MAX_FAILURES - 1 {
            assert_eq!(auth.login(wrong, t2), Err(LoginError::WrongPin));
        }
        assert!(auth.login(&pin, t2).is_ok());

        // A new PIN logs every phone out.
        pin::replace(&pin_path).unwrap();
        assert!(!auth.check(&token));

        let new_pin = pin::read(&pin_path).unwrap();
        let token = auth.login(&new_pin, t2).unwrap();
        auth.logout(&token);
        assert!(!auth.check(&token));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
