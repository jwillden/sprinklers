use std::time::Duration;

/// A sprinkler zone and the GPIO line (BCM numbering) that drives its relay.
/// The relay board is high-trigger: line active (high) means the valve is open.
#[derive(Debug)]
pub struct Zone {
    pub number: u8,
    pub name: &'static str,
    pub gpio: u32,
}

/// Pin map from PLAN.md, checked relay by relay on 2026-12-21.
/// Zone 5 is unused and has no GPIO line.
pub const ZONES: &[Zone] = &[
    Zone { number: 1, name: "South House", gpio: 7 },
    Zone { number: 2, name: "South Property Line", gpio: 12 },
    Zone { number: 3, name: "Park Strip", gpio: 20 },
    Zone { number: 4, name: "Back House", gpio: 21 },
    Zone { number: 6, name: "North House", gpio: 6 },
    Zone { number: 7, name: "North Property Line", gpio: 13 },
    Zone { number: 8, name: "East Fence", gpio: 19 },
];

/// Hard ceiling on any single run, whatever the UI or a program asks for
/// (safety rule 2). Longer requests are cut to this.
pub const MAX_RUN: Duration = Duration::from_secs(60 * 60);

/// Pause between one valve closing and the next one opening.
pub const ZONE_GAP: Duration = Duration::from_secs(1);

pub fn zone(number: u8) -> Option<&'static Zone> {
    ZONES.iter().find(|z| z.number == number)
}
