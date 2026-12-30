//! "poll": bar only. "lock": bar + GPU. "monitor": bar + RAM/disk + optional package watts + GPU.
//! "record": independent recorder check; never samples hardware.
//! Quickshell schedules reads and closes the pipe on exit.
mod gpu;
mod monitor;
mod recorder;

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Default)]
struct Cpu {
    previous: Option<(u64, u64)>,
    usage: f64,
}

impl Cpu {
    fn counters(line: &str) -> Option<(u64, u64)> {
        let mut fields = line.split_ascii_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        // Guest time is already counted in user/nice. As in SysStats, only
        // idle is subtracted: iowait is part of the busy fraction.
        let mut ticks = [0u64; 8];
        for tick in &mut ticks {
            *tick = fields.next()?.parse().ok()?;
        }
        Some((
            ticks.into_iter().try_fold(0u64, u64::checked_add)?,
            ticks[3],
        ))
    }

    fn update(&mut self, line: &str) {
        let Some((total, idle)) = Self::counters(line) else {
            return;
        };
        if let Some((old_total, old_idle)) = self.previous.replace((total, idle)) {
            if total > old_total && idle >= old_idle {
                let elapsed = total - old_total;
                self.usage =
                    100.0 * elapsed.saturating_sub(idle - old_idle) as f64 / elapsed as f64;
            }
        }
    }
}

fn entries(dir: &Path, prefix: &str, suffix: &str) -> Vec<PathBuf> {
    let Ok(files) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = files
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(prefix) && name.ends_with(suffix)
        })
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

fn read(path: &Path) -> Option<i32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[derive(Default)]
struct Sensors {
    temperature: Option<PathBuf>,
    fans: Vec<PathBuf>,
}

impl Sensors {
    fn discover(hwmon: &Path) -> Self {
        let mut sensors = Self::default();
        let mut fallback = None;
        // Preserve the old shell glob order, not read_dir order. Cache the
        // underlying device paths rather than reusable hwmon class symlinks.
        for link in entries(hwmon, "hwmon", "") {
            let Ok(dir) = link.canonicalize() else {
                continue;
            };
            // Never touch discrete GPU sensor inputs during a bar poll.
            if gpu::is_gpu_sensor(&dir) {
                continue;
            }
            if sensors.temperature.is_none() {
                for label in entries(&dir, "temp", "_label") {
                    let text = fs::read_to_string(&label).unwrap_or_default();
                    if matches!(text.trim(), "Tctl" | "Tdie" | "Package id 0") {
                        let name = label.file_name().unwrap().to_string_lossy();
                        let input = dir.join(name.replace("_label", "_input"));
                        if input.is_file() {
                            sensors.temperature = Some(input);
                            break;
                        }
                    }
                }
                if fallback.is_none() {
                    let name = fs::read_to_string(dir.join("name")).unwrap_or_default();
                    let input = dir.join("temp1_input");
                    if matches!(name.trim(), "coretemp" | "k10temp") && input.is_file() {
                        fallback = Some(input);
                    }
                }
            }
            if sensors.fans.len() < 2 {
                sensors.fans.extend(
                    entries(&dir, "fan", "_input")
                        .into_iter()
                        .filter(|p| p.is_file())
                        .take(2 - sensors.fans.len()),
                );
            }
        }
        sensors.temperature = sensors.temperature.or(fallback);
        sensors
    }

    fn values(&self) -> ([i32; 3], bool) {
        let mut values = [0; 3];
        let mut failed = false;
        for (slot, path) in values.iter_mut().zip([
            self.temperature.as_ref(),
            self.fans.first(),
            self.fans.get(1),
        ]) {
            if let Some(path) = path {
                match read(path) {
                    Some(value) => *slot = value,
                    None => failed = true,
                }
            }
        }
        (values, failed)
    }
}

fn serve(
    input: impl BufRead,
    mut output: impl Write,
    root: &Path,
    mut details: impl FnMut() -> (u64, u64, u64, u64),
) -> io::Result<()> {
    let proc_dir = root.join("proc");
    let stat = proc_dir.join("stat");
    let sys = root.join("sys");
    let hwmon = sys.join("class/hwmon");
    let mut gpu = gpu::Gpu::default();
    let mut cpu = Cpu::default();
    let mut package = monitor::PackagePower::default();
    let mut sensors = Sensors::default();
    let mut refresh = Instant::now();
    for line in input.lines() {
        let request = line?;
        if request == "record" {
            let state = match recorder::active(&proc_dir) {
                Ok(true) => "true",
                Ok(false) => "false",
                Err(_) => "null",
            };
            writeln!(output, "{state}")?;
            output.flush()?;
            continue;
        }
        if !matches!(request.as_str(), "poll" | "lock" | "monitor") {
            continue;
        }
        if let Ok(file) = File::open(&stat) {
            let mut first = String::new();
            if BufReader::new(file).read_line(&mut first).is_ok() {
                cpu.update(&first);
            }
        }
        // Notice added sensors even on machines that started with no fans.
        if Instant::now() >= refresh {
            sensors = Sensors::discover(&hwmon);
            refresh = Instant::now() + Duration::from_secs(60);
        }
        let ([temp, fan1, fan2], failed) = sensors.values();
        if failed {
            refresh = Instant::now();
        }
        let mut frame = format!("[{},{temp},{fan1},{fan2}", cpu.usage);
        if request == "monitor" {
            let (ram, used, disk, taken) = details();
            frame.push_str(&format!(",{ram},{used},{disk},{taken}"));
            if let Some(watts) = package.sample(&sys, SystemTime::now()) {
                frame.push_str(&format!(",{watts:.3}"));
            }
        } else {
            package = monitor::PackagePower::default();
        }
        if request == "poll" {
            gpu = gpu::Gpu::default();
        } else {
            frame.push_str(&format!(",{}", gpu.sample(&sys, temp)));
        }
        writeln!(output, "{frame}]")?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    serve(
        io::stdin().lock(),
        io::stdout().lock(),
        Path::new("/"),
        monitor::sample,
    )
}

#[cfg(test)]
mod tests;
