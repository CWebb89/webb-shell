//! GPU reads are requested only for the lock screen and System Monitor.
use crate::{entries, read};
use std::ffi::{c_char, c_int, CString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) fn is_gpu_sensor(dir: &Path) -> bool {
    let Ok(driver) = fs::read_link(dir.join("device/driver")) else {
        return false;
    };
    matches!(
        driver.file_name().and_then(|s| s.to_str()),
        Some("nvidia" | "nouveau" | "amdgpu")
    )
}

#[derive(Default)]
pub(super) struct Sample {
    name: String,
    temp: f64,
    usage: f64,
    power: f64,
    active: u32,
    max: u32,
}

impl std::fmt::Display for Sample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The NVIDIA model is the only non-literal string from a driver.
        let name = self
            .name
            .replace(['\\', '"'], " ")
            .replace(char::is_control, "");
        write!(
            f,
            r#"{{"name":"{}","temp":{},"usage":{},"power":{},"active":{},"max":{}}}"#,
            name, self.temp, self.usage, self.power, self.active, self.max
        )
    }
}

extern "C" {
    fn webb_nvml(
        pci: *const c_char,
        name: *mut c_char,
        capacity: u32,
        temp: *mut u32,
        load: *mut u32,
        milliwatts: *mut u32,
    ) -> c_int;
}

fn nvidia(device: &Path) -> Option<Sample> {
    let pci = CString::new(device.file_name()?.as_bytes()).ok()?;
    let mut model = [0u8; 96];
    let (mut temp, mut load, mut power) = (0, 0, 0);
    // SAFETY: pci is NUL-terminated, the buffer's byte length is passed to
    // NVML and the distinct writable outputs live through this call only.
    let status = unsafe {
        webb_nvml(
            pci.as_ptr(),
            model.as_mut_ptr().cast(),
            model.len() as u32,
            &mut temp,
            &mut load,
            &mut power,
        )
    };
    if status != 0 {
        return None;
    }
    let end = model.iter().position(|&b| b == 0)?;
    Some(Sample {
        name: String::from_utf8_lossy(&model[..end]).into_owned(),
        temp: temp.into(),
        usage: load.min(100).into(),
        power: power as f64 / 1000.0,
        ..Sample::default()
    })
}

#[derive(Default)]
pub(super) struct Gpu {
    previous: Option<(PathBuf, u64, SystemTime)>,
}

impl Gpu {
    // RC6 counts idle milliseconds. Missing/reset counters, GPU switches
    // and long gaps are not evidence of a busy GPU.
    fn load(&mut self, card: &Path, counter: Option<u64>, now: SystemTime) -> f64 {
        let previous = self.previous.take();
        let Some(counter) = counter else { return 0.0 };
        self.previous = Some((card.to_owned(), counter, now));
        let Some((old_card, idle, stamp)) = previous else {
            return 0.0;
        };
        let elapsed = now.duration_since(stamp).unwrap_or_default().as_millis();
        if old_card != card || counter < idle || !(1..60000).contains(&elapsed) {
            return 0.0;
        }
        (100.0 * (1.0 - (counter - idle) as f64 / elapsed as f64)).clamp(0.0, 100.0)
    }

    pub(super) fn sample(&mut self, sys: &Path, cpu_temp: i32) -> Sample {
        self.probe(sys, cpu_temp, nvidia)
    }

    fn probe(
        &mut self,
        sys: &Path,
        cpu_temp: i32,
        query: impl Fn(&Path) -> Option<Sample>,
    ) -> Sample {
        // Enumerate just bound NVIDIA PCI functions. Never infer permission
        // to open a GPU from a missing Intel clock, driver or DRM device.
        for device in entries(&sys.join("bus/pci/drivers/nvidia"), "", "") {
            let Ok(class) = fs::read_to_string(device.join("class")) else {
                continue;
            };
            if !matches!(class.trim(), "0x030000" | "0x030200") {
                continue;
            }
            let status =
                fs::read_to_string(device.join("power/runtime_status")).unwrap_or_default();
            if status.trim() == "active" {
                if let Some(sample) = query(&device) {
                    self.previous = None;
                    return sample;
                }
            }
        }

        for card in entries(&sys.join("class/drm"), "card", "") {
            let Ok(driver) = fs::read_link(card.join("device/driver")) else {
                continue;
            };
            if !matches!(
                driver.file_name().and_then(|s| s.to_str()),
                Some("i915" | "xe")
            ) {
                continue;
            }
            let (active, max) = if let Some(mhz) = read(&card.join("gt_act_freq_mhz")) {
                (mhz, read(&card.join("gt_max_freq_mhz")))
            } else {
                (
                    read(&card.join("gt/gt0/rps_act_freq_mhz")).unwrap_or(0),
                    read(&card.join("gt/gt0/rps_max_freq_mhz")),
                )
            };
            let rc6 = fs::read_to_string(card.join("power/rc6_residency_ms"))
                .ok()
                .and_then(|s| s.trim().parse().ok());
            return Sample {
                name: "Intel".into(),
                temp: cpu_temp as f64 / 1000.0,
                usage: self.load(&card, rc6, SystemTime::now()),
                active: active.max(0) as u32,
                max: max.unwrap_or(0).max(0) as u32,
                ..Sample::default()
            };
        }

        self.previous = None;
        for dir in entries(&sys.join("class/hwmon"), "hwmon", "") {
            if fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                == "amdgpu"
            {
                return Sample {
                    temp: read(&dir.join("temp1_input")).unwrap_or(0) as f64 / 1000.0,
                    ..Sample::default()
                };
            }
        }
        Sample::default()
    }
}

#[cfg(test)]
mod tests;
