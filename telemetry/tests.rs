use super::*;

#[test]
fn load_is_an_interval_delta() {
    let mut cpu = Cpu::default();
    cpu.update("cpu  100 0 10 800 20 1 2 3 42 99");
    assert_eq!(cpu.usage, 0.0);
    cpu.update("cpu  110 0 10 875 35 1 2 3 44 99");
    assert_eq!(cpu.usage, 25.0);
    for line in [
        "cpu 110 0 10 875 35 1 2 3",
        "cpu 110 0 10 900 ? 1 2 3",
        "cpu0 120 0 10 900 35 1 2 3",
        "cpu 110",
        "cpu 18446744073709551615 1 0 0 0 0 0 0",
    ] {
        cpu.update(line);
        assert_eq!(cpu.usage, 25.0);
        assert_eq!(cpu.previous, Some((1036, 875)));
    }
    cpu.update("cpu 110 0 10 975 35 1 2 3");
    assert_eq!(cpu.usage, 0.0);
    cpu.update("cpu 110 0 10 975 45 1 2 3");
    assert_eq!(cpu.usage, 100.0);
    cpu.update("cpu 1 0 0 1 0 0 0 0");
    cpu.update("cpu 2 0 0 2 0 0 0 0");
    assert_eq!(cpu.usage, 50.0);
}

#[test]
fn recorder_tracks_external_processes_and_exit() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("webb-recorder-{}", std::process::id()));
    fs::create_dir(&root)?;
    let proc_dir = root.join("proc");
    let check = |expected: &[u8]| -> io::Result<()> {
        let mut out = Vec::new();
        serve(&b"record\n"[..], &mut out, &root, || unreachable!())?;
        assert_eq!(out, expected);
        Ok(())
    };
    check(b"null\n")?;
    for name in ["self", "100", "101"] {
        fs::create_dir_all(proc_dir.join(name))?;
    }
    fs::write(proc_dir.join("self/cmdline"), "wf-recorder")?;
    check(b"false\n")?;
    let first = proc_dir.join("100/cmdline");
    let other = proc_dir.join("101/cmdline");
    fs::write(&first, "gpu-screen-recorder")?;
    check(b"true\n")?;
    fs::write(&other, "wf-recorder")?;
    fs::remove_file(first)?;
    check(b"true\n")?;
    fs::write(other, "unrelated")?;
    check(b"false\n")?;
    fs::remove_dir_all(root)
}

#[test]
fn sensors_and_pipe() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("webb-telemetry-{}", std::process::id()));
    fs::create_dir(&root)?;
    fs::create_dir(root.join("proc"))?;
    let stat = root.join("proc/stat");
    let hwmon = root.join("sys/class/hwmon");
    fs::create_dir_all(&hwmon)?;
    let first = hwmon.join("hwmon1");
    let last = hwmon.join("hwmon9");
    assert_eq!(Sensors::discover(&hwmon).values(), ([0, 0, 0], false));

    fs::create_dir(&last)?;
    fs::create_dir(&first)?;
    fs::write(&stat, "cpu 10 0 0 50 0 0 0 0\ncpu0 1 2 3\n")?;
    fs::write(first.join("name"), "coretemp\n")?;
    fs::write(first.join("temp1_input"), "36000")?;
    fs::write(last.join("fan1_input"), "1600\n")?;
    assert_eq!(
        Sensors::discover(&hwmon).values(),
        ([36000, 1600, 0], false)
    );

    fs::write(first.join("fan2_input"), "1500")?;
    fs::write(first.join("fan1_input"), "1200")?;
    fs::write(last.join("temp2_input"), "51500\n")?;
    for label in ["Package id 0", "Tctl", "Tdie"] {
        fs::write(last.join("temp2_label"), label)?;
        assert_eq!(
            Sensors::discover(&hwmon).values(),
            ([51500, 1200, 1500], false)
        );
    }

    let mut response = Vec::new();
    serve(&b"poll\nignored\npoll\n"[..], &mut response, &root, || {
        panic!("bar must not read memory or disk")
    })?;
    assert_eq!(response, b"[0,51500,1200,1500]\n[0,51500,1200,1500]\n");

    response.clear();
    let mut count = 0;
    serve(
        &b"poll\nlock\nmonitor\npoll\n"[..],
        &mut response,
        &root,
        || {
            count += 1;
            (4096, 256, 9_000_000_000, 200)
        },
    )?;
    assert_eq!(count, 1);
    let gpu = r#"{"name":"","temp":null,"usage":null,"power":null,"active":0,"max":0}"#;
    assert_eq!(String::from_utf8(response).unwrap(), format!(
        "[0,51500,1200,1500]\n[0,51500,1200,1500,{gpu}]\n[0,51500,1200,1500,4096,256,9000000000,200,{gpu}]\n[0,51500,1200,1500]\n"
    ));

    let cached = Sensors::discover(&hwmon);
    fs::write(first.join("fan2_input"), "?")?;
    fs::rename(&last, hwmon.join("hwmon0"))?;
    assert_eq!(cached.values(), ([0, 1200, 0], true));
    assert_eq!(
        Sensors::discover(&hwmon).values(),
        ([51500, 1600, 1200], false)
    );
    fs::remove_dir_all(root)
}
