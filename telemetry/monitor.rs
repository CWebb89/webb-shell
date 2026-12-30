//! System Monitor only. RAM is in whole MiB (free -m), disk in bytes (df -B1).
use std::collections::HashSet;
use std::ffi::{c_char, c_int, CString};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

// Package energy includes the integrated GPU. Never substitute battery
// discharge, a power limit or a core-only counter for package watts.
#[derive(Default)]
pub(super) struct PackagePower {
    previous: Option<(u64, SystemTime)>,
}

impl PackagePower {
    pub(super) fn sample(&mut self, sys: &Path, now: SystemTime) -> Option<f64> {
        let previous = self.previous.take();
        let zone = sys.join("class/powercap/intel-rapl:0");
        if fs::read_to_string(zone.join("name")).ok()?.trim() != "package-0" {
            return None;
        }
        let energy = fs::read_to_string(zone.join("energy_uj"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        self.previous = Some((energy, now));
        let (last, stamp) = previous?;
        // Skip resets/wraps, nearly simultaneous requests and resume gaps.
        let elapsed = now.duration_since(stamp).ok()?.as_micros();
        if !(100_000..=10_000_000).contains(&elapsed) {
            return None;
        }
        Some(energy.checked_sub(last)? as f64 / elapsed as f64)
    }
}

fn memory(info: &str) -> Option<(u64, u64)> {
    let kib = |key: &str| {
        let mut fields = info
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_ascii_whitespace();
        let value = fields.next()?.parse::<u64>().ok()?;
        (fields.next()? == "kB").then_some(value)
    };
    let total = kib("MemTotal:")?;
    let used = total.checked_sub(kib("MemAvailable:")?)?;
    Some((total / 1024, used / 1024))
}

extern "C" {
    fn webb_statvfs(path: *const c_char, blocks: *mut u64, free: *mut u64, unit: *mut u64)
        -> c_int;
}

fn usage(path: &[u8]) -> Option<(u64, u64)> {
    let path = CString::new(path).ok()?;
    let (mut blocks, mut free, mut unit) = (0, 0, 0);
    // SAFETY: path stays NUL-terminated for the call and each output points
    // to a distinct live u64. The C wrapper retains none of these pointers.
    let status = unsafe { webb_statvfs(path.as_ptr(), &mut blocks, &mut free, &mut unit) };
    if status != 0 {
        return None;
    }
    // Reserved blocks count as free here, just like df's "used" column.
    Some((
        blocks.checked_mul(unit)?,
        blocks.checked_sub(free)?.checked_mul(unit)?,
    ))
}

// mountinfo escapes whitespace and backslashes as octal, not UTF-8.
fn mount_path(mut field: &[u8]) -> Option<Vec<u8>> {
    let mut path = Vec::with_capacity(field.len());
    while let Some((&byte, rest)) = field.split_first() {
        if byte == b'\\' {
            let digits = std::str::from_utf8(rest.get(..3)?).ok()?;
            path.push(u8::from_str_radix(digits, 8).ok()?);
            field = &rest[3..];
        } else {
            path.push(byte);
            field = rest;
        }
    }
    Some(path)
}

fn disks(info: &[u8], mut measure: impl FnMut(&[u8]) -> Option<(u64, u64)>) -> (u64, u64) {
    let mut devices = HashSet::new();
    let mut sources = HashSet::new();
    let mut total = 0u64;
    let mut used = 0u64;
    for line in info.split(|&b| b == b'\n') {
        let mut fields = line.split(|&b| b == b' ');
        // id parent major:minor root target options [optional...] - type source options
        let (Some(dev), Some(target)) = (fields.nth(2), fields.nth(1)) else {
            continue;
        };
        if !fields.any(|f| f == b"-") {
            continue;
        }
        let Some(source) = fields.nth(1) else {
            continue;
        };
        // Bind mounts can repeat a device; btrfs subvolumes can give one
        // source several device numbers. Only count a successful read once.
        if !source.starts_with(b"/dev/") || devices.contains(dev) || sources.contains(source) {
            continue;
        }
        let Some(path) = mount_path(target) else {
            continue;
        };
        if let Some((size, taken)) = measure(&path) {
            devices.insert(dev);
            sources.insert(source);
            total = total.saturating_add(size);
            used = used.saturating_add(taken);
        }
    }
    (total, used)
}

pub(super) fn sample() -> (u64, u64, u64, u64) {
    let (ram, used) = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| memory(&info))
        .unwrap_or_default();
    let (disk, taken) = fs::read("/proc/self/mountinfo")
        .map(|info| disks(&info, usage))
        .unwrap_or_default();
    (ram, used, disk, taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_watts_need_two_readable_samples() -> std::io::Result<()> {
        use std::time::{Duration, UNIX_EPOCH};
        let sys = std::env::temp_dir().join(format!("webb-power-{}", std::process::id()));
        fs::create_dir(&sys)?;
        let zone = sys.join("class/powercap/intel-rapl:0");
        fs::create_dir_all(&zone)?;
        let energy = zone.join("energy_uj");
        let mut power = PackagePower::default();
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        fs::write(zone.join("name"), "psys\n")?;
        fs::write(&energy, "4900000000")?;
        assert_eq!(power.sample(&sys, at(0)), None);
        fs::write(zone.join("name"), "package-0\n")?;
        assert_eq!(power.sample(&sys, at(5)), None);
        fs::write(&energy, "4962500000\n")?;
        assert_eq!(power.sample(&sys, at(10)), Some(12.5));
        assert_eq!(power.sample(&sys, at(15)), Some(0.0));
        fs::write(&energy, "1000")?;
        assert_eq!(power.sample(&sys, at(20)), None);
        assert_eq!(power.sample(&sys, at(60)), None);
        fs::remove_file(&energy)?;
        assert_eq!(power.sample(&sys, at(65)), None);
        fs::write(&energy, "2000")?;
        assert_eq!(power.sample(&sys, at(70)), None);
        fs::remove_dir_all(sys)
    }

    #[test]
    fn ram_subtracts_available_before_rounding() {
        assert_eq!(
            memory("MemFree: 4 kB\nMemAvailable: 1536 kB\nMemTotal: 4096 kB\n"),
            Some((4, 2))
        );
        for info in [
            "",
            "MemTotal: 1 kB\nMemAvailable: 2 kB",
            "MemTotal: bad kB\nMemAvailable: 0 kB",
        ] {
            assert_eq!(memory(info), None);
        }
    }

    #[test]
    fn sum_distinct_filesystems_and_retry_failed_aliases() {
        let mounts = b"1 0 8:1 / / rw shared:1 - ext4 /dev/root rw\n\
            2 1 8:1 /sub /bind rw - ext4 /dev/alias rw\n\
            3 1 0:1 / /ram rw - tmpfs tmpfs rw\n\
            4 1 0:2 / /net rw - nfs server:/share rw\n\
            5 1 0:3 / /gone rw - btrfs /dev/data rw\n\
            6 1 0:3 /home /my\\040files\\134a rw - btrfs /dev/data rw\n\
            7 1 0:4 /other /other rw - btrfs /dev/data rw\n\
            8 1 8:2 / /bad\\0 rw - ext4 /dev/bad rw\nmalformed";
        let totals = disks(mounts, |path| match path {
            b"/" => Some((100, 21)),
            b"/gone" => None,
            b"/my files\\a" => Some((400, 104)),
            _ => panic!("unexpected filesystem: {path:?}"),
        });
        assert_eq!(totals, (500, 125));
        assert_eq!(disks(b"", |_| unreachable!()), (0, 0));
    }

    #[test]
    fn filesystem_abi() {
        let (total, used) = usage(b"/").unwrap();
        assert!(total > 0 && used <= total);
        assert_eq!(usage(b"/\0"), None);
    }
}
