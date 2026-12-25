use crate::process::run_command;
use std::env;
use std::path::PathBuf;
use std::time::Duration;

const HOSTNAME_TIMEOUT: Duration = Duration::from_secs(5);
const EVAL_TIMEOUT: Duration = Duration::from_secs(30);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(120);

pub struct NixConfig {
    config_dir: PathBuf,
    hostname: String,
}

impl NixConfig {
    pub async fn detect() -> Result<Self, String> {
        let config_dir = env::var("WEBB_NIXOS_CONFIG")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| String::from("/etc/nixos"));

        let hostname = match env::var("WEBB_NIXOS_HOST") {
            Ok(value) if !value.is_empty() => value,
            _ => run_command("uname", &["-n"], HOSTNAME_TIMEOUT).await?,
        };

        let config = Self {
            config_dir: PathBuf::from(config_dir),
            hostname,
        };

        config.validate()?;

        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        if !self.config_dir.join("flake.nix").is_file() {
            return Err(format!(
                "NixOS flake not found: {}",
                self.config_dir.display()
            ));
        }

        if !self.config_dir.join("flake.lock").is_file() {
            return Err(String::from("NixOS flake lock not found"));
        }

        Ok(())
    }

    fn nixpkgs_reference(&self) -> String {
        format!(
            "{}#nixosConfigurations.{}.pkgs.path",
            self.config_dir.display(),
            self.hostname
        )
    }

    pub async fn nixpkgs_path(&self) -> Result<String, String> {
        let reference = self.nixpkgs_reference();

        run_command(
            "nix",
            &["eval", "--raw", "--no-write-lock-file", &reference],
            EVAL_TIMEOUT,
        )
        .await
    }

    pub async fn search_raw(&self, query: &str) -> Result<String, String> {
        let query = query.trim();

        if query.is_empty() {
            return Ok(String::from("{}"));
        }

        let source_path = self.nixpkgs_path().await?;
        let source_reference = format!("path:{source_path}");

        run_command(
            "nix",
            &[
                "search",
                "--json",
                "--no-write-lock-file",
                &source_reference,
                "--",
                query,
            ],
            SEARCH_TIMEOUT,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_nixpkgs_reference() {
        let config = NixConfig {
            config_dir: PathBuf::from("/etc/nixos"),
            hostname: String::from("nixos-desktop"),
        };

        assert_eq!(
            config.nixpkgs_reference(),
            "/etc/nixos#nixosConfigurations.nixos-desktop.pkgs.path"
        );
    }

    #[test]
    fn supports_custom_configuration() {
        let config = NixConfig {
            config_dir: PathBuf::from("/tmp/test-nixos"),
            hostname: String::from("workstation"),
        };

        assert_eq!(
            config.nixpkgs_reference(),
            "/tmp/test-nixos#nixosConfigurations.workstation.pkgs.path"
        );
    }

    #[tokio::test]
    async fn empty_search_returns_empty_object() {
        let config = NixConfig {
            config_dir: PathBuf::from("/nonexistent"),
            hostname: String::from("test"),
        };

        let result = config.search_raw("").await.unwrap();

        assert_eq!(result, "{}");
    }

    #[tokio::test]
    async fn whitespace_search_returns_empty_object() {
        let config = NixConfig {
            config_dir: PathBuf::from("/nonexistent"),
            hostname: String::from("test"),
        };

        let result = config.search_raw("   ").await.unwrap();

        assert_eq!(result, "{}");
    }
}
