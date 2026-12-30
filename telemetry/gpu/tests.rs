use super::*;
use std::os::unix::fs::symlink;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn rc6_needs_two_valid_readings_from_the_same_device() {
    let mut gpu = Gpu::default();
    let card = Path::new("card1");
    let at = |s| UNIX_EPOCH + Duration::from_secs(s);
    assert_eq!(gpu.load(card, None, at(0)), None);
    assert_eq!(gpu.load(card, None, at(5)), None);
    assert_eq!(gpu.load(card, Some(0), at(10)), None);
    assert_eq!(gpu.load(card, Some(0), at(15)), Some(100.0));
    assert_eq!(gpu.load(card, Some(3750), at(20)), Some(25.0));
    assert_eq!(gpu.load(card, Some(10), at(25)), None);
    assert_eq!(gpu.load(card, Some(12), at(85)), None);
    assert_eq!(gpu.load(card, Some(14), at(84)), None);
    assert_eq!(gpu.load(Path::new("card2"), Some(16), at(89)), None);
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
    let never = |_: &Path| -> Sample { panic!("unsafe probe") };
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
    assert_eq!(no_clocks.temp, Some(41.5));
    assert_eq!(no_clocks.usage, None);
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
    fs::write(nv.join("device"), "0x1fb9\n")?;
    fs::write(card.join("device/device"), "0x3e9b\n")?;
    fs::write(&status, "suspended")?;
    let intel = gpu.probe(&root, 40000, never);
    assert_eq!(intel.name, "Intel UHD Graphics 630");
    assert_eq!((intel.active, intel.max), (300, 1200));
    assert!(gpu.previous.is_some());

    fs::write(&status, "active\n")?;
    let active = gpu.sample(&root, 40000);
    assert_eq!(active.name, "NVIDIA Quadro T1000");
    assert_eq!(
        (active.temp, active.usage, active.power),
        (Some(52.0), Some(0.0), None)
    );
    assert_eq!(active.nvml_error, 0);
    assert_eq!(active.source, "0000:01:00.0");
    assert_ne!(active.source, intel.source);
    assert!(gpu.previous.is_none());

    // Model retrieval is independent of telemetry. The active device must
    // survive a completely missing NVML library without CPU package values.
    let missing = gpu.probe(&root, 40000, |_| Sample {
        nvml_error: -1,
        ..Sample::default()
    });
    assert_eq!(missing.name, active.name);
    assert_eq!(missing.temp, None);
    assert_eq!(missing.usage, None);

    // Simulate suspension between Rust selection and the shim's final guard.
    let raced = gpu.probe(&root, 40000, |path| {
        fs::write(&status, "suspended\n").unwrap();
        nvidia(path)
    });
    assert_eq!(raced.nvml_error, -4);
    assert_eq!(raced.temp, None);
    fs::write(&status, "active\n")?;

    // A sleeping peer vetoes normal initialization, not NVIDIA selection.
    let peer = root.join("bus/pci/drivers/nvidia/0000:02:00.0");
    fs::create_dir_all(peer.join("power"))?;
    fs::write(peer.join("class"), "0x030200")?;
    fs::write(peer.join("power/runtime_status"), "suspended")?;
    let skipped = gpu.probe(&root, 40000, never);
    assert_eq!(skipped.name, active.name);
    assert_eq!(skipped.temp, None);

    fs::remove_dir_all(&nv)?;
    fs::write(peer.join("device"), "0x1fb9")?;
    fs::write(peer.join("power/runtime_status"), "active\n")?;
    let failed = gpu.sample(&root, 40000);
    assert_eq!(failed.name, active.name);
    assert_eq!(failed.nvml_error, 6);
    assert_eq!((failed.active, failed.max), (0, 0));
    assert_eq!(
        (failed.temp, failed.usage, failed.power),
        (None, None, None)
    );
    assert!(failed.to_string().contains(r#""usage":null"#));
    assert!(gpu.previous.is_none());

    fs::write(peer.join("power/runtime_status"), "suspended")?;
    let back = gpu.probe(&root, 42000, never);
    assert_eq!(back.name, intel.name);
    assert_eq!(back.source, intel.source);
    assert_eq!((back.temp, back.usage), (Some(42.0), None));

    fs::rename(&card, root.join("removed"))?;
    let amd = root.join("class/hwmon/hwmon0");
    fs::create_dir_all(amd.join("device"))?;
    symlink("/drivers/amdgpu", amd.join("device/driver"))?;
    fs::write(amd.join("name"), "amdgpu")?;
    fs::write(amd.join("temp1_input"), "48500")?;
    fs::write(amd.join("fan1_input"), "1000")?;
    assert_eq!(gpu.probe(&root, 40000, never).temp, Some(48.5));
    assert_eq!(
        crate::Sensors::discover(&root.join("class/hwmon"))
            .values()
            .0,
        [0; 3]
    );
    fs::remove_dir_all(root)
}
