//! Watering settings that apply to every program, stored as JSON in
//! /data/sprinkler/settings.json:
//!
//! ```json
//! { "seasonal_percent": 70, "rain_delay_until": 1798500000 }
//! ```
//!
//! Neither applies to manual runs.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{warn, Result};

pub const MIN_PERCENT: u32 = 10;
pub const MAX_PERCENT: u32 = 200;
pub const MAX_RAIN_DELAY_DAYS: u32 = 14;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Program run times are multiplied by this, in percent.
    pub seasonal_percent: u32,
    /// Scheduled runs are skipped until this time (Unix seconds).
    pub rain_delay_until: Option<i64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { seasonal_percent: 100, rain_delay_until: None }
    }
}

impl Settings {
    /// Read the settings; a missing or bad file means the defaults.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Settings::default();
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                s.seasonal_percent = s.seasonal_percent.clamp(MIN_PERCENT, MAX_PERCENT);
                s
            }
            Err(e) => {
                warn!("{}: {e}; using default settings", path.display());
                Settings::default()
            }
        }
    }

    /// Write the file whole, fsync, rename, so a power cut leaves the old
    /// settings or the new ones.
    pub fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let tmp = path.with_extension("json.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        if let Some(dir) = path.parent() {
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    }

    pub fn set_seasonal(&mut self, percent: u32) -> Result<()> {
        if !(MIN_PERCENT..=MAX_PERCENT).contains(&percent) {
            return Err(format!("seasonal adjustment must be {MIN_PERCENT}–{MAX_PERCENT}%").into());
        }
        self.seasonal_percent = percent;
        Ok(())
    }

    /// Skip scheduled runs for `days` days from `now` (Unix seconds); 0 ends
    /// the delay.
    pub fn set_rain_delay(&mut self, days: u32, now: i64) -> Result<()> {
        if days > MAX_RAIN_DELAY_DAYS {
            return Err(format!("rain delay can be at most {MAX_RAIN_DELAY_DAYS} days").into());
        }
        self.rain_delay_until = (days > 0).then(|| now + i64::from(days) * 24 * 3600);
        Ok(())
    }

    /// The end of the rain delay, if one is on at `now`.
    pub fn rain_delay_at(&self, now: i64) -> Option<i64> {
        self.rain_delay_until.filter(|&until| until > now)
    }

    /// A program zone's time after the seasonal adjustment.
    pub fn scale(&self, d: Duration) -> Duration {
        Duration::from_secs((d.as_secs() * u64::from(self.seasonal_percent) + 50) / 100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seasonal_scaling() {
        let mut s = Settings::default();
        assert_eq!(s.scale(Duration::from_secs(1200)), Duration::from_secs(1200));
        s.set_seasonal(70).unwrap();
        assert_eq!(s.scale(Duration::from_secs(1200)), Duration::from_secs(840));
        s.set_seasonal(200).unwrap();
        assert_eq!(s.scale(Duration::from_secs(60)), Duration::from_secs(120));
        assert!(s.set_seasonal(5).is_err());
        assert!(s.set_seasonal(250).is_err());
        assert_eq!(s.seasonal_percent, 200, "a refused change keeps the old value");
    }

    #[test]
    fn rain_delay() {
        let mut s = Settings::default();
        let now = 1_000_000;
        assert_eq!(s.rain_delay_at(now), None);
        s.set_rain_delay(2, now).unwrap();
        let until = now + 2 * 86_400;
        assert_eq!(s.rain_delay_at(now), Some(until));
        assert_eq!(s.rain_delay_at(until - 1), Some(until));
        assert_eq!(s.rain_delay_at(until), None, "ends on its own");
        s.set_rain_delay(0, now).unwrap();
        assert_eq!(s.rain_delay_until, None);
        assert!(s.set_rain_delay(15, now).is_err());
    }

    #[test]
    fn save_then_load() {
        let dir = std::env::temp_dir().join(format!("zoned-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default(), "missing file");
        let s = Settings { seasonal_percent: 70, rain_delay_until: Some(123) };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        std::fs::write(&path, "{\"seasonal_percent\": 5000}").unwrap();
        assert_eq!(Settings::load(&path).seasonal_percent, MAX_PERCENT);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
