use std::fs;

pub fn detect_os() -> String {
    match fs::read_to_string("/etc/os-release") {
        Ok(contents) => parse_os_release(&contents),
        Err(_) => String::from("unknown"),
    }
}

fn parse_os_release(contents: &str) -> String {
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("ID=") {
            return value.trim_matches('"').to_string();
        }
    }

    String::from("unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_nixos() {
        let contents = "NAME=NixOS\nID=nixos";

        assert_eq!(parse_os_release(contents), "nixos");
    }

    #[test]
    fn detects_arch() {
        let contents = "NAME=Arch Linux\nID=arch";

        assert_eq!(parse_os_release(contents), "arch");
    }

    #[test]
    fn handles_quoted_id() {
        let contents = "ID=\"nixos\"";

        assert_eq!(parse_os_release(contents), "nixos");
    }

    #[test]
    fn handles_missing_id() {
        let contents = "NAME=Linux";

        assert_eq!(parse_os_release(contents), "unknown");
    }

    #[test]
    fn handles_empty_contents() {
        assert_eq!(parse_os_release(""), "unknown");
    }
}
