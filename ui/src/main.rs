//! zoneui: the touchscreen UI. It only asks zoned to do things; it never
//! touches the relays, so a UI crash can't leave a valve open.
//!
//! Slint draws with its software renderer into a buffer in memory, which is
//! copied to the framebuffer. Touch comes from evdev. No display server.

mod fb;
mod touch;

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel, SoftwareRenderer, TargetPixel,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, PhysicalSize};

use fb::{Bgrx, ConsoleGraphics, Framebuffer};
use touch::{Phase, TouchDevice};

slint::include_modules!();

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
    let (tx, rx) = mpsc::channel();
    let touch = TouchDevice::find()?;
    app.set_device_info(format!("{} · {}", fb.info(), touch.info()).into());
    touch.spawn(w, h, tx);
    app.show()?;

    let term = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&term))?;
    }

    let mut pixels = match fb.bits_per_pixel {
        16 => Pixels::Rgb565(vec![Rgb565Pixel::default(); w * h]),
        _ => Pixels::Bgrx(vec![Bgrx::default(); w * h]),
    };
    while !term.load(Ordering::Relaxed) {
        slint::platform::update_timers_and_animations();

        window.draw_if_needed(|renderer| match &mut pixels {
            Pixels::Rgb565(p) => draw(renderer, p, &mut fb),
            Pixels::Bgrx(p) => draw(renderer, p, &mut fb),
        });

        // Sleep until a touch arrives or Slint has a timer or animation due.
        let wait = if window.has_active_animations() {
            Duration::from_millis(16)
        } else {
            slint::platform::duration_until_next_timer_update()
                .unwrap_or(Duration::from_millis(250))
                .min(Duration::from_millis(250))
        };
        let mut next = rx.recv_timeout(wait).ok();
        while let Some(t) = next {
            let position = LogicalPosition::new(t.x, t.y);
            let event = match t.phase {
                Phase::Down => WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
                Phase::Move => WindowEvent::PointerMoved { position },
                Phase::Up => WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
            };
            if t.phase == Phase::Down {
                // Move first, so Slint knows which element is under the finger.
                window.window().dispatch_event(WindowEvent::PointerMoved { position });
            }
            window.window().dispatch_event(event);
            if t.phase == Phase::Up {
                window.window().dispatch_event(WindowEvent::PointerExited);
            }
            app.set_touch_info(
                format!("{:?} at ({:.0}, {:.0}), raw {:?}", t.phase, t.x, t.y, t.raw).into(),
            );
            next = rx.try_recv().ok();
        }
    }
    Ok(())
}
