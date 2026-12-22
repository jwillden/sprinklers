//! Program list summaries and the editor's working copy of a program.

use zoned::schedule::{parse_hhmm, Day, Program, ProgramZone};
use zoned::zones::{MAX_RUN, ZONES};

pub const DAYS: [(Day, &str); 7] = [
    (Day::Mon, "Mon"),
    (Day::Tue, "Tue"),
    (Day::Wed, "Wed"),
    (Day::Thu, "Thu"),
    (Day::Fri, "Fri"),
    (Day::Sat, "Sat"),
    (Day::Sun, "Sun"),
];

pub const MAX_TIMES: usize = 4;
pub const MAX_MINUTES: u32 = (MAX_RUN.as_secs() / 60) as u32;

/// 240 → "4:00 AM"
pub fn time_label(minutes: u16) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    format!("{h12}:{m:02} {}", if h < 12 { "AM" } else { "PM" })
}

/// 205 → "3 h 25 min"
pub fn minutes_label(total: u32) -> String {
    match (total / 60, total % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02} min"),
    }
}

/// "Mon, Thu · 4:00 AM · 7 zones, 3 h 25 min"
pub fn summary(p: &Program) -> String {
    let days = if p.days.is_empty() {
        "No days".to_string()
    } else if DAYS.iter().all(|(d, _)| p.days.contains(d)) {
        "Every day".to_string()
    } else {
        DAYS.iter()
            .filter(|(d, _)| p.days.contains(d))
            .map(|(_, label)| *label)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut starts: Vec<u16> = p.start_times.iter().filter_map(|t| parse_hhmm(t).ok()).collect();
    starts.sort_unstable();
    let times = if starts.is_empty() {
        "no start time".to_string()
    } else {
        starts.iter().map(|&m| time_label(m)).collect::<Vec<_>>().join(", ")
    };
    let total: u32 = p.zones.iter().map(|z| z.minutes).sum();
    let zones = match p.zones.len() {
        0 => "no zones".to_string(),
        1 => format!("1 zone, {}", minutes_label(total)),
        n => format!("{n} zones, {}", minutes_label(total)),
    };
    format!("{days} · {times} · {zones}")
}

/// The program being edited. Zones are shown in zone order, one row each,
/// with 0 minutes meaning "skip".
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// Which program this replaces, or None for a new one.
    pub index: Option<usize>,
    pub name: String,
    pub enabled: bool,
    pub days: [bool; 7],
    /// Minutes after midnight, sorted, no repeats.
    pub times: Vec<u16>,
    /// Minutes per zone, in ZONES order.
    pub minutes: Vec<u32>,
}

impl Edit {
    pub fn open(index: usize, p: &Program) -> Self {
        let mut times: Vec<u16> = p.start_times.iter().filter_map(|t| parse_hhmm(t).ok()).collect();
        times.sort_unstable();
        times.dedup();
        Edit {
            index: Some(index),
            name: p.name.clone(),
            enabled: p.enabled,
            days: DAYS.map(|(d, _)| p.days.contains(&d)),
            times,
            minutes: ZONES
                .iter()
                .map(|z| p.zones.iter().find(|pz| pz.zone == z.number).map_or(0, |pz| pz.minutes))
                .collect(),
        }
    }

    /// A new, empty program with the first free "Program N" name.
    pub fn new(existing: &[Program]) -> Self {
        let name = (1..)
            .map(|n| format!("Program {n}"))
            .find(|name| existing.iter().all(|p| &p.name != name))
            .expect("a free name");
        Edit {
            index: None,
            name,
            enabled: true,
            days: [false; 7],
            times: Vec::new(),
            minutes: vec![0; ZONES.len()],
        }
    }

    pub fn toggle_day(&mut self, i: usize) {
        if let Some(d) = self.days.get_mut(i) {
            *d = !*d;
        }
    }

    pub fn add_time(&mut self, minutes: u16) {
        if minutes < 24 * 60 && self.times.len() < MAX_TIMES && !self.times.contains(&minutes) {
            self.times.push(minutes);
            self.times.sort_unstable();
        }
    }

    pub fn remove_time(&mut self, i: usize) {
        if i < self.times.len() {
            self.times.remove(i);
        }
    }

    pub fn zone_step(&mut self, row: usize, delta: i32) {
        if let Some(m) = self.minutes.get_mut(row) {
            *m = (*m as i32 + delta).clamp(0, MAX_MINUTES as i32) as u32;
        }
    }

    pub fn total_minutes(&self) -> u32 {
        self.minutes.iter().sum()
    }

    pub fn to_program(&self) -> Program {
        Program {
            name: self.name.clone(),
            enabled: self.enabled,
            days: DAYS.iter().zip(self.days).filter(|(_, on)| *on).map(|((d, _), _)| *d).collect(),
            start_times: self.times.iter().map(|m| format!("{:02}:{:02}", m / 60, m % 60)).collect(),
            zones: ZONES
                .iter()
                .zip(&self.minutes)
                .filter(|(_, &m)| m > 0)
                .map(|(z, &minutes)| ProgramZone { zone: z.number, minutes })
                .collect(),
        }
    }

    /// The whole program list with this edit applied.
    pub fn apply(&self, programs: &[Program]) -> Vec<Program> {
        let mut out = programs.to_vec();
        match self.index {
            Some(i) if i < out.len() => out[i] = self.to_program(),
            _ => out.push(self.to_program()),
        }
        out
    }

    /// The whole program list with this program removed.
    pub fn delete(&self, programs: &[Program]) -> Vec<Program> {
        let mut out = programs.to_vec();
        if let Some(i) = self.index.filter(|&i| i < out.len()) {
            out.remove(i);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoned::schedule::Schedule;

    fn weekly() -> Program {
        Program {
            name: "Weekly".into(),
            enabled: true,
            days: vec![Day::Mon, Day::Thu],
            start_times: vec!["21:30".into(), "04:00".into()],
            zones: vec![ProgramZone { zone: 3, minutes: 30 }, ProgramZone { zone: 1, minutes: 20 }],
        }
    }

    #[test]
    fn labels() {
        assert_eq!(time_label(240), "4:00 AM");
        assert_eq!(time_label(0), "12:00 AM");
        assert_eq!(time_label(12 * 60 + 5), "12:05 PM");
        assert_eq!(time_label(22 * 60), "10:00 PM");
        assert_eq!(minutes_label(205), "3 h 25 min");
        assert_eq!(minutes_label(120), "2 h");
        assert_eq!(minutes_label(45), "45 min");
    }

    #[test]
    fn summaries() {
        assert_eq!(summary(&weekly()), "Mon, Thu · 4:00 AM, 9:30 PM · 2 zones, 50 min");
        let mut p = weekly();
        p.days = DAYS.iter().map(|(d, _)| *d).collect();
        p.start_times.clear();
        p.zones.truncate(1);
        assert_eq!(summary(&p), "Every day · no start time · 1 zone, 30 min");
    }

    #[test]
    fn edit_round_trip_sorts_zones_and_times() {
        let e = Edit::open(0, &weekly());
        assert_eq!(e.days, [true, false, false, true, false, false, false]);
        assert_eq!(e.times, vec![240, 21 * 60 + 30]);
        assert_eq!(e.minutes, vec![20, 0, 30, 0, 0, 0, 0]);
        let p = e.to_program();
        assert_eq!(p.start_times, vec!["04:00", "21:30"]);
        assert_eq!(p.zones.iter().map(|z| z.zone).collect::<Vec<_>>(), vec![1, 3]);
        Schedule { programs: vec![p] }.validate().unwrap();
    }

    #[test]
    fn editing() {
        let mut e = Edit::new(&[weekly()]);
        assert_eq!(e.name, "Program 1");
        e.toggle_day(6);
        assert!(e.days[6]);
        for t in [600, 60, 600, 120, 180, 240] {
            e.add_time(t);
        }
        assert_eq!(e.times, vec![60, 120, 180, 600], "sorted, no repeats, at most 4");
        e.remove_time(0);
        assert_eq!(e.times, vec![120, 180, 600]);
        e.zone_step(0, -1);
        assert_eq!(e.minutes[0], 0, "not below 0");
        for _ in 0..100 {
            e.zone_step(1, 1);
        }
        assert_eq!(e.minutes[1], MAX_MINUTES, "not above the cap");
        Schedule { programs: vec![e.to_program()] }.validate().unwrap();
    }

    #[test]
    fn new_name_skips_taken_ones() {
        let mut taken = weekly();
        taken.name = "Program 1".into();
        assert_eq!(Edit::new(&[taken]).name, "Program 2");
    }

    #[test]
    fn apply_and_delete() {
        let list = vec![weekly()];
        let mut e = Edit::open(0, &list[0]);
        e.enabled = false;
        assert!(!e.apply(&list)[0].enabled);
        assert_eq!(Edit::new(&list).apply(&list).len(), 2);
        assert!(e.delete(&list).is_empty());
        assert_eq!(Edit::new(&list).delete(&list).len(), 1, "deleting a new program changes nothing");
    }
}
