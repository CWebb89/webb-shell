//! Match the same command-line substrings as the shell's pgrep -f guard.
//! A process name alone loses wrappers and truncates gpu-screen-recorder.
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const GPU: &[u8] = b"gpu-screen-recorder";
const WF: &[u8] = b"wf-recorder";

fn matches(mut input: impl Read) -> io::Result<bool> {
    // Don't keep argv or assume it fits one read. NUL separators cannot
    // match either needle, just like spaces in pgrep's flattened command.
    let mut buf = [0u8; 8192];
    let mut kept = 0;
    loop {
        let n = input.read(&mut buf[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = kept + n;
        if [GPU, WF]
            .iter()
            .any(|name| buf[..end].windows(name.len()).any(|w| w == *name))
        {
            return Ok(true);
        }
        kept = end.min(GPU.len().max(WF.len()) - 1);
        buf.copy_within(end - kept..end, 0);
    }
}

pub fn active(proc_dir: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(proc_dir)? {
        let entry = entry?;
        if !entry.file_name().as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        // A process can exit between enumeration and open, or be hidden
        // from this unprivileged user. Skip it as pgrep does.
        if let Ok(file) = File::open(entry.path().join("cmdline")) {
            if matches(file).unwrap_or(false) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_command_lines() {
        for input in [
            &b"/usr/bin/gpu-screen-recorder\0-w\0screen\0"[..],
            b"wrapper\0/opt/wf-recorder\0",
            b"\xff\0bash\0-c\0exec gpu-screen-recorder -f 60",
        ] {
            assert!(matches(input).unwrap());
        }
        for input in [
            &b""[..],
            b"gpu-screen-reco",
            b"wf-\0recorder",
            b"pgrep\0-f\0gpu[-]screen-recorder|wf[-]recorder",
        ] {
            assert!(!matches(input).unwrap());
        }
        let mut long = vec![b'x'; 8190];
        long.extend_from_slice(GPU);
        assert!(matches(&long[..]).unwrap());
    }
}
