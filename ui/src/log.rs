//! Turns zoned's run log into the text the Log pages show.

use zoned::controller::Source;
use zoned::history::{Entry, State, ZoneRun};

use crate::{LogRow, LogZone};

/// "2026-12-21 04:05:00" → "4:05 AM"
fn time_of_day(t: &str) -> String {
    let hm = t.get(11..16).unwrap_or("");
    match hm.split_once(':').map(|(h, m)| (h.parse::<u32>(), m)) {
        Some((Ok(h), m)) => format!("{}:{m} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }),
        _ => "?".into(),
    }
}

/// "2026-12-21 04:05:00" → "Mon, Dec 21, 2026 · 4:05 AM"
pub fn when_label(t: &str) -> String {
    match jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", t) {
        Ok(dt) => format!("{} · {}", dt.strftime("%a, %b %d, %Y"), time_of_day(t)),
        Err(_) => t.to_string(),
    }
}

/// 1200 → "20:00", 5 → "0:05"
fn clock(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// A total: 12300 → "3h 25m", 750 → "12m 30s", 1200 → "20m", 45 → "45s"
pub fn total_label(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (h, m, s) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

fn title(e: &Entry) -> String {
    match &e.source {
        Source::Manual => "Manual run".into(),
        Source::Program(name) => name.clone(),
    }
}

fn ran(z: &ZoneRun) -> bool {
    matches!(z.state, State::Done | State::Stopped) && z.ran_seconds > 0
}

/// The one-line result for a whole run, and whether it needs a warning
/// color (problem) or a running one.
fn summary(e: &Entry) -> (String, bool, bool) {
    let n = e.zones.len();
    let total: u64 = e.zones.iter().map(|z| z.ran_seconds).sum();
    let ran_count = e.zones.iter().filter(|z| ran(z)).count();
    let has = |s: State| e.zones.iter().any(|z| z.state == s);
    let of_n = |k: usize| if n == 1 { String::new() } else { format!(" · {k} of {n} zones ran") };
    if let Some(note) = &e.note {
        (format!("Skipped · {note}"), true, false)
    } else if has(State::Running) || has(State::Waiting) {
        let done = e.zones.iter().filter(|z| z.state == State::Done).count();
        let text = if n == 1 { "Running now".into() } else { format!("Running · {done} of {n} done") };
        (text, false, true)
    } else if has(State::Interrupted) {
        (format!("Cut off{}", of_n(ran_count)), true, false)
    } else if has(State::Stopped) || has(State::Skipped) {
        (format!("Stopped{} · {}", of_n(ran_count), total_label(total)), true, false)
    } else if n == 1 {
        (format!("{} · {}", e.zones[0].name, total_label(total)), false, false)
    } else {
        (format!("{n} zones · {}", total_label(total)), false, false)
    }
}

pub fn row(e: &Entry) -> LogRow {
    let (summary, problem, running) = summary(e);
    LogRow {
        title: title(e).into(),
        when: when_label(&e.queued).into(),
        summary: summary.into(),
        problem,
        running,
    }
}

pub fn zone_line(z: &ZoneRun) -> LogZone {
    let started = z.started.as_deref().map(|t| format!(" · started {}", time_of_day(t))).unwrap_or_default();
    let planned = clock(z.planned_seconds);
    let (detail, outcome) = match z.state {
        State::Done => (format!("Ran {}{started}", clock(z.ran_seconds)), "Done"),
        State::Stopped => (format!("Ran {} of {planned}{started}", clock(z.ran_seconds)), "Stopped"),
        State::Skipped => (format!("Didn't run · planned {planned}"), "Skipped"),
        State::Interrupted if z.started.is_some() => {
            (format!("Power loss or restart{started} · planned {planned}"), "Cut off")
        }
        State::Interrupted => (format!("Didn't run (power loss or restart) · planned {planned}"), "Cut off"),
        State::Running => (format!("Planned {planned}{started}"), "Running"),
        State::Waiting => (format!("Planned {planned}"), "Waiting"),
    };
    LogZone {
        title: format!("Zone {} · {}", z.zone, z.name).into(),
        detail: detail.into(),
        outcome: outcome.into(),
        problem: matches!(z.state, State::Stopped | State::Skipped | State::Interrupted),
        running: z.state == State::Running,
    }
}

/// The detail page: (title, when, summary, zones).
pub fn detail(e: &Entry) -> (String, String, String, Vec<LogZone>) {
    let mut s = summary(e).0;
    if let Some(p) = e.percent {
        s += &format!(" · times at {p}%");
    }
    (title(e), when_label(&e.queued), s, e.zones.iter().map(zone_line).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(zone: u8, planned: u64, ran: u64, state: State, started: Option<&str>) -> ZoneRun {
        ZoneRun {
            zone,
            name: format!("Z{zone}"),
            planned_seconds: planned,
            ran_seconds: ran,
            started: started.map(String::from),
            state,
        }
    }

    fn entry(source: Source, zones: Vec<ZoneRun>) -> Entry {
        Entry { id: 1, source, queued: "2026-12-21 04:00:00".into(), zones, percent: None, note: None }
    }

    #[test]
    fn labels() {
        assert_eq!(when_label("2026-12-21 04:05:00"), "Mon, Dec 21, 2026 · 4:05 AM");
        assert_eq!(when_label("2027-03-05 22:00:09"), "Fri, Mar 05, 2027 · 10:00 PM");
        assert_eq!(total_label(12300), "3h 25m");
        assert_eq!(total_label(750), "12m 30s");
        assert_eq!(total_label(1200), "20m");
        assert_eq!(total_label(45), "45s");
    }

    #[test]
    fn summaries() {
        let p = || Source::Program("Weekly".into());
        let s = |e: Entry| row(&e).summary.to_string();
        let t = Some("2026-12-21 04:00:00");
        assert_eq!(s(entry(p(), vec![zone(1, 1200, 1200, State::Done, t), zone(3, 600, 600, State::Done, t)])), "2 zones · 30m");
        assert_eq!(s(entry(Source::Manual, vec![zone(1, 2, 2, State::Done, t)])), "Z1 · 2s");
        assert_eq!(
            s(entry(p(), vec![zone(1, 1200, 1200, State::Done, t), zone(3, 600, 75, State::Stopped, t), zone(4, 600, 0, State::Skipped, None)])),
            "Stopped · 2 of 3 zones ran · 21m 15s"
        );
        assert_eq!(s(entry(p(), vec![zone(1, 1200, 0, State::Interrupted, t), zone(3, 600, 0, State::Interrupted, None)])), "Cut off · 0 of 2 zones ran");
        let r = row(&entry(p(), vec![zone(1, 1200, 1200, State::Done, t), zone(3, 600, 0, State::Running, t)]));
        assert_eq!((r.summary.as_str(), r.running, r.problem), ("Running · 1 of 2 done", true, false));
        assert_eq!(row(&entry(Source::Manual, vec![])).title, "Manual run");
        let mut e = entry(p(), vec![zone(1, 1200, 0, State::Skipped, None)]);
        e.note = Some("rain delay".into());
        let r = row(&e);
        assert_eq!((r.summary.as_str(), r.problem), ("Skipped · rain delay", true));
        let mut e = entry(p(), vec![zone(1, 840, 840, State::Done, t)]);
        e.percent = Some(70);
        assert_eq!(detail(&e).2, "Z1 · 14m · times at 70%");
    }

    #[test]
    fn zone_lines() {
        let t = Some("2026-12-21 16:10:01");
        let l = zone_line(&zone(3, 600, 75, State::Stopped, t));
        assert_eq!((l.title.as_str(), l.detail.as_str(), l.outcome.as_str(), l.problem), ("Zone 3 · Z3", "Ran 1:15 of 10:00 · started 4:10 PM", "Stopped", true));
        assert_eq!(zone_line(&zone(1, 1200, 1200, State::Done, t)).detail, "Ran 20:00 · started 4:10 PM");
        assert_eq!(zone_line(&zone(4, 600, 0, State::Skipped, None)).detail, "Didn't run · planned 10:00");
    }
}
