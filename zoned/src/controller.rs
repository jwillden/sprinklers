//! Runs zones one at a time from a queue, with every run capped at MAX_RUN.
//! All timing uses `Instant` (CLOCK_MONOTONIC), so a wall-clock jump can never
//! stretch a run (safety rule 5).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::relays::Relays;
use crate::zones::{self, MAX_RUN, ZONE_GAP};
use crate::{info, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "program", rename_all = "lowercase")]
pub enum Source {
    Manual,
    Program(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub zone: u8,
    pub duration: Duration,
    pub source: Source,
    /// The run-log entry this run belongs to (see history.rs); 0 = none.
    pub entry: u64,
}

/// How a zone's run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Ran its full time.
    Done,
    /// Turned off early (Stop, or replaced by a manual run).
    Stopped,
    /// Cleared from the queue before its turn.
    Skipped,
}

/// What the controller did, for the run log. Collect with take_events().
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Started { entry: u64, zone: u8 },
    Ended { entry: u64, zone: u8, ran: Duration, outcome: Outcome },
}

#[derive(Debug, Serialize)]
pub struct RunStatus {
    pub zone: u8,
    pub name: &'static str,
    pub source: Source,
    pub seconds: u64,
    pub remaining_seconds: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub active: Option<RunStatus>,
    pub queue: Vec<RunStatus>,
}

struct Active {
    run: Run,
    started: Instant,
    ends: Instant,
}

pub struct Controller<R: Relays> {
    relays: R,
    active: Option<Active>,
    queue: VecDeque<Run>,
    /// No zone may start before this (the gap after the last one closed).
    not_before: Instant,
    events: Vec<Event>,
}

/// Check a requested run and cut its duration to MAX_RUN.
pub fn validate(zone: u8, duration: Duration) -> Result<Duration> {
    zones::zone(zone).ok_or_else(|| format!("no such zone {zone}"))?;
    if duration.is_zero() {
        return Err("duration must be more than zero".into());
    }
    Ok(duration.min(MAX_RUN))
}

impl<R: Relays> Controller<R> {
    pub fn new(mut relays: R, now: Instant) -> Result<Self> {
        relays.set_active(None)?;
        Ok(Controller { relays, active: None, queue: VecDeque::new(), not_before: now, events: Vec::new() })
    }

    /// Manual run: stop whatever is running or queued, then run this zone.
    pub fn run_now(&mut self, mut run: Run, now: Instant) -> Result<()> {
        run.duration = validate(run.zone, run.duration)?;
        self.stop_all(now)?;
        self.queue.push_back(run);
        self.tick(now)
    }

    /// Add a run to the end of the queue (scheduled programs).
    pub fn enqueue(&mut self, mut run: Run) -> Result<()> {
        run.duration = validate(run.zone, run.duration)?;
        self.queue.push_back(run);
        Ok(())
    }

    /// Turn everything off and clear the queue.
    pub fn stop_all(&mut self, now: Instant) -> Result<()> {
        let result = self.relays.set_active(None);
        if let Some(a) = self.active.take() {
            info!("zone {} off (stopped)", a.run.zone);
            self.not_before = now + ZONE_GAP;
            self.events.push(Event::Ended {
                entry: a.run.entry,
                zone: a.run.zone,
                ran: now.saturating_duration_since(a.started).min(a.run.duration),
                outcome: Outcome::Stopped,
            });
        }
        for run in self.queue.drain(..) {
            self.events.push(Event::Ended {
                entry: run.entry,
                zone: run.zone,
                ran: Duration::ZERO,
                outcome: Outcome::Skipped,
            });
        }
        result
    }

    /// Everything that happened since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Advance: end a finished run, then start the next one after the gap.
    pub fn tick(&mut self, now: Instant) -> Result<()> {
        if let Some(a) = &self.active {
            if now >= a.ends {
                info!("zone {} off (done)", a.run.zone);
                self.events.push(Event::Ended {
                    entry: a.run.entry,
                    zone: a.run.zone,
                    ran: a.run.duration,
                    outcome: Outcome::Done,
                });
                self.active = None;
                self.relays.set_active(None)?;
                self.not_before = now + ZONE_GAP;
            }
        }
        if self.active.is_none() && now >= self.not_before {
            if let Some(run) = self.queue.pop_front() {
                self.relays.set_active(Some(run.zone))?;
                info!("zone {} on for {}s ({:?})", run.zone, run.duration.as_secs(), run.source);
                self.events.push(Event::Started { entry: run.entry, zone: run.zone });
                let ends = now + run.duration;
                self.active = Some(Active { run, started: now, ends });
            }
        }
        Ok(())
    }

    pub fn active_zone(&self) -> Option<u8> {
        self.active.as_ref().map(|a| a.run.zone)
    }

    pub fn status(&self, now: Instant) -> Status {
        let describe = |run: &Run, remaining: Option<Duration>| RunStatus {
            zone: run.zone,
            name: zones::zone(run.zone).map_or("?", |z| z.name),
            source: run.source.clone(),
            seconds: run.duration.as_secs(),
            remaining_seconds: remaining.map(|d| d.as_secs()),
        };
        Status {
            active: self
                .active
                .as_ref()
                .map(|a| describe(&a.run, Some(a.ends.saturating_duration_since(now)))),
            queue: self.queue.iter().map(|r| describe(r, None)).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every relay state it is asked for.
    #[derive(Default)]
    struct Fake {
        history: Vec<Option<u8>>,
    }
    impl Relays for Fake {
        fn set_active(&mut self, zone: Option<u8>) -> Result<()> {
            self.history.push(zone);
            Ok(())
        }
    }

    fn run(zone: u8, secs: u64) -> Run {
        Run { zone, duration: Duration::from_secs(secs), source: Source::Manual, entry: u64::from(zone) }
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn starts_with_everything_off() {
        let c = Controller::new(Fake::default(), Instant::now()).unwrap();
        assert_eq!(c.relays.history, vec![None]);
        assert_eq!(c.active_zone(), None);
    }

    #[test]
    fn runs_queue_in_order_with_gap() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        c.enqueue(run(1, 10)).unwrap();
        c.enqueue(run(3, 5)).unwrap();
        c.tick(t0).unwrap();
        assert_eq!(c.active_zone(), Some(1));
        c.tick(t0 + secs(9)).unwrap();
        assert_eq!(c.active_zone(), Some(1));
        c.tick(t0 + secs(10)).unwrap();
        assert_eq!(c.active_zone(), None, "gap before next zone");
        c.tick(t0 + secs(11)).unwrap();
        assert_eq!(c.active_zone(), Some(3));
        c.tick(t0 + secs(16)).unwrap();
        assert_eq!(c.active_zone(), None);
        assert_eq!(c.relays.history, vec![None, Some(1), None, Some(3), None]);
    }

    #[test]
    fn caps_run_time() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        c.run_now(run(2, 10 * 3600), t0).unwrap();
        assert_eq!(c.status(t0).active.unwrap().seconds, MAX_RUN.as_secs());
        c.tick(t0 + MAX_RUN).unwrap();
        assert_eq!(c.active_zone(), None);
    }

    #[test]
    fn rejects_bad_zone_and_zero_duration() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        assert!(c.run_now(run(5, 60), t0).is_err(), "zone 5 is unused");
        assert!(c.run_now(run(9, 60), t0).is_err());
        assert!(c.enqueue(run(1, 0)).is_err());
        assert_eq!(c.relays.history, vec![None]);
    }

    #[test]
    fn manual_run_replaces_current_run_and_queue() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        c.enqueue(run(1, 60)).unwrap();
        c.enqueue(run(2, 60)).unwrap();
        c.tick(t0).unwrap();
        c.run_now(run(4, 30), t0 + secs(5)).unwrap();
        assert_eq!(c.active_zone(), None, "waits for the gap");
        c.tick(t0 + secs(6)).unwrap();
        assert_eq!(c.active_zone(), Some(4));
        assert!(c.status(t0).queue.is_empty());
    }

    #[test]
    fn reports_events_for_the_run_log() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        c.enqueue(run(1, 10)).unwrap();
        c.enqueue(run(2, 60)).unwrap();
        c.enqueue(run(3, 60)).unwrap();
        c.tick(t0).unwrap();
        c.tick(t0 + secs(10)).unwrap();
        c.tick(t0 + secs(11)).unwrap();
        c.stop_all(t0 + secs(31)).unwrap();
        let ended = |zone, ran, outcome| Event::Ended { entry: u64::from(zone), zone, ran: secs(ran), outcome };
        assert_eq!(
            c.take_events(),
            vec![
                Event::Started { entry: 1, zone: 1 },
                ended(1, 10, Outcome::Done),
                Event::Started { entry: 2, zone: 2 },
                ended(2, 20, Outcome::Stopped),
                ended(3, 0, Outcome::Skipped),
            ]
        );
        assert!(c.take_events().is_empty());
    }

    #[test]
    fn stop_turns_everything_off() {
        let t0 = Instant::now();
        let mut c = Controller::new(Fake::default(), t0).unwrap();
        c.enqueue(run(1, 60)).unwrap();
        c.enqueue(run(2, 60)).unwrap();
        c.tick(t0).unwrap();
        c.stop_all(t0 + secs(1)).unwrap();
        c.tick(t0 + secs(100)).unwrap();
        assert_eq!(c.active_zone(), None);
        assert_eq!(c.relays.history.last(), Some(&None));
    }
}
