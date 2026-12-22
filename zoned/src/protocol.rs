//! Requests on the control socket: one JSON object per line, answered with
//! one JSON object per line that always has "ok": true or false.
//!
//! {"cmd":"status"}
//! {"cmd":"run","zone":3,"seconds":600}   stop anything running, run zone 3
//! {"cmd":"stop"}                         everything off, queue cleared
//! {"cmd":"reload"}                       re-read programs.json
//! {"cmd":"save_programs","programs":[...]}  check, save and use these programs
//! {"cmd":"history"}                      status, plus the run log (newest first)
//! {"cmd":"set_rain_delay","days":2}      skip scheduled runs for 2 days (0 = off)
//! {"cmd":"set_seasonal","percent":70}    scale program run times to 70%

use serde::{Deserialize, Serialize};

use crate::schedule::Program;

pub const SOCKET: &str = "/run/zoned.sock";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Run { zone: u8, seconds: u64 },
    Stop,
    Reload,
    SavePrograms { programs: Vec<Program> },
    History,
    SetRainDelay { days: u32 },
    SetSeasonal { percent: u32 },
}
