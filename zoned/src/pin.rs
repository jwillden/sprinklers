//! The PIN that phones log in to zoneweb with. zoneweb creates it on first
//! start; the touch screen shows it and can replace it. Changing it logs
//! every phone out (zoneweb ties each login to the PIN it was made with).

use std::path::Path;

use crate::Result;

pub const PIN_FILE: &str = "/data/sprinkler/web-pin";

/// Random bytes from the kernel.
pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    use std::io::Read;
    let mut buf = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

/// A new random 6-digit PIN.
pub fn generate() -> Result<String> {
    let n = u64::from_le_bytes(random_bytes::<8>()?);
    Ok(format!("{:06}", n % 1_000_000))
}

/// Shortest and longest PIN accepted. Generated PINs are 6 digits; a PIN
/// typed into the file by hand may be any length in this range.
pub const MIN_LEN: usize = 4;
pub const MAX_LEN: usize = 8;

/// The current PIN, if the file has a valid one.
pub fn read(path: &Path) -> Option<String> {
    let pin = std::fs::read_to_string(path).ok()?.trim().to_string();
    let ok = (MIN_LEN..=MAX_LEN).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit());
    ok.then_some(pin)
}

/// Replace the PIN with a new random one (power-cut safe) and return it.
pub fn replace(path: &Path) -> Result<String> {
    use std::io::Write;
    let pin = generate()?;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(pin.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(pin)
}

/// The current PIN, making one if there isn't a valid one yet.
pub fn get_or_create(path: &Path) -> Result<String> {
    match read(path) {
        Some(pin) => Ok(pin),
        None => replace(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins() {
        let dir = std::env::temp_dir().join(format!("zoned-pin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("web-pin");
        assert_eq!(read(&path), None);
        let pin = get_or_create(&path).unwrap();
        assert_eq!(pin.len(), 6);
        assert_eq!(get_or_create(&path).unwrap(), pin, "kept");
        std::fs::write(&path, "12ab").unwrap();
        assert_eq!(read(&path), None, "invalid file");
        assert_ne!(get_or_create(&path).unwrap(), "12ab");
        std::fs::write(&path, "24680\n").unwrap();
        assert_eq!(read(&path).as_deref(), Some("24680"), "5 digits ok");
        std::fs::write(&path, "123").unwrap();
        assert_eq!(read(&path), None, "too short");
        std::fs::write(&path, "123456789").unwrap();
        assert_eq!(read(&path), None, "too long");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
