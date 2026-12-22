//! zoned: the only program that switches hobbes's relays.
//!
//! Start-up order matters: claim the relay lines (all off) first, then arm
//! the watchdog, then open the control socket. Any relay error is fatal: the
//! process exits without disarming the watchdog, so the board resets and
//! config.txt holds every relay off.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use signal_hook::consts::{SIGINT, SIGTERM};

use zoned::controller::{self, Controller, Run, Source};
use zoned::history::History;
use zoned::protocol::{Request, SOCKET};
use zoned::relays::GpioRelays;
use zoned::schedule::{Schedule, Scheduler};
use zoned::settings::Settings;
use zoned::watchdog::Watchdog;
use zoned::zones::{MAX_RUN, ZONES};
use zoned::{error, info, timesync, warn, Result};

const CHIP: &str = "/dev/gpiochip0";
const WATCHDOG: &str = "/dev/watchdog";
/// The BCM2835 watchdog's maximum is about 15 s.
const WATCHDOG_TIMEOUT_SECS: libc::c_int = 15;
const PROGRAMS: &str = "/data/sprinkler/programs.json";
const HISTORY: &str = "/data/sprinkler/history.json";
const SETTINGS: &str = "/data/sprinkler/settings.json";
const TICK: Duration = Duration::from_millis(200);

struct Daemon {
    ctl: Controller<GpioRelays>,
    schedule: Schedule,
    scheduler: Scheduler,
    history: History,
    settings: Settings,
    synced: bool,
    /// A relay error seen while handling a request; ends the main loop.
    fatal: Option<zoned::Error>,
}

fn main() {
    zoned::log::init();
    if let Err(e) = run() {
        error!("fatal: {e}");
        std::process::exit(1);
    }
}

fn load_schedule() -> Schedule {
    match Schedule::load(Path::new(PROGRAMS)) {
        Ok(s) => {
            info!("loaded {} programs from {PROGRAMS}", s.programs.len());
            s
        }
        Err(e) => {
            error!("{PROGRAMS}: {e}. No scheduled runs until it's fixed and reloaded.");
            Schedule::default()
        }
    }
}

fn run() -> Result<()> {
    let relays = GpioRelays::open(CHIP)?;
    let mut d = Daemon {
        ctl: Controller::new(relays, Instant::now())?,
        schedule: load_schedule(),
        scheduler: Scheduler::new(),
        history: History::load(Path::new(HISTORY)),
        settings: Settings::load(Path::new(SETTINGS)),
        synced: false,
        fatal: None,
    };
    let mut wd = Watchdog::open(WATCHDOG, WATCHDOG_TIMEOUT_SECS)?;

    let _ = std::fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET)?;
    listener.set_nonblocking(true)?;

    let term = Arc::new(AtomicBool::new(false));
    for sig in [SIGTERM, SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&term))?;
    }
    let tz = jiff::tz::TimeZone::system();
    info!("started; time zone {}", tz.iana_name().unwrap_or("unknown (using UTC)"));

    while !term.load(Ordering::Relaxed) {
        wd.feed()?;
        let now = Instant::now();

        loop {
            match listener.accept() {
                Ok((stream, _)) => handle_client(&mut d, stream, now),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!("accept: {e}");
                    break;
                }
            }
        }
        if let Some(e) = d.fatal.take() {
            return Err(e);
        }

        let synced = timesync::kernel_clock_synced();
        if synced != d.synced {
            info!("{}", if synced { "clock synced: schedules active" } else { "clock not synced: schedules paused" });
            d.synced = synced;
        }
        if synced {
            let t = jiff::Zoned::now();
            let minute = t.hour() as u16 * 60 + t.minute() as u16;
            let date = (t.year(), t.month(), t.day());
            let mut due = d.scheduler.due(&d.schedule, date, t.weekday(), minute);
            due.retain(|r| match controller::validate(r.zone, r.duration) {
                Ok(_) => true,
                Err(e) => {
                    warn!("scheduled run skipped: {e}");
                    false
                }
            });
            // One run-log entry per program.
            let rain_delay = d.settings.rain_delay_at(t.timestamp().as_second()).is_some();
            let percent = d.settings.seasonal_percent;
            while !due.is_empty() {
                let source = due[0].source.clone();
                let n = due.iter().take_while(|r| r.source == source).count();
                let mut runs: Vec<Run> = due.drain(..n).collect();
                if rain_delay {
                    info!("{source:?}: skipped (rain delay)");
                    d.history.skipped(source, &mut runs, &local_now(), "rain delay");
                    continue;
                }
                for r in &mut runs {
                    r.duration = d.settings.scale(r.duration).clamp(Duration::from_secs(1), MAX_RUN);
                }
                d.history.open(source, &mut runs, &local_now(), (percent != 100).then_some(percent));
                for run in runs {
                    d.ctl.enqueue(run)?;
                }
            }
        }

        d.ctl.tick(now)?;
        log_events(&mut d);
        thread::sleep(TICK);
    }

    info!("stopping: turning every zone off");
    d.ctl.stop_all(Instant::now())?;
    log_events(&mut d);
    drop(d);
    wd.disarm();
    let _ = std::fs::remove_file(SOCKET);
    Ok(())
}

fn handle_client(d: &mut Daemon, stream: UnixStream, now: Instant) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let mut line = String::new();
    match BufReader::new(&stream).read_line(&mut line) {
        Ok(0) => return,
        Ok(_) => {}
        Err(e) => {
            warn!("client read: {e}");
            return;
        }
    }
    let reply = match serde_json::from_str::<Request>(&line) {
        Ok(req) => handle(d, req, now),
        Err(e) => json!({ "ok": false, "error": format!("bad request: {e}") }),
    };
    let _ = writeln!(&stream, "{reply}");
}

fn handle(d: &mut Daemon, req: Request, now: Instant) -> Value {
    let reply: std::result::Result<Value, String> = match req {
        Request::Status => Ok(status(d, now)),
        Request::Run { zone, seconds } => {
            match controller::validate(zone, Duration::from_secs(seconds)) {
                Err(e) => Err(e.to_string()),
                Ok(duration) => {
                    info!("manual run requested: zone {zone}, {}s", duration.as_secs());
                    let mut runs = [Run { zone, duration, source: Source::Manual, entry: 0 }];
                    // Log what this replaces first, so the log reads in order.
                    let _ = d.ctl.stop_all(now);
                    log_events(d);
                    d.history.open(Source::Manual, &mut runs, &local_now(), None);
                    let [run] = runs;
                    match d.ctl.run_now(run, now) {
                        Ok(()) => Ok(status(d, now)),
                        Err(e) => {
                            let msg = e.to_string();
                            d.fatal = Some(e);
                            Err(msg)
                        }
                    }
                }
            }
        }
        Request::History => {
            let mut v = status(d, now);
            v["history"] = json!(d.history.entries());
            Ok(v)
        }
        Request::SetRainDelay { days } => {
            let mut s = d.settings.clone();
            let unix_now = jiff::Timestamp::now().as_second();
            match s.set_rain_delay(days, unix_now).and_then(|()| s.save(Path::new(SETTINGS))) {
                Ok(()) => {
                    info!("rain delay {}", if days == 0 { "off".to_string() } else { format!("{days} days") });
                    d.settings = s;
                    Ok(status(d, now))
                }
                Err(e) => Err(format!("rain delay not set: {e}")),
            }
        }
        Request::SetSeasonal { percent } => {
            let mut s = d.settings.clone();
            match s.set_seasonal(percent).and_then(|()| s.save(Path::new(SETTINGS))) {
                Ok(()) => {
                    info!("seasonal adjustment {percent}%");
                    d.settings = s;
                    Ok(status(d, now))
                }
                Err(e) => Err(format!("seasonal adjustment not set: {e}")),
            }
        }
        Request::Stop => {
            info!("stop requested");
            match d.ctl.stop_all(now) {
                Ok(()) => Ok(status(d, now)),
                Err(e) => {
                    let msg = e.to_string();
                    d.fatal = Some(e);
                    Err(msg)
                }
            }
        }
        Request::SavePrograms { programs } => {
            let schedule = Schedule { programs };
            match schedule.save(Path::new(PROGRAMS)) {
                Ok(()) => {
                    info!("saved {} programs", schedule.programs.len());
                    d.schedule = schedule;
                    Ok(status(d, now))
                }
                Err(e) => Err(format!("programs not saved: {e}")),
            }
        }
        Request::Reload => match Schedule::load(Path::new(PROGRAMS)) {
            Ok(s) => {
                info!("reloaded {} programs", s.programs.len());
                d.schedule = s;
                Ok(status(d, now))
            }
            Err(e) => Err(format!("{PROGRAMS}: {e} (kept the previous programs)")),
        },
    };
    match reply {
        Ok(mut v) => {
            v["ok"] = true.into();
            v
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// "2026-12-21 04:00:00", local time.
fn local_now() -> String {
    jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string()
}

/// Copy what the controller did into the run log.
fn log_events(d: &mut Daemon) {
    let events = d.ctl.take_events();
    if !events.is_empty() {
        d.history.apply(&events, &local_now());
    }
}

fn status(d: &Daemon, now: Instant) -> Value {
    let rain_delay_until = d.settings.rain_delay_at(jiff::Timestamp::now().as_second()).and_then(|ts| {
        let t = jiff::Timestamp::from_second(ts).ok()?;
        Some(t.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S").to_string())
    });
    json!({
        "history_rev": d.history.rev,
        "seasonal_percent": d.settings.seasonal_percent,
        "rain_delay_until": rain_delay_until,
        "time_synced": d.synced,
        "local_time": jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S %Z").to_string(),
        "zones": ZONES.iter().map(|z| json!({ "zone": z.number, "name": z.name })).collect::<Vec<_>>(),
        "running": d.ctl.status(now),
        "programs": d.schedule.programs,
    })
}
