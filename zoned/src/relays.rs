use gpiocdev::line::Value;

use crate::zones::{self, ZONES};
use crate::Result;

/// The relay outputs. The interface only allows one zone (or none) to be on,
/// which is how "one zone at a time" (safety rule 3) is enforced.
pub trait Relays {
    /// Turn every zone off, then turn `zone` on if given.
    fn set_active(&mut self, zone: Option<u8>) -> Result<()>;
}

/// Relays driven through the kernel GPIO character device.
pub struct GpioRelays {
    req: gpiocdev::Request,
}

impl GpioRelays {
    /// Claim every zone line as an output, driven low (off). The lines stay
    /// claimed until this is dropped, so nothing else can change them.
    pub fn open(chip: &str) -> Result<Self> {
        let offsets: Vec<u32> = ZONES.iter().map(|z| z.gpio).collect();
        let req = gpiocdev::Request::builder()
            .on_chip(chip)
            .with_consumer("zoned")
            .with_lines(&offsets)
            .as_output(Value::Inactive)
            .request()?;
        Ok(GpioRelays { req })
    }

    fn all_off(&self) -> Result<()> {
        for z in ZONES {
            self.req.set_value(z.gpio, Value::Inactive)?;
        }
        Ok(())
    }
}

impl Relays for GpioRelays {
    fn set_active(&mut self, zone: Option<u8>) -> Result<()> {
        self.all_off()?;
        if let Some(n) = zone {
            let z = zones::zone(n).ok_or_else(|| format!("no such zone {n}"))?;
            self.req.set_value(z.gpio, Value::Active)?;
        }
        Ok(())
    }
}

impl Drop for GpioRelays {
    fn drop(&mut self) {
        let _ = self.all_off();
    }
}
