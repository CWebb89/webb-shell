use super::*;
use std::os::unix::fs::symlink;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn rc6_needs_two_valid_readings_from_the_same_device() {
    let mut gpu = Gpu::default();
    let card = Path::new("card1");
    let at = |s| UNIX_EPOCH + Duration::from_secs(s);
    assert_eq!(gpu.load(card, None, at(0)), 0.0);
    assert_eq!(gpu.load(card, None, at(5)), 0.0);
    assert_eq!(gpu.load(card, Some(0), at(10)), 0.0);
    assert_eq!(gpu.load(card, Some(0), at(15)), 100.0);
    assert_eq!(gpu.load(card, Some(3750), at(20)), 25.0);
    assert_eq!(gpu.load(card, Some(10), at(25)), 0.0);
    assert_eq!(gpu.load(card, Some(12), at(85)), 0.0);
    assert_eq!(gpu.load(card, Some(14), at(84)), 0.0);
    assert_eq!(gpu.load(Path::new("card2"), Some(16), at(89)), 0.0);
}

#[test]
fn only_a_confirmed_active_display_device_may_reach_nvml() -> std::io::Result<()> {
    let root = std::env::temp_dir().join(format!("webb-gpu-{}", std::process::id()));
    fs::create_dir(&root)?;
    let nv = root.join("bus/pci/drivers/nvidia/0000:01:00.0");
    fs::create_dir_all(nv.join("power"))?;
    fs::write(nv.join("class"), "0x030200\n")?;
    let status = nv.join("power/runtime_status");
    let mut gpu = Gpu::default();
    let never = |_: &Path| -> Option<Sample> { panic!("unsafe probe") };
    // No Intel card, unreadable status, suspended, or transitioning.
    assert_eq!(gpu.probe(&root, 40000, never).name, "");
    for state in ["unknown", "resuming", "suspending", "suspended"] {
        fs::write(&status, state)?;
        assert_eq!(gpu.probe(&root, 40000, never).name, "");
    }
    let card = root.join("class/drm/card1");
    fs::create_dir_all(card.join("device"))?;
    symlink("/drivers/i915", card.join("device/driver"))?;
    let no_clocks = gpu.probe(&root, 41500, never);
    assert_eq!(no_clocks.name, "Intel");
    assert_eq!(no_clocks.temp, 41.5);
    assert_eq!(no_clocks.usage, 0.0);
    fs::create_dir_all(card.join("gt/gt0"))?;
    fs::write(card.join("gt/gt0/rps_act_freq_mhz"), "250")?;
    fs::write(card.join("gt/gt0/rps_max_freq_mhz"), "1100")?;
    let gt = gpu.probe(&root, 41000, never);
    assert_eq!((gt.active, gt.max), (250, 1100));
    fs::write(card.join("gt_act_freq_mhz"), "300")?;
    fs::write(card.join("gt_max_freq_mhz"), "1200")?;
    fs::create_dir_all(card.join("power"))?;
    fs::write(card.join("power/rc6_residency_ms"), "5000")?;
    fs::write(&status, "active\n")?;
    fs::write(nv.join("class"), "0x040300")?;
    assert_eq!(gpu.probe(&root, 40000, never).name, "Intel");
    fs::write(nv.join("class"), "0x030000")?;
    let fallback = gpu.probe(&root, 40000, |_| None);
    assert_eq!((fallback.active, fallback.max), (300, 1200));
    assert!(gpu.previous.is_some());
    let active = gpu.probe(&root, 40000, |dev| {
        assert_eq!(dev, nv);
        Some(Sample {
            name: "NVIDIA".into(),
            ..Sample::default()
        })
    });
    assert_eq!(active.name, "NVIDIA");
    assert!(gpu.previous.is_none());
    fs::write(&status, "suspended")?;
    assert_eq!(gpu.probe(&root, 40000, never).usage, 0.0);

    fs::rename(&card, root.join("removed"))?;
    let amd = root.join("class/hwmon/hwmon0");
    fs::create_dir_all(amd.join("device"))?;
    symlink("/drivers/amdgpu", amd.join("device/driver"))?;
    fs::write(amd.join("name"), "amdgpu")?;
    fs::write(amd.join("temp1_input"), "48500")?;
    fs::write(amd.join("fan1_input"), "1000")?;
    assert_eq!(gpu.probe(&root, 40000, never).temp, 48.5);
    assert_eq!(
        crate::Sensors::discover(&root.join("class/hwmon"))
            .values()
            .0,
        [0; 3]
    );
    fs::remove_dir_all(root)
}
