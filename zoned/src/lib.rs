//! Zone daemon for hobbes. See PLAN.md, "Safety requirements", for the rules
//! this code enforces.

pub mod controller;
pub mod history;
pub mod log;
pub mod pin;
pub mod protocol;
pub mod relays;
pub mod schedule;
pub mod settings;
pub mod timesync;
pub mod watchdog;
pub mod zones;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
