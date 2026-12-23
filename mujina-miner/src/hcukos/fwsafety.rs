//! Pre-flash safety checks for the hcukOS firmware updater.
//!
//! * `/mntapp` headroom: after a `mujina-minerd` swap the new daemon
//!   re-stages its embedded companion files on `/mntapp` (fb_button,
//!   mujina_display_startup.sh, rtos_core.elf) as `<file>.new` next to the
//!   live copy. If `/mntapp` cannot hold the largest of those, the update is
//!   refused BEFORE anything is written.
//! * SHA-256 integrity: the uploaded bundle's digest is computed while it
//!   streams in and compared with the expected digest (HTTP header
//!   `X-Hcukos-Sha256`, or a SHA256SUMS-style text field). A mismatch
//!   discards the staged files and nothing is swapped.

use std::path::Path;

/// Safety margin kept free on `/mntapp` beyond the staged companion file
/// (UBIFS needs free blocks for its own metadata / garbage collection).
pub const MNTAPP_MARGIN_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceCheck {
    pub free: u64,
    pub needed: u64,
}

/// Required free bytes on /mntapp to stage the largest companion update.
pub fn mntapp_needed(companion_sizes: &[u64]) -> u64 {
    companion_sizes.iter().copied().max().unwrap_or(0) + MNTAPP_MARGIN_BYTES
}

/// `free` = None when free space could not be determined.
pub fn check_mntapp(free: Option<u64>, companion_sizes: &[u64]) -> Result<SpaceCheck, String> {
    let needed = mntapp_needed(companion_sizes);
    match free {
        Some(free) if free >= needed => Ok(SpaceCheck { free, needed }),
        Some(free) => Err(format!(
            "/mntapp: not enough free space for a safe update: {free} bytes free, need {needed} bytes (largest companion update + {} KiB margin). Nothing was changed.",
            MNTAPP_MARGIN_BYTES / 1024
        )),
        None => Err("/mntapp: could not determine free space; update refused for safety. Nothing was changed.".into()),
    }
}

pub fn normalize_hex(s: &str) -> Option<String> {
    let t = s.trim().trim_start_matches("sha256:").trim();
    let t = t.split_whitespace().next().unwrap_or("");
    (t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| t.to_ascii_lowercase())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(data))
}

/// Compare computed digest with the expected one (if the client sent one).
/// `required`: refuse updates without an expected digest.
pub fn check_sha256(actual_hex: &str, expected: Option<&str>, required: bool) -> Result<(), String> {
    match expected {
        None | Some("") => {
            if required {
                Err("missing SHA-256: send the bundle digest in the X-Hcukos-Sha256 header. Nothing was changed.".into())
            } else {
                Ok(())
            }
        }
        Some(e) => {
            let Some(e) = normalize_hex(e) else {
                return Err("malformed SHA-256 (expected 64 hex characters). Nothing was changed.".into());
            };
            if e == actual_hex.to_ascii_lowercase() {
                Ok(())
            } else {
                Err("SHA-256 mismatch: the uploaded bundle is corrupted or incomplete. Nothing was changed.".into())
            }
        }
    }
}

/// Free bytes available on the filesystem holding `mount_point` (`df -k`).
pub fn free_space_bytes(mount_point: &Path) -> Option<u64> {
    let out = std::process::Command::new("df").arg("-k").arg(mount_point).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let fields: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    fields.get(3)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mntapp_headroom() {
        let comps = [830_352, 523_848, 6_000];
        assert_eq!(mntapp_needed(&comps), 830_352 + MNTAPP_MARGIN_BYTES);
        assert!(check_mntapp(Some(3 * 1024 * 1024), &comps).is_ok());
        let e = check_mntapp(Some(1024 * 1024), &comps).unwrap_err();
        assert!(e.contains("not enough free space"));
        assert!(check_mntapp(None, &comps).is_err());
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn sha256_check() {
        let a = sha256_hex(b"bundle");
        assert!(check_sha256(&a, Some(&a.to_uppercase()), true).is_ok());
        assert!(check_sha256(&a, Some(&format!("sha256:{a}  bundle.bin")), false).is_ok());
        assert!(check_sha256(&a, Some(&sha256_hex(b"other")), false).unwrap_err().contains("mismatch"));
        assert!(check_sha256(&a, Some("xyz"), false).unwrap_err().contains("malformed"));
        assert!(check_sha256(&a, None, false).is_ok());
        assert!(check_sha256(&a, None, true).is_err());
    }

    #[test]
    fn df_on_host() {
        assert!(free_space_bytes(Path::new("/tmp")).unwrap_or(0) > 0);
    }
}
