//! Watering programs, stored as JSON in /data/sprinkler/programs.json.
//!
//! ```json
//! { "programs": [
//!   { "name": "Weekly", "enabled": true, "days": ["mon", "thu"],
//!     "start_times": ["04:00"],
//!     "zones": [ { "zone": 1, "minutes": 20 }, { "zone": 3, "minutes": 30 } ] }
//! ] }
//! ```
//!
//! A program's zones run one after another, in the order listed.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use jiff::civil::Weekday;
use serde::{Deserialize, Serialize};

use crate::controller::{Run, Source};
use crate::zones::{self, MAX_RUN};
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    fn matches(self, w: Weekday) -> bool {
        matches!(
            (self, w),
            (Day::Mon, Weekday::Monday)
                | (Day::Tue, Weekday::Tuesday)
                | (Day::Wed, Weekday::Wednesday)
                | (Day::Thu, Weekday::Thursday)
                | (Day::Fri, Weekday::Friday)
                | (Day::Sat, Weekday::Saturday)
                | (Day::Sun, Weekday::Sunday)
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramZone {
    pub zone: u8,
    pub minutes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub name: String,
    pub enabled: bool,
    pub days: Vec<Day>,
    /// Local times, "HH:MM", 24-hour.
    pub start_times: Vec<String>,
    pub zones: Vec<ProgramZone>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub programs: Vec<Program>,
}

/// Longest program name, in characters.
pub const MAX_NAME: usize = 30;
/// Most start times a program can have.
pub const MAX_START_TIMES: usize = 4;

/// "HH:MM" to minutes after midnight.
pub fn parse_hhmm(s: &str) -> Result<u16> {
    let bad = || format!("bad time {s:?}, expected HH:MM");
    let (h, m) = s.split_once(':').ok_or_else(bad)?;
    let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 || s.len() != 5 {
        return Err(bad().into());
    }
    Ok(h * 60 + m)
}

impl Schedule {
    pub fn from_json(text: &str) -> Result<Self> {
        let s: Schedule = serde_json::from_str(text)?;
        s.validate()?;
        Ok(s)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Self::from_json(&text)
    }

    /// Check, then write the file whole and rename it into place, so a power
    /// cut leaves either the old programs or the new ones.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let tmp = path.with_extension("json.tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut f, serde_json::to_string_pretty(self)?.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        for p in &self.programs {
            let err = |msg: String| format!("program {:?}: {msg}", p.name);
            if !names.insert(&p.name) {
                return Err(err("name used twice".into()).into());
            }
            let len = p.name.trim().chars().count();
            if len == 0 || len > MAX_NAME || p.name.trim() != p.name {
                return Err(err(format!("name must be 1 to {MAX_NAME} characters, no spaces at the ends")).into());
            }
            if p.start_times.len() > MAX_START_TIMES {
                return Err(err(format!("at most {MAX_START_TIMES} start times")).into());
            }
            for t in &p.start_times {
                parse_hhmm(t).map_err(|e| err(e.to_string()))?;
            }
            for z in &p.zones {
                if zones::zone(z.zone).is_none() {
                    return Err(err(format!("no such zone {}", z.zone)).into());
                }
                if z.minutes == 0 || u64::from(z.minutes) * 60 > MAX_RUN.as_secs() {
                    return Err(err(format!(
                        "zone {}: minutes must be 1 to {}",
                        z.zone,
                        MAX_RUN.as_secs() / 60
                    ))
                    .into());
                }
            }
        }
        Ok(())
    }
}

/// A local calendar date, as (year, month, day).
pub type Date = (i16, i8, i8);

/// Decides when programs start. Each program start fires at most once per
/// date and minute, so a clock stepping backwards can't repeat a run. Starts
/// missed while the clock was unsynced or jumping forward are skipped, not
/// caught up (safety rule 5).
#[derive(Default)]
pub struct Scheduler {
    fired: HashSet<(String, Date, u16)>,
}

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The runs that start at this local minute. Call only when the clock is
    /// synced.
    pub fn due(&mut self, sched: &Schedule, date: Date, weekday: Weekday, minute: u16) -> Vec<Run> {
        self.fired.retain(|(_, d, _)| *d == date);
        let mut runs = Vec::new();
        for p in &sched.programs {
            if !p.enabled || !p.days.iter().any(|d| d.matches(weekday)) {
                continue;
            }
            let starts_now = p.start_times.iter().any(|t| parse_hhmm(t).ok() == Some(minute));
            if starts_now && self.fired.insert((p.name.clone(), date, minute)) {
                runs.extend(p.zones.iter().map(|z| Run {
                    zone: z.zone,
                    duration: Duration::from_secs(u64::from(z.minutes) * 60),
                    source: Source::Program(p.name.clone()),
                    entry: 0,
                }));
            }
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{ "programs": [
        { "name": "Weekly", "enabled": true, "days": ["mon", "thu"],
          "start_times": ["04:00", "21:30"],
          "zones": [ { "zone": 1, "minutes": 20 }, { "zone": 3, "minutes": 30 } ] },
        { "name": "Off", "enabled": false, "days": ["mon"],
          "start_times": ["04:00"], "zones": [ { "zone": 2, "minutes": 5 } ] }
    ] }"#;

    const MON: Date = (2026, 12, 21);

    #[test]
    fn parses_times() {
        assert_eq!(parse_hhmm("04:00").unwrap(), 240);
        assert_eq!(parse_hhmm("23:59").unwrap(), 1439);
        for bad in ["4:00", "24:00", "12:60", "noon", "12:3", "-1:00"] {
            assert!(parse_hhmm(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn fires_once_at_start_minute_on_matching_days() {
        let s = Schedule::from_json(SAMPLE).unwrap();
        let mut sch = Scheduler::new();
        assert!(sch.due(&s, MON, Weekday::Monday, 239).is_empty());
        let runs = sch.due(&s, MON, Weekday::Monday, 240);
        assert_eq!(runs.iter().map(|r| r.zone).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(runs[0].duration, Duration::from_secs(20 * 60));
        assert_eq!(runs[0].source, Source::Program("Weekly".into()));
        assert!(sch.due(&s, MON, Weekday::Monday, 240).is_empty(), "only once");
        assert_eq!(sch.due(&s, MON, Weekday::Monday, 21 * 60 + 30).len(), 2);
        assert!(sch.due(&s, (2026, 12, 22), Weekday::Tuesday, 240).is_empty());
        assert_eq!(sch.due(&s, (2026, 12, 24), Weekday::Thursday, 240).len(), 2);
    }

    #[test]
    fn disabled_programs_never_fire() {
        let s = Schedule::from_json(SAMPLE).unwrap();
        let runs = Scheduler::new().due(&s, MON, Weekday::Monday, 240);
        assert!(runs.iter().all(|r| r.zone != 2));
    }

    #[test]
    fn rejects_invalid_programs() {
        let base = |zones: &str, times: &str| {
            format!(
                r#"{{"programs":[{{"name":"P","enabled":true,"days":["mon"],
                "start_times":[{times}],"zones":[{zones}]}}]}}"#
            )
        };
        assert!(Schedule::from_json(&base(r#"{"zone":1,"minutes":10}"#, r#""04:00""#)).is_ok());
        assert!(Schedule::from_json(&base(r#"{"zone":5,"minutes":10}"#, r#""04:00""#)).is_err());
        assert!(Schedule::from_json(&base(r#"{"zone":1,"minutes":0}"#, r#""04:00""#)).is_err());
        assert!(Schedule::from_json(&base(r#"{"zone":1,"minutes":61}"#, r#""04:00""#)).is_err());
        assert!(Schedule::from_json(&base(r#"{"zone":1,"minutes":10}"#, r#""4am""#)).is_err());
        let dup = r#"{"programs":[
            {"name":"A","enabled":true,"days":[],"start_times":[],"zones":[]},
            {"name":"A","enabled":true,"days":[],"start_times":[],"zones":[]}]}"#;
        assert!(Schedule::from_json(dup).is_err());
        assert!(Schedule::from_json(r#"{"programs":[],"extra":1}"#).is_err());
        let named = |name: &str| {
            format!(r#"{{"programs":[{{"name":{name:?},"enabled":true,"days":[],"start_times":[],"zones":[]}}]}}"#)
        };
        assert!(Schedule::from_json(&named("Front lawn")).is_ok());
        assert!(Schedule::from_json(&named("")).is_err());
        assert!(Schedule::from_json(&named(" Padded")).is_err());
        assert!(Schedule::from_json(&named(&"x".repeat(31))).is_err());
        let five = r#""01:00","02:00","03:00","04:00","05:00""#;
        assert!(Schedule::from_json(&base(r#"{"zone":1,"minutes":10}"#, five)).is_err());
    }

    #[test]
    fn save_then_load() {
        let dir = std::env::temp_dir().join(format!("zoned-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("programs.json");
        let s = Schedule::from_json(SAMPLE).unwrap();
        s.save(&path).unwrap();
        let back = Schedule::load(&path).unwrap();
        assert_eq!(back.programs.len(), 2);
        assert_eq!(back.programs[0].start_times, vec!["04:00", "21:30"]);

        let mut bad = s.clone();
        bad.programs[0].zones[0].minutes = 0;
        assert!(bad.save(&path).is_err());
        assert_eq!(Schedule::load(&path).unwrap().programs[0].zones[0].minutes, 20, "file unchanged");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_programs_file_is_valid() {
        let text = include_str!(
            "../../br2-external/board/hobbes/rootfs-overlay/etc/sprinkler/programs.json"
        );
        let s = Schedule::from_json(text).unwrap();
        assert!(s.programs.iter().all(|p| !p.enabled), "ships disabled");
    }
}
