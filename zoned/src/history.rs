//! The run log: every program run and manual run, with what each zone did.
//! Stored as JSON in /data/sprinkler/history.json, newest last, and rewritten
//! whole (temp file, fsync, rename) on each change, so a power cut leaves
//! either the old log or the new one.
//!
//! An entry is opened when its runs are queued, and its zones move through
//! waiting → running → done / stopped, or waiting → skipped. Zones still
//! waiting or running when zoned starts were cut off by a power loss or
//! restart, and are marked interrupted.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::controller::{Event, Outcome, Run, Source};
use crate::zones;
use crate::{warn, Result};

/// Oldest entries are dropped past this many.
pub const MAX_ENTRIES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Running,
    Done,
    Stopped,
    Skipped,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneRun {
    pub zone: u8,
    pub name: String,
    pub planned_seconds: u64,
    pub ran_seconds: u64,
    /// Local time the valve opened, "2026-12-21 04:00:00".
    pub started: Option<String>,
    pub state: State,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub source: Source,
    /// Local time the runs were queued, "2026-12-21 04:00:00".
    pub queued: String,
    pub zones: Vec<ZoneRun>,
    /// The seasonal adjustment the times were scaled by, if not 100%.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u32>,
    /// Why the whole run was skipped ("rain delay").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Default)]
pub struct History {
    entries: VecDeque<Entry>,
    next_id: u64,
    /// Goes up on every change, so the UI knows when to fetch the log again.
    pub rev: u64,
    path: Option<PathBuf>,
}

impl History {
    /// A log kept only in memory (for tests).
    pub fn in_memory() -> Self {
        History { next_id: 1, ..Default::default() }
    }

    /// Read the log from `path`. A missing or unreadable file starts a new
    /// log; zones left waiting or running are marked interrupted.
    pub fn load(path: &Path) -> Self {
        let entries: VecDeque<Entry> = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                warn!("{}: {e}; starting a new run log", path.display());
                VecDeque::new()
            }),
            Err(_) => VecDeque::new(),
        };
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let mut h = History { entries, next_id, rev: 1, path: Some(path.to_path_buf()) };
        if h.interrupt_unfinished() {
            h.save();
        }
        h
    }

    fn interrupt_unfinished(&mut self) -> bool {
        let mut changed = false;
        for z in self.entries.iter_mut().flat_map(|e| e.zones.iter_mut()) {
            if matches!(z.state, State::Waiting | State::Running) {
                z.state = State::Interrupted;
                changed = true;
            }
        }
        changed
    }

    /// Start an entry for runs about to be queued, and tag them with its id.
    /// `percent` is the seasonal adjustment already applied to the runs.
    pub fn open(&mut self, source: Source, runs: &mut [Run], now: &str, percent: Option<u32>) -> u64 {
        self.add(source, runs, now, percent, None)
    }

    /// Record runs that came due but weren't run, and why.
    pub fn skipped(&mut self, source: Source, runs: &mut [Run], now: &str, note: &str) -> u64 {
        self.add(source, runs, now, None, Some(note.to_string()))
    }

    fn add(&mut self, source: Source, runs: &mut [Run], now: &str, percent: Option<u32>, note: Option<String>) -> u64 {
        let state = if note.is_some() { State::Skipped } else { State::Waiting };
        let id = self.next_id;
        self.next_id += 1;
        let zones = runs
            .iter_mut()
            .map(|r| {
                r.entry = id;
                ZoneRun {
                    zone: r.zone,
                    name: zones::zone(r.zone).map_or("?", |z| z.name).to_string(),
                    planned_seconds: r.duration.as_secs(),
                    ran_seconds: 0,
                    started: None,
                    state,
                }
            })
            .collect();
        self.entries.push_back(Entry { id, source, queued: now.to_string(), zones, percent, note });
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.changed();
        id
    }

    /// Record what the controller did, and save if anything changed.
    pub fn apply(&mut self, events: &[Event], now: &str) {
        let mut changed = false;
        for ev in events {
            changed |= self.apply_one(ev, now);
        }
        if changed {
            self.changed();
        }
    }

    fn apply_one(&mut self, ev: &Event, now: &str) -> bool {
        let (entry, zone) = match *ev {
            Event::Started { entry, zone } | Event::Ended { entry, zone, .. } => (entry, zone),
        };
        let Some(e) = self.entries.iter_mut().rev().find(|e| e.id == entry) else {
            return false;
        };
        let find = |e: &Entry, state: State| e.zones.iter().position(|z| z.zone == zone && z.state == state);
        match *ev {
            Event::Started { .. } => {
                let Some(i) = find(e, State::Waiting) else { return false };
                e.zones[i].state = State::Running;
                e.zones[i].started = Some(now.to_string());
            }
            Event::Ended { ran, outcome, .. } => {
                let from = if outcome == Outcome::Skipped { State::Waiting } else { State::Running };
                let Some(i) = find(e, from) else { return false };
                let z = &mut e.zones[i];
                z.ran_seconds = seconds(ran);
                z.state = match outcome {
                    Outcome::Done => State::Done,
                    Outcome::Stopped => State::Stopped,
                    Outcome::Skipped => State::Skipped,
                };
            }
        }
        true
    }

    /// Newest first.
    pub fn entries(&self) -> Vec<&Entry> {
        self.entries.iter().rev().collect()
    }

    fn changed(&mut self) {
        self.rev += 1;
        self.save();
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, &self.entries) {
            warn!("run log not saved to {}: {e}", path.display());
        }
    }
}

/// Rounded to the nearest second.
fn seconds(d: Duration) -> u64 {
    (d.as_millis() as u64 + 500) / 1000
}

fn write_atomic(path: &Path, entries: &VecDeque<Entry>) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(serde_json::to_string(entries)?.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(zone: u8, secs: u64) -> Run {
        Run { zone, duration: Duration::from_secs(secs), source: Source::Program("Weekly".into()), entry: 0 }
    }

    fn ended(entry: u64, zone: u8, ran: u64, outcome: Outcome) -> Event {
        Event::Ended { entry, zone, ran: Duration::from_secs(ran), outcome }
    }

    fn states(h: &History) -> Vec<(u8, State, u64)> {
        h.entries()[0].zones.iter().map(|z| (z.zone, z.state, z.ran_seconds)).collect()
    }

    #[test]
    fn records_a_program_run() {
        let mut h = History::in_memory();
        let mut runs = vec![run(1, 600), run(3, 300), run(4, 300)];
        let id = h.open(Source::Program("Weekly".into()), &mut runs, "2026-12-21 04:00:00", None);
        assert!(runs.iter().all(|r| r.entry == id));
        let rev = h.rev;

        h.apply(&[Event::Started { entry: id, zone: 1 }], "2026-12-21 04:00:00");
        h.apply(&[ended(id, 1, 600, Outcome::Done), Event::Started { entry: id, zone: 3 }], "2026-12-21 04:10:01");
        h.apply(&[ended(id, 3, 125, Outcome::Stopped), ended(id, 4, 0, Outcome::Skipped)], "2026-12-21 04:12:06");

        assert!(h.rev > rev);
        assert_eq!(
            states(&h),
            vec![(1, State::Done, 600), (3, State::Stopped, 125), (4, State::Skipped, 0)]
        );
        let e = h.entries()[0];
        assert_eq!(e.zones[0].name, "South House");
        assert_eq!(e.zones[1].started.as_deref(), Some("2026-12-21 04:10:01"));
        assert_eq!(e.zones[2].started, None);
    }

    #[test]
    fn records_skipped_runs() {
        let mut h = History::in_memory();
        let mut runs = vec![run(1, 600), run(3, 300)];
        h.skipped(Source::Program("Weekly".into()), &mut runs, "2026-12-21 04:00:00", "rain delay");
        assert_eq!(states(&h), vec![(1, State::Skipped, 0), (3, State::Skipped, 0)]);
        assert_eq!(h.entries()[0].note.as_deref(), Some("rain delay"));
        // Older log files have neither field.
        let e: Entry = serde_json::from_str(
            r#"{"id":1,"source":{"kind":"manual"},"queued":"t","zones":[]}"#,
        )
        .unwrap();
        assert_eq!((e.percent, e.note), (None, None));
    }

    #[test]
    fn ignores_events_for_unknown_entries() {
        let mut h = History::in_memory();
        let rev = h.rev;
        h.apply(&[Event::Started { entry: 42, zone: 1 }], "now");
        assert_eq!(h.rev, rev);
    }

    #[test]
    fn keeps_newest_entries() {
        let mut h = History::in_memory();
        for _ in 0..MAX_ENTRIES + 5 {
            h.open(Source::Manual, &mut [run(1, 60)], "t", None);
        }
        let e = h.entries();
        assert_eq!(e.len(), MAX_ENTRIES);
        assert_eq!(e[0].id, (MAX_ENTRIES + 5) as u64, "newest first");
    }

    #[test]
    fn saves_and_marks_cut_off_runs_on_load() {
        let dir = std::env::temp_dir().join(format!("zoned-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.json");
        let _ = std::fs::remove_file(&path);

        let mut h = History::load(&path);
        let mut runs = vec![run(1, 600), run(2, 600)];
        let id = h.open(Source::Program("Weekly".into()), &mut runs, "2026-12-21 04:00:00", None);
        h.apply(&[Event::Started { entry: id, zone: 1 }], "2026-12-21 04:00:00");

        // Power cut here: zone 1 running, zone 2 waiting.
        let h = History::load(&path);
        assert_eq!(states(&h), vec![(1, State::Interrupted, 0), (2, State::Interrupted, 0)]);
        let mut h = History::load(&path);
        assert_eq!(h.open(Source::Manual, &mut [run(3, 60)], "t", None), id + 1, "ids keep counting");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
