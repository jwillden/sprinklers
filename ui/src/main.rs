//! zoneui: the touchscreen UI. It only asks zoned to do things; it never
//! touches the relays, so a UI crash can't leave a valve open.
//!
//! Slint draws with its software renderer into a buffer in memory, which is
//! copied to the framebuffer. Touch comes from evdev. No display server.

mod client;
mod fb;
mod log;
mod programs;
mod touch;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use serde_json::Value;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel, SoftwareRenderer, TargetPixel,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, Model, PhysicalSize, VecModel};
use zoned::history::Entry;
use zoned::protocol::Request;
use zoned::schedule::Program;
use zoned::zones::ZONES;

use client::Reply;
use fb::{Bgrx, ConsoleGraphics, Framebuffer};
use programs::{Edit, DAYS};
use touch::{Phase, Touch, TouchDevice};

slint::include_modules!();

/// Each zone's last manual run time, so its pop-up reopens with it.
const LAST_RUN_FILE: &str = "/data/sprinkler/ui-last-run.json";

/// UI settings: {"screensaver_minutes": 5}.
const SETTINGS_FILE: &str = "/data/sprinkler/ui-settings.json";

/// Minutes without a touch before the clock shows, unless set otherwise.
const DEFAULT_SAVER_MINUTES: i32 = 5;

/// How long an error message stays in the status bar.
const MESSAGE_TIME: Duration = Duration::from_secs(6);

struct Hobbes {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for Hobbes {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Everything the main loop waits for.
enum Event {
    Touch(Touch),
    Zoned(Reply),
}

/// The in-memory frame, in the framebuffer's pixel format.
enum Pixels {
    Rgb565(Vec<Rgb565Pixel>),
    Bgrx(Vec<Bgrx>),
}

fn draw<T: TargetPixel>(renderer: &SoftwareRenderer, pixels: &mut [T], fb: &mut Framebuffer) {
    let dirty = renderer.render(pixels, fb.width);
    // Copy only the rows that changed.
    let (o, s) = (dirty.bounding_box_origin(), dirty.bounding_box_size());
    let y0 = o.y.max(0) as usize;
    let y1 = (o.y + s.height as i32).max(0) as usize;
    fb.show_rows(pixels, y0, y1);
}

/// "2026-12-21 20:48:09 MST" → "8:48 PM"
fn clock_text(local_time: &str) -> String {
    let hm = local_time.get(11..16).unwrap_or("");
    let (h, m) = hm.split_once(':').unwrap_or(("", ""));
    match h.parse::<u32>() {
        Ok(h) => format!("{}:{m} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }),
        Err(_) => "--:--".into(),
    }
}

/// The screen saver's two lines: ("Monday, Dec 21, 2026", "9:42 PM").
fn saver_text(t: &jiff::civil::DateTime) -> (String, String) {
    let date = t.strftime("%A, %b %d, %Y").to_string();
    let h = t.hour();
    let time = format!(
        "{}:{:02} {}",
        if h % 12 == 0 { 12 } else { h % 12 },
        t.minute(),
        if h < 12 { "AM" } else { "PM" }
    );
    (date, time)
}

/// 272 → "4:32"
fn mm_ss(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Show zoned's status on screen.
fn show_status(app: &AppWindow, zones: &VecModel<ZoneTile>, v: &Value) {
    app.set_connected(true);
    app.set_synced(v["time_synced"].as_bool().unwrap_or(false));
    app.set_clock(clock_text(v["local_time"].as_str().unwrap_or("")).into());
    app.set_rain_delay(v["rain_delay_until"].as_str().map(log::when_label).unwrap_or_default().into());
    app.set_seasonal_percent(v["seasonal_percent"].as_i64().unwrap_or(100) as i32);

    let active = &v["running"]["active"];
    let active_zone = active["zone"].as_i64().unwrap_or(0) as i32;
    app.set_active_zone(active_zone);
    app.set_active_name(active["name"].as_str().unwrap_or("").into());
    app.set_remaining(mm_ss(active["remaining_seconds"].as_u64().unwrap_or(0)).into());
    app.set_active_source(
        match active["source"]["kind"].as_str() {
            Some("program") => active["source"]["program"].as_str().unwrap_or("program").to_string(),
            _ => "manual run".to_string(),
        }
        .into(),
    );

    let queued: Vec<i64> = v["running"]["queue"]
        .as_array()
        .map(|q| q.iter().filter_map(|r| r["zone"].as_i64()).collect())
        .unwrap_or_default();
    let tiles: Vec<ZoneTile> = v["zones"]
        .as_array()
        .map(|zs| {
            zs.iter()
                .map(|z| {
                    let number = z["zone"].as_i64().unwrap_or(0);
                    ZoneTile {
                        number: number as i32,
                        name: z["name"].as_str().unwrap_or("?").into(),
                        running: number as i32 == active_zone,
                        queued: queued.contains(&number),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    // Update rows in place so Slint only redraws tiles that changed.
    if zones.row_count() != tiles.len() {
        zones.set_vec(tiles);
    } else {
        for (i, t) in tiles.into_iter().enumerate() {
            if zones.row_data(i).as_ref() != Some(&t) {
                zones.set_row_data(i, t);
            }
        }
    }
}

/// Show the program list, if it changed since last time.
fn show_programs(rows: &VecModel<ProgramRow>, programs: &RefCell<Vec<Program>>, v: &Value) {
    let Ok(list) = serde_json::from_value::<Vec<Program>>(v["programs"].clone()) else {
        return;
    };
    let new_rows: Vec<ProgramRow> = list
        .iter()
        .map(|p| ProgramRow {
            name: p.name.as_str().into(),
            enabled: p.enabled,
            summary: programs::summary(p).into(),
        })
        .collect();
    if rows.iter().ne(new_rows.iter().cloned()) {
        rows.set_vec(new_rows);
    }
    *programs.borrow_mut() = list;
}

/// Show the program being edited.
fn show_edit(app: &AppWindow, e: &Edit) {
    app.set_edit_name(e.name.as_str().into());
    app.set_edit_is_new(e.index.is_none());
    app.set_edit_enabled(e.enabled);
    let days: Vec<DayToggle> = DAYS
        .iter()
        .zip(e.days)
        .map(|((_, label), on)| DayToggle { label: (*label).into(), on })
        .collect();
    app.set_edit_days(Rc::new(VecModel::from(days)).into());
    let times: Vec<slint::SharedString> = e.times.iter().map(|&m| programs::time_label(m).into()).collect();
    app.set_edit_times(Rc::new(VecModel::from(times)).into());
    let zones: Vec<ZoneMinutes> = ZONES
        .iter()
        .zip(&e.minutes)
        .map(|(z, &m)| ZoneMinutes { number: z.number.into(), name: z.name.into(), minutes: m as i32 })
        .collect();
    app.set_edit_zones(Rc::new(VecModel::from(zones)).into());
    app.set_edit_total(format!("Total {}", programs::minutes_label(e.total_minutes())).into());
}

/// The run log, newest first, and the id of the run open in the detail page.
struct RunLog {
    entries: Vec<Entry>,
    open: Option<u64>,
    /// zoned's history_rev when the log was last fetched.
    rev: Option<u64>,
}

impl RunLog {
    fn show_detail(&self, app: &AppWindow) {
        let Some(e) = self.open.and_then(|id| self.entries.iter().find(|e| e.id == id)) else {
            return;
        };
        let (title, when, summary, zones) = log::detail(e);
        app.set_log_title(title.into());
        app.set_log_when(when.into());
        app.set_log_summary(summary.into());
        app.set_log_zones(Rc::new(VecModel::from(zones)).into());
    }
}

/// Show a new copy of the run log from zoned.
fn show_log(app: &AppWindow, rows: &VecModel<LogRow>, run_log: &mut RunLog, entries: Vec<Entry>) {
    let new_rows: Vec<LogRow> = entries.iter().map(log::row).collect();
    if rows.iter().ne(new_rows.iter().cloned()) {
        rows.set_vec(new_rows);
    }
    run_log.entries = entries;
    run_log.show_detail(app);
}

/// "http://hobbes.local  or  http://192.168.1.7"
fn phone_address() -> String {
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    let host = host.trim();
    let mut text = if host.is_empty() { String::new() } else { format!("http://{host}.local") };
    if let Some(ip) = ipv4_address() {
        if !text.is_empty() {
            text += "  or  ";
        }
        text += &format!("http://{ip}");
    }
    if text.is_empty() {
        "(not on the network)".into()
    } else {
        text
    }
}

/// The first IPv4 address that isn't loopback.
fn ipv4_address() -> Option<std::net::Ipv4Addr> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list`, which is freed below; each node is
    // only read while the list is alive.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut found = None;
        let mut node = list;
        while !node.is_null() {
            let addr = (*node).ifa_addr;
            if !addr.is_null() && i32::from((*addr).sa_family) == libc::AF_INET {
                let sin = &*(addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if !ip.is_loopback() {
                    found = Some(ip);
                    break;
                }
            }
            node = (*node).ifa_next;
        }
        libc::freeifaddrs(list);
        found
    }
}

/// zone → seconds, from LAST_RUN_FILE. Missing or unreadable means none.
fn load_last_run() -> HashMap<i32, i32> {
    std::fs::read_to_string(LAST_RUN_FILE)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Replace `path` so that a power cut leaves either the old file or the new
/// one, never a blank or partial file: write a temporary file, force it onto
/// the card, rename it into place, then force the rename onto the card too.
/// (Without the syncs, a power cut test left a renamed file full of zeros.)
fn write_atomic(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = std::path::Path::new(path);
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(path.parent().unwrap_or(std::path::Path::new(".")))?.sync_all()
}

fn save_last_run(last_run: &HashMap<i32, i32>) {
    let result = serde_json::to_string(last_run)
        .map_err(std::io::Error::other)
        .and_then(|text| write_atomic(LAST_RUN_FILE, &text));
    if let Err(e) = result {
        eprintln!("zoneui: couldn't save {LAST_RUN_FILE}: {e}");
    }
}

/// The screen saver delay from SETTINGS_FILE, or the default.
fn load_saver_minutes() -> i32 {
    std::fs::read_to_string(SETTINGS_FILE)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v["screensaver_minutes"].as_i64())
        .map(|m| m.clamp(0, 60) as i32)
        .unwrap_or(DEFAULT_SAVER_MINUTES)
}

fn save_saver_minutes(minutes: i32) {
    let text = serde_json::json!({ "screensaver_minutes": minutes }).to_string();
    if let Err(e) = write_atomic(SETTINGS_FILE, &text) {
        eprintln!("zoneui: couldn't save {SETTINGS_FILE}: {e}");
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("zoneui: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut fb = Framebuffer::open()?;
    let (w, h) = (fb.width, fb.height);
    let _console = ConsoleGraphics::enter()
        .map_err(|e| eprintln!("zoneui: console stays in text mode: {e}"))
        .ok();

    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    window.set_size(PhysicalSize::new(w as u32, h as u32));
    slint::platform::set_platform(Box::new(Hobbes { window: window.clone(), start: Instant::now() }))
        .map_err(|e| format!("set_platform: {e}"))?;

    let app = AppWindow::new()?;
    let zones = Rc::new(VecModel::<ZoneTile>::default());
    app.set_zones(zones.clone().into());
    app.set_clock("--:--".into());

    let (tx, rx) = mpsc::channel::<Event>();
    let touch_tx = tx.clone();
    let touch = TouchDevice::find()?;
    eprintln!("zoneui: {}; {}", fb.info(), touch.info());
    touch.spawn(w, h, move |t| touch_tx.send(Event::Touch(t)).is_ok());
    let zoned = client::spawn(move |r| tx.send(Event::Zoned(r)).is_ok());
    zoned.send(Request::Status)?;

    // Each zone's pop-up opens with the duration it was last run for.
    let last_run = Rc::new(RefCell::new(load_last_run()));
    {
        let last_run = last_run.clone();
        app.on_last_duration(move |zone| last_run.borrow().get(&zone).copied().unwrap_or(0));
    }
    {
        let zoned = zoned.clone();
        app.on_run_zone(move |zone, seconds| {
            let mut last = last_run.borrow_mut();
            if last.insert(zone, seconds) != Some(seconds) {
                save_last_run(&last);
            }
            let _ = zoned.send(Request::Run { zone: zone as u8, seconds: seconds.max(0) as u64 });
        });
    }
    {
        let zoned = zoned.clone();
        app.on_set_rain_delay(move |days| {
            let _ = zoned.send(Request::SetRainDelay { days: days.max(0) as u32 });
        });
    }
    {
        let zoned = zoned.clone();
        app.on_set_seasonal(move |percent| {
            let _ = zoned.send(Request::SetSeasonal { percent: percent.max(0) as u32 });
        });
    }
    {
        let zoned = zoned.clone();
        app.on_stop_all(move || {
            let _ = zoned.send(Request::Stop);
        });
    }

    // Schedules: the list as zoned last reported it, and the program being edited.
    let program_list: Rc<RefCell<Vec<Program>>> = Rc::default();
    let program_rows = Rc::new(VecModel::<ProgramRow>::default());
    app.set_programs(program_rows.clone().into());
    let edit: Rc<RefCell<Option<Edit>>> = Rc::default();

    // Run `f` on the program being edited, then redraw the editor.
    let with_edit = {
        let app = app.as_weak();
        let edit = edit.clone();
        move |f: &dyn Fn(&mut Edit)| {
            if let (Some(app), Some(e)) = (app.upgrade(), edit.borrow_mut().as_mut()) {
                f(e);
                show_edit(&app, e);
            }
        }
    };
    {
        let (app_weak, edit, list) = (app.as_weak(), edit.clone(), program_list.clone());
        app.on_new_program(move || {
            let e = Edit::new(&list.borrow());
            if let Some(app) = app_weak.upgrade() {
                show_edit(&app, &e);
            }
            *edit.borrow_mut() = Some(e);
        });
    }
    {
        let (app_weak, edit, list) = (app.as_weak(), edit.clone(), program_list.clone());
        app.on_open_program(move |i| {
            if let (Some(app), Some(p)) = (app_weak.upgrade(), list.borrow().get(i as usize)) {
                let e = Edit::open(i as usize, p);
                show_edit(&app, &e);
                *edit.borrow_mut() = Some(e);
            }
        });
    }
    {
        let (zoned, list) = (zoned.clone(), program_list.clone());
        app.on_toggle_program(move |i| {
            let mut programs = list.borrow().clone();
            if let Some(p) = programs.get_mut(i as usize) {
                p.enabled = !p.enabled;
                let _ = zoned.send(Request::SavePrograms { programs });
            }
        });
    }
    {
        let w = with_edit.clone();
        app.on_edit_toggle_enabled(move || w(&|e| e.enabled = !e.enabled));
    }
    {
        let w = with_edit.clone();
        app.on_edit_toggle_day(move |i| w(&|e| e.toggle_day(i as usize)));
    }
    {
        let w = with_edit.clone();
        app.on_edit_add_time(move |m| w(&|e| e.add_time(m.clamp(0, 24 * 60 - 1) as u16)));
    }
    {
        let w = with_edit.clone();
        app.on_edit_remove_time(move |i| w(&|e| e.remove_time(i as usize)));
    }
    {
        let w = with_edit.clone();
        app.on_edit_zone_step(move |row, delta| w(&|e| e.zone_step(row as usize, delta)));
    }
    {
        let (zoned, edit, list) = (zoned.clone(), edit.clone(), program_list.clone());
        app.on_edit_save(move || {
            if let Some(e) = edit.borrow_mut().take() {
                let _ = zoned.send(Request::SavePrograms { programs: e.apply(&list.borrow()) });
            }
        });
    }
    {
        let (zoned, edit, list) = (zoned.clone(), edit.clone(), program_list.clone());
        app.on_edit_delete(move || {
            if let Some(e) = edit.borrow_mut().take() {
                let _ = zoned.send(Request::SavePrograms { programs: e.delete(&list.borrow()) });
            }
        });
    }

    // Run log: fetched whenever zoned says it changed.
    let log_rows = Rc::new(VecModel::<LogRow>::default());
    app.set_log_rows(log_rows.clone().into());
    let run_log = Rc::new(RefCell::new(RunLog { entries: Vec::new(), open: None, rev: None }));
    {
        let (app_weak, run_log) = (app.as_weak(), run_log.clone());
        app.on_open_log_entry(move |i| {
            let mut l = run_log.borrow_mut();
            l.open = l.entries.get(i as usize).map(|e| e.id);
            if let Some(app) = app_weak.upgrade() {
                l.show_detail(&app);
            }
        });
    }
    let log_fetching = Cell::new(false);

    // Phone access: the address and PIN, read fresh each time it's opened.
    {
        let app_weak = app.as_weak();
        let show_phone = move |new_pin: bool| {
            let Some(app) = app_weak.upgrade() else { return };
            let path = std::path::Path::new(zoned::pin::PIN_FILE);
            let pin = if new_pin { zoned::pin::replace(path) } else { zoned::pin::get_or_create(path) };
            app.set_phone_pin(pin.unwrap_or_else(|e| format!("({e})")).into());
            app.set_phone_address(phone_address().into());
        };
        let refresh = show_phone.clone();
        app.on_phone_refresh(move || refresh(false));
        app.on_phone_new_pin(move || show_phone(true));
    }

    // Screen saver delay, changed from the Settings pop-up.
    app.set_saver_minutes(load_saver_minutes());
    {
        let app_weak = app.as_weak();
        app.on_set_saver_minutes(move |m| {
            let m = m.clamp(0, 60);
            if let Some(app) = app_weak.upgrade() {
                if app.get_saver_minutes() != m {
                    app.set_saver_minutes(m);
                    save_saver_minutes(m);
                }
            }
        });
    }

    let message_timer = slint::Timer::default();
    let show_message = {
        let app = app.as_weak();
        move |msg: String| {
            if let Some(app) = app.upgrade() {
                app.set_message(msg.into());
            }
            let app = app.clone();
            message_timer.start(slint::TimerMode::SingleShot, MESSAGE_TIME, move || {
                if let Some(app) = app.upgrade() {
                    app.set_message("".into());
                }
            });
        }
    };

    app.show()?;

    let term = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&term))?;
    }

    let mut pixels = match fb.bits_per_pixel {
        16 => Pixels::Rgb565(vec![Rgb565Pixel::default(); w * h]),
        _ => Pixels::Bgrx(vec![Bgrx::default(); w * h]),
    };
    let mut last_touch = Instant::now();
    // True from the touch that wakes the screen until that finger lifts, so
    // the wake-up touch doesn't press whatever is under it.
    let mut waking = false;
    while !term.load(Ordering::Relaxed) {
        slint::platform::update_timers_and_animations();

        let saver_minutes = app.get_saver_minutes();
        if !app.get_saver()
            && saver_minutes > 0
            && last_touch.elapsed() >= Duration::from_secs(saver_minutes as u64 * 60)
        {
            app.set_saver(true);
        }
        if app.get_saver() {
            let (date, time) = saver_text(&jiff::Zoned::now().datetime());
            if app.get_saver_date() != date.as_str() {
                app.set_saver_date(date.into());
            }
            if app.get_saver_time() != time.as_str() {
                app.set_saver_time(time.into());
            }
        }

        window.draw_if_needed(|renderer| match &mut pixels {
            Pixels::Rgb565(p) => draw(renderer, p, &mut fb),
            Pixels::Bgrx(p) => draw(renderer, p, &mut fb),
        });

        // Sleep until a touch or reply arrives, or Slint has a timer or
        // animation due.
        let wait = if window.has_active_animations() {
            Duration::from_millis(16)
        } else {
            slint::platform::duration_until_next_timer_update()
                .unwrap_or(Duration::from_millis(250))
                .min(Duration::from_millis(250))
        };
        let mut next = rx.recv_timeout(wait).ok();
        while let Some(event) = next {
            match event {
                Event::Touch(t) if app.get_saver() || waking => {
                    last_touch = Instant::now();
                    match t.phase {
                        Phase::Down => {
                            app.set_saver(false);
                            waking = true;
                        }
                        Phase::Move => {}
                        Phase::Up => waking = false,
                    }
                }
                Event::Touch(t) => {
                    last_touch = Instant::now();
                    let position = LogicalPosition::new(t.x, t.y);
                    let w = window.window();
                    match t.phase {
                        Phase::Down => {
                            // Move first, so Slint knows what's under the finger.
                            w.dispatch_event(WindowEvent::PointerMoved { position });
                            w.dispatch_event(WindowEvent::PointerPressed {
                                position,
                                button: PointerEventButton::Left,
                            });
                        }
                        Phase::Move => w.dispatch_event(WindowEvent::PointerMoved { position }),
                        Phase::Up => {
                            w.dispatch_event(WindowEvent::PointerReleased {
                                position,
                                button: PointerEventButton::Left,
                            });
                            w.dispatch_event(WindowEvent::PointerExited);
                        }
                    }
                }
                Event::Zoned(Reply::Status(v)) => {
                    show_status(&app, &zones, &v);
                    show_programs(&program_rows, &program_list, &v);
                    let mut l = run_log.borrow_mut();
                    if let Some(h) = v.get("history") {
                        log_fetching.set(false);
                        match serde_json::from_value::<Vec<Entry>>(h.clone()) {
                            Ok(entries) => {
                                l.rev = v["history_rev"].as_u64();
                                show_log(&app, &log_rows, &mut l, entries);
                            }
                            Err(e) => eprintln!("zoneui: bad run log from zoned: {e}"),
                        }
                    } else if v["history_rev"].as_u64() != l.rev && !log_fetching.get() {
                        log_fetching.set(zoned.send(Request::History).is_ok());
                    }
                }
                Event::Zoned(Reply::Refused(e)) => {
                    log_fetching.set(false);
                    show_message(e);
                }
                Event::Zoned(Reply::Offline(e)) => {
                    if app.get_connected() {
                        eprintln!("zoneui: zoned not responding: {e}");
                    }
                    app.set_connected(false);
                    log_fetching.set(false);
                }
            }
            next = rx.try_recv().ok();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock() {
        assert_eq!(clock_text("2026-12-21 20:48:09 MST"), "8:48 PM");
        assert_eq!(clock_text("2026-12-21 00:05:00 MST"), "12:05 AM");
        assert_eq!(clock_text("2026-12-21 12:30:00 MST"), "12:30 PM");
        assert_eq!(clock_text(""), "--:--");
    }

    #[test]
    fn last_run_file_round_trips() {
        let m: HashMap<i32, i32> = [(3, 3), (8, 600)].into();
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<HashMap<i32, i32>>(&text).unwrap(), m);
    }

    #[test]
    fn saver_lines() {
        let t = jiff::civil::date(2026, 12, 21).at(21, 42, 9, 0);
        assert_eq!(saver_text(&t), ("Monday, Dec 21, 2026".into(), "9:42 PM".into()));
        let t = jiff::civil::date(2027, 3, 5).at(0, 7, 0, 0);
        assert_eq!(saver_text(&t), ("Friday, Mar 05, 2027".into(), "12:07 AM".into()));
    }

    #[test]
    fn atomic_write_replaces_file() {
        let dir = std::env::temp_dir().join(format!("zoneui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let p = path.to_str().unwrap();
        write_atomic(p, "one").unwrap();
        write_atomic(p, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert!(!dir.join("settings.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn durations() {
        assert_eq!(mm_ss(272), "4:32");
        assert_eq!(mm_ss(3600), "60:00");
        assert_eq!(mm_ss(5), "0:05");
    }
}
