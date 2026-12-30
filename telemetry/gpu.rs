//! GPU reads are requested only for the lock screen and System Monitor.
use crate::{entries, read};
use std::ffi::{c_char, c_int, CString};
use std::fs;
use std::os::fd::AsRawFd;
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
    source: String,
    temp: Option<f64>,
    usage: Option<f64>,
    power: Option<f64>,
    // Positive: NVML return code. Negative: library, symbols, child or power guard.
    nvml_error: i32,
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
        let number = |n: Option<f64>| n.map_or_else(|| "null".into(), |v| v.to_string());
        write!(
            f,
            r#"{{"name":"{}","temp":{},"usage":{},"power":{},"active":{},"max":{}"#,
            name,
            number(self.temp),
            number(self.usage),
            number(self.power),
            self.active,
            self.max
        )?;
        // Only kernel PCI addresses or DRM card names, never mount paths.
        if !self.source.is_empty() {
            write!(f, r#","source":"{}""#, self.source)?;
        }
        if self.nvml_error != 0 {
            write!(f, r#","nvmlError":{}"#, self.nvml_error)?;
        }
        write!(f, "}}")
    }
}

#[repr(C)]
struct Readings {
    name: [u8; 96],
    temp: u32,
    load: u32,
    milliwatts: u32,
    status: c_int,
}

extern "C" {
    fn webb_nvml(pci: *const c_char, state_fd: c_int, out: *mut Readings);
}

// PCI identity remains available even if the driver cannot supply a name.
fn model(device: &Path, vendor: &str) -> String {
    let id = fs::read_to_string(device.join("device")).unwrap_or_default();
    match (vendor, id.trim()) {
        ("NVIDIA", "0x1fb9") => "NVIDIA Quadro T1000",
        ("Intel", "0x3e9b") => "Intel UHD Graphics 630",
        _ => vendor,
    }
    .into()
}

fn nvidia(device: &Path) -> Sample {
    let pci = CString::new(device.file_name().unwrap().as_bytes()).unwrap();
    let Ok(state) = fs::File::open(device.join("power/runtime_status")) else {
        return Sample::default();
    };
    // The shim only writes successful readings; zero is a valid measurement.
    let mut raw = Readings {
        name: [0; 96],
        temp: u32::MAX,
        load: u32::MAX,
        milliwatts: u32::MAX,
        status: 0,
    };
    // SAFETY: the PCI string, passive state fd and writable struct live
    // through the synchronous call. No references escape the shim.
    unsafe { webb_nvml(pci.as_ptr(), state.as_raw_fd(), &mut raw) };
    let Readings {
        name: model,
        temp,
        load,
        milliwatts: power,
        status,
    } = raw;
    let end = model.iter().position(|&b| b == 0).unwrap_or(0);
    let name = String::from_utf8_lossy(&model[..end]);
    Sample {
        name: match name.trim() {
            "" => String::new(),
            n if n.starts_with("NVIDIA") => n.into(),
            n => format!("NVIDIA {n}"),
        },
        temp: (temp != u32::MAX).then_some(temp.into()),
        usage: (load <= 100).then_some(load.into()),
        power: (power != u32::MAX).then_some(power as f64 / 1000.0),
        nvml_error: status,
        ..Sample::default()
    }
}

#[derive(Default)]
pub(super) struct Gpu {
    previous: Option<(PathBuf, u64, SystemTime)>,
}

impl Gpu {
    // RC6 counts idle milliseconds. Missing/reset counters, GPU switches
    // and long gaps are not evidence of a busy GPU.
    fn load(&mut self, card: &Path, counter: Option<u64>, now: SystemTime) -> Option<f64> {
        let previous = self.previous.take();
        let counter = counter?;
        self.previous = Some((card.to_owned(), counter, now));
        let (old_card, idle, stamp) = previous?;
        let elapsed = now.duration_since(stamp).unwrap_or_default().as_millis();
        if old_card != card || counter < idle || !(1..60000).contains(&elapsed) {
            return None;
        }
        Some((100.0 * (1.0 - (counter - idle) as f64 / elapsed as f64)).clamp(0.0, 100.0))
    }

    pub(super) fn sample(&mut self, sys: &Path, cpu_temp: i32) -> Sample {
        self.probe(sys, cpu_temp, nvidia)
    }

    fn probe(&mut self, sys: &Path, cpu_temp: i32, query: impl Fn(&Path) -> Sample) -> Sample {
        // Normal NVML initialization can see more than the selected GPU.
        // Fail closed if any NVIDIA peer is asleep or its status is unknown.
        let mut selected = None;
        let mut safe = true;
        for device in entries(&sys.join("bus/pci/drivers/nvidia"), "", "") {
            if !device.file_name().unwrap().as_bytes().contains(&b':') {
                continue; // bind, unbind, module, etc.
            }
            let class = fs::read_to_string(device.join("class")).unwrap_or_default();
            let state = fs::read_to_string(device.join("power/runtime_status")).unwrap_or_default();
            safe &= state.trim() == "active";
            if state.trim() == "active" && matches!(class.trim(), "0x030000" | "0x030200") {
                selected.get_or_insert(device);
            }
        }
        if let Some(device) = selected {
            self.previous = None;
            let mut sample = if safe {
                query(&device)
            } else {
                Sample::default()
            };
            if sample.name.is_empty() {
                sample.name = model(&device, "NVIDIA");
            }
            sample.source = device.file_name().unwrap().to_string_lossy().into_owned();
            return sample;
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
                source: card.file_name().unwrap().to_string_lossy().into_owned(),
                name: model(&card.join("device"), "Intel"),
                temp: (cpu_temp > 0).then_some(cpu_temp as f64 / 1000.0),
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
                    name: "AMD".into(),
                    temp: read(&dir.join("temp1_input")).map(|v| v as f64 / 1000.0),
                    ..Sample::default()
                };
            }
        }
        Sample::default()
    }
}

#[cfg(test)]
mod tests;
