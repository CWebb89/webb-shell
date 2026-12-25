use crate::backend::{BackendFuture, BackendResult, OperationExecution, PackageBackend};
use crate::operations::{
    DistributionCapabilities, OperationError, OperationKind, is_valid_arch_package,
    validate_kind_and_shape, validate_search_query,
};
use crate::process::{CommandPlan, OutputCallback, run_mutation_command, run_query_plan};
use serde::{Deserialize, Serialize};
use std::process::Command as StdCommand;
use std::time::Duration;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(60);
const TERMINATE_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ArchPackage {
    pub attribute: String,
    pub name: String,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub repository: String,
    #[serde(default)]
    pub installed: bool,
}

pub struct ArchBackend {
    pacman_program: String,
}

impl ArchBackend {
    pub fn new() -> Self {
        Self {
            pacman_program: String::from("pacman"),
        }
    }

    pub fn with_program(program: impl Into<String>) -> Self {
        Self {
            pacman_program: program.into(),
        }
    }

    fn search_plan(&self, query: &str) -> CommandPlan {
        CommandPlan::new(&self.pacman_program, ["-Ss", query])
    }

    fn install_plan(&self, package: &str) -> CommandPlan {
        CommandPlan::new(
            &self.pacman_program,
            ["-S", "--needed", "--noconfirm", package],
        )
    }

    fn remove_plan(&self, package: &str) -> CommandPlan {
        CommandPlan::new(&self.pacman_program, ["-Rns", "--noconfirm", package])
    }

    fn install_preview_plan(&self, package: &str) -> CommandPlan {
        CommandPlan::new(
            &self.pacman_program,
            [
                "-S",
                "--print",
                "--needed",
                "--print-format",
                "%r/%n %v",
                package,
            ],
        )
    }

    fn remove_preview_plan(&self, package: &str) -> CommandPlan {
        // pacman rejects --print together with --nosave (-n). -Rs previews the
        // same recursive package removal set; -n only controls .pacsave files.
        CommandPlan::new(
            &self.pacman_program,
            ["-Rs", "--print", "--print-format", "%r/%n %v", package],
        )
    }
}

impl Default for ArchBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl PackageBackend for ArchBackend {
    fn name(&self) -> &str {
        "pacman"
    }

    fn capabilities(&self) -> DistributionCapabilities {
        DistributionCapabilities {
            os: String::from("arch"),
            backend: self.name().to_string(),
            declarative: false,
            search: true,
            selected_packages: true,
            generations: false,
            operations: vec![
                OperationKind::Install.as_str().to_string(),
                OperationKind::Remove.as_str().to_string(),
            ],
            selected_packages_scope: String::from("explicit_installed"),
        }
    }

    fn selected_packages(&self) -> BackendResult<Vec<String>> {
        let output = StdCommand::new(&self.pacman_program)
            .arg("-Qqe")
            .output()
            .map_err(|error| format!("Failed to execute {}: {error}", self.pacman_program))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);

            return Err(format!(
                "{} exited with {}: {}",
                self.pacman_program,
                output.status,
                stderr.trim()
            ));
        }

        if output.stdout.len() > 8 * 1024 * 1024 {
            return Err(String::from("pacman output exceeded the configured limit"));
        }

        let contents = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
        let mut packages: Vec<String> = contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(String::from)
            .collect();

        packages.sort();
        packages.dedup();

        Ok(packages)
    }

    fn search<'a>(&'a self, query: &'a str) -> BackendFuture<'a, String> {
        Box::pin(async move {
            let query = validate_search_query(query).map_err(|error| error.format())?;

            if query.is_empty() {
                return Ok(String::from("[]"));
            }

            if query.starts_with('-') {
                return Err(String::from(
                    "invalid_query: Search query cannot start with '-'",
                ));
            }

            let plan = self.search_plan(query);
            let result = run_query_plan(&plan, SEARCH_TIMEOUT).await;

            if let Some(error) = result.spawn_error {
                return Err(error);
            }

            if result.timed_out {
                return Err(format!(
                    "{} search timed out after {} seconds",
                    self.pacman_program,
                    SEARCH_TIMEOUT.as_secs()
                ));
            }

            if result.output_truncated {
                return Err(format!(
                    "{} search output exceeded the configured limit; narrow the query",
                    self.pacman_program
                ));
            }

            if result.output_incomplete {
                return Err(format!(
                    "{} search output collection did not complete",
                    self.pacman_program
                ));
            }

            if result.exit_code == Some(1) && result.output.trim().is_empty() {
                return Ok(String::from("[]"));
            }

            if result.exit_code != Some(0) {
                let detail = result.output.trim();
                return Err(format!(
                    "pacman search failed (exit {}): {}",
                    result.exit_code.unwrap_or(-1),
                    if detail.is_empty() {
                        "no output from pacman"
                    } else {
                        detail
                    }
                ));
            }

            let packages = parse_search_output(&result.output)?;

            serde_json::to_string(&packages).map_err(|error| error.to_string())
        })
    }

    fn generations(&self) -> BackendFuture<'_, String> {
        Box::pin(async { Err(String::from("Generation management requires NixOS")) })
    }

    fn validate_operation(&self, kind: OperationKind, target: &str) -> Result<(), OperationError> {
        validate_kind_and_shape(kind.as_str(), target)?;

        if !matches!(kind, OperationKind::Install | OperationKind::Remove) {
            return Err(OperationError::invalid(
                "unsupported_operation",
                format!("{} is not supported on Arch Linux", kind.as_str()),
            ));
        }

        if !is_valid_arch_package(target) {
            return Err(OperationError::invalid(
                "invalid_target",
                "Invalid Arch package name",
            ));
        }

        Ok(())
    }

    fn preview_operation<'a>(
        &'a self,
        kind: OperationKind,
        target: &'a str,
    ) -> BackendFuture<'a, String> {
        Box::pin(async move {
            let target = target.trim();
            self.validate_operation(kind, target)
                .map_err(|error| error.format())?;

            let (plan, label, note) = match kind {
                OperationKind::Install => (
                    self.install_preview_plan(target),
                    "install",
                    "No database refresh (-Sy) or system upgrade (-Syu) is performed. The preview uses the current sync databases; if they are stale, pacman reports an error and no change is made.",
                ),
                OperationKind::Remove => (
                    self.remove_preview_plan(target),
                    "remove",
                    "The actual operation uses pacman -Rns: unneeded dependencies are removed recursively and configuration files are not saved as .pacsave. pacman does not permit --print with --nosave, so this preview uses -Rs --print for the same recursive package removal set.",
                ),
                _ => {
                    return Err(String::from(
                        "unsupported_operation: this operation is not supported on Arch Linux",
                    ));
                }
            };

            let result = run_query_plan(&plan, PREVIEW_TIMEOUT).await;

            if let Some(error) = result.spawn_error {
                return Err(error);
            }

            if result.timed_out {
                return Err(format!(
                    "{} preview timed out after {} seconds",
                    self.pacman_program,
                    PREVIEW_TIMEOUT.as_secs()
                ));
            }

            if result.output_truncated {
                return Err(format!(
                    "{} preview output exceeded the configured limit",
                    self.pacman_program
                ));
            }

            if result.output_incomplete {
                return Err(format!(
                    "{} preview output collection did not complete",
                    self.pacman_program
                ));
            }

            if result.exit_code != Some(0) {
                let detail = result.output.trim();
                return Err(format!(
                    "pacman preview failed (exit {}): {}",
                    result.exit_code.unwrap_or(-1),
                    if detail.is_empty() {
                        "no output from pacman"
                    } else {
                        detail
                    }
                ));
            }

            let lines: Vec<&str> = result
                .output
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            let planned = if lines.is_empty() {
                String::from("No package changes would be made.")
            } else {
                lines.join("\n")
            };

            Ok(format!(
                "pacman transaction preview ({label} {target}):\n{planned}\n\n{note}"
            ))
        })
    }

    fn execute_operation<'a>(
        &'a self,
        kind: OperationKind,
        target: &'a str,
        progress: Option<OutputCallback>,
    ) -> BackendFuture<'a, OperationExecution> {
        Box::pin(async move {
            let target = target.trim();

            self.validate_operation(kind, target)
                .map_err(|error| error.format())?;

            let plan = match kind {
                OperationKind::Install => self.install_plan(target),
                OperationKind::Remove => self.remove_plan(target),
                _ => {
                    return Ok(OperationExecution::failure(
                        "unsupported_operation",
                        format!("{} is not supported on Arch Linux", kind.as_str()),
                        String::new(),
                        false,
                        None,
                    ));
                }
            };

            let result = run_mutation_command(&plan, progress, TERMINATE_GRACE).await;

            if let Some(error) = result.spawn_error {
                return Ok(OperationExecution::failure(
                    "executable_unavailable",
                    error,
                    result.output,
                    result.output_truncated,
                    result.exit_code,
                )
                .with_output_incomplete(result.output_incomplete));
            }

            if result.success {
                return Ok(OperationExecution::success(
                    result.output,
                    result.output_truncated,
                    result.exit_code,
                )
                .with_output_incomplete(result.output_incomplete));
            }

            let lower = result.output.to_ascii_lowercase();
            let code = if lower.contains("unable to lock database") {
                "busy"
            } else if lower.contains("target not found") {
                "package_not_found"
            } else if lower.contains("breaks dependency")
                || lower.contains("could not satisfy dependencies")
                || lower.contains("conflicting dependencies")
            {
                "dependency_conflict"
            } else if lower.contains("database is inconsistent")
                || lower.contains("database is out of date")
                || lower.contains("invalid or corrupted database")
                || lower.contains("failed to synchronize database")
                || lower.contains("could not open file")
            {
                "database_error"
            } else {
                "pacman_failed"
            };

            Ok(OperationExecution::failure(
                code,
                format!(
                    "pacman exited with {}: {}",
                    result.exit_code.unwrap_or(-1),
                    crate::operations::truncate_for_log(result.output.trim())
                ),
                result.output,
                result.output_truncated,
                result.exit_code,
            )
            .with_output_incomplete(result.output_incomplete))
        })
    }

    fn lock_path(&self) -> &str {
        "/run/webb-shell-packages.lock"
    }
}

pub fn parse_search_output(contents: &str) -> Result<Vec<ArchPackage>, String> {
    let mut packages: Vec<ArchPackage> = Vec::new();

    for line in contents.lines() {
        if line.is_empty() {
            continue;
        }

        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(package) = packages.last_mut() {
                let description = line.trim();

                if !description.is_empty() {
                    if !package.description.is_empty() {
                        package.description.push(' ');
                    }

                    package.description.push_str(description);
                }
            }

            continue;
        }

        if line.starts_with("error:") {
            return Err(format!("pacman search error: {}", line.trim()));
        }

        if line.starts_with("::") || line.starts_with("warning:") {
            continue;
        }

        let mut header_parts = line.splitn(2, ' ');
        let qualified_name = header_parts.next().unwrap_or("");
        let rest = header_parts.next().unwrap_or("").trim();

        let (repository, name) = match qualified_name.split_once('/') {
            Some((repository, name)) => (repository.to_string(), name),
            None => (String::new(), qualified_name),
        };

        if name.is_empty() || rest.is_empty() {
            continue;
        }

        let version = rest.split_whitespace().next().unwrap_or("");
        let installed = rest.contains("[installed]");

        packages.push(ArchPackage {
            attribute: name.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            description: String::new(),
            repository,
            installed,
        });
    }

    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn temp_script(name: &str, body: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("webb-arch-test-{}-{}", name, std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(name);
        let temp_path = dir.join(format!(
            ".{name}.tmp-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::write(&temp_path, body).unwrap();
        let mut perms = fs::metadata(&temp_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&temp_path, perms).unwrap();
        fs::rename(&temp_path, &path).unwrap();
        path
    }

    #[test]
    fn parses_pacman_search_results() {
        let sample = r#"
extra/hello 2.12.1-1 [installed]
    A program that produces a familiar, friendly greeting
extra/hello-world 1.0-1
    Another package

core/linux 6.18.1-1
    The Linux kernel
"#;
        let packages = parse_search_output(sample).unwrap();

        assert_eq!(packages.len(), 3);
        assert_eq!(packages[0].attribute, "hello");
        assert_eq!(packages[0].version, "2.12.1-1");
        assert_eq!(packages[0].repository, "extra");
        assert!(packages[0].installed);
        assert!(packages[0].description.contains("friendly greeting"));
        assert_eq!(packages[1].attribute, "hello-world");
    }

    #[test]
    fn parses_repository_and_special_package_names() {
        let sample = r#"
extra/gtk3+ 3.24.0-1
    GTK toolkit
community/foo@bar 1.2.3-1
    Special name
"#;
        let packages = parse_search_output(sample).unwrap();
        assert_eq!(packages[0].attribute, "gtk3+");
        assert_eq!(packages[0].repository, "extra");
        assert_eq!(packages[1].attribute, "foo@bar");
        assert_eq!(packages[1].repository, "community");
    }

    #[test]
    fn parse_search_output_reports_error_lines() {
        let error = parse_search_output("error: database is corrupt\n").unwrap_err();
        assert!(error.contains("pacman search error"));
    }

    #[tokio::test]
    async fn search_handles_empty_query() {
        let backend = ArchBackend::with_program("/nonexistent/pacman");

        assert_eq!(backend.search("   ").await.unwrap(), "[]");
    }

    #[tokio::test]
    async fn search_distinguishes_no_matches_from_errors() {
        let no_match = temp_script(
            "pacman-nomatch",
            "#!/bin/sh\nif [ \"$1\" = \"-Ss\" ]; then exit 1; fi\nexit 2\n",
        );
        let backend = ArchBackend::with_program(no_match.to_string_lossy());
        assert_eq!(backend.search("zzz-no-such-package").await.unwrap(), "[]");

        let failing = temp_script(
            "pacman-search-error",
            "#!/bin/sh\nprintf 'error: failed to synchronize databases\\n' >&2\nexit 1\n",
        );
        let backend = ArchBackend::with_program(failing.to_string_lossy());
        let error = backend.search("hello").await.unwrap_err();
        assert!(error.contains("pacman search failed"));
        assert!(error.contains("failed to synchronize"));
    }

    #[tokio::test]
    async fn search_uses_pacman_and_parses_output() {
        let script = temp_script(
            "pacman-search",
            r#"#!/bin/sh
if [ "$1" = "-Ss" ] && [ "$2" = "hello" ]; then
  printf 'extra/hello 2.12-1 [installed]\n    Friendly greeting\n'
  exit 0
fi
exit 2
"#,
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());

        let result = backend.search("hello").await.unwrap();
        let packages: Vec<ArchPackage> = serde_json::from_str(&result).unwrap();

        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].attribute, "hello");
        assert_eq!(packages[0].repository, "extra");
        assert!(packages[0].installed);
    }

    #[tokio::test]
    async fn search_reports_missing_executable() {
        let backend = ArchBackend::with_program("/nonexistent/webb-pacman");

        let error = backend.search("hello").await.unwrap_err();

        assert!(error.contains("Failed to execute"));
    }

    #[test]
    fn selected_packages_uses_qqe_and_sorts() {
        let script = temp_script(
            "pacman-installed",
            r#"#!/bin/sh
if [ "$1" = "-Qqe" ]; then
  printf 'zsh\nfirefox\nfirefox\n'
  exit 0
fi
exit 2
"#,
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let packages = backend.selected_packages().unwrap();

        assert_eq!(packages, vec!["firefox", "zsh"]);
    }

    #[test]
    fn selected_packages_reports_missing_executable() {
        let backend = ArchBackend::with_program("/nonexistent/webb-pacman");

        assert!(backend.selected_packages().is_err());
    }

    #[tokio::test]
    async fn rejects_nixos_only_operations() {
        let backend = ArchBackend::new();

        assert_eq!(
            backend
                .validate_operation(OperationKind::Rebuild, "")
                .unwrap_err()
                .code,
            "unsupported_operation"
        );
    }

    #[tokio::test]
    async fn executes_install_without_sy() {
        let script = temp_script(
            "pacman-install",
            r#"#!/bin/sh
printf '%s\n' "$@" > /tmp/webb-pacman-install-args
exit 0
"#,
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let result = backend
            .execute_operation(OperationKind::Install, "hello", None)
            .await
            .unwrap();

        assert!(result.success);
        let args = fs::read_to_string("/tmp/webb-pacman-install-args").unwrap();
        assert!(args.contains("-S"));
        assert!(args.contains("--needed"));
        assert!(!args.contains("-Sy"));
        assert!(!args.contains("-Syu"));
        let _ = fs::remove_file("/tmp/webb-pacman-install-args");
    }

    #[tokio::test]
    async fn executes_remove_with_rns_and_noconfirm() {
        let dir = temp_dir("remove-args");
        let args_file = dir.join("args");
        let script = temp_script(
            "pacman-remove",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                args_file.display()
            ),
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let result = backend
            .execute_operation(OperationKind::Remove, "hello", None)
            .await
            .unwrap();

        assert!(result.success);
        let args = fs::read_to_string(&args_file).unwrap();
        assert!(args.lines().any(|line| line == "-Rns"));
        assert!(args.lines().any(|line| line == "--noconfirm"));
        assert!(args.lines().any(|line| line == "hello"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn install_rejects_option_like_package() {
        let backend = ArchBackend::new();

        assert!(
            backend
                .validate_operation(OperationKind::Install, "-Syu")
                .is_err()
        );
    }

    #[tokio::test]
    async fn preview_install_uses_print_and_never_refreshes_database() {
        let dir = temp_dir("preview-install");
        let args_file = dir.join("args");
        let script = temp_script(
            "pacman-preview-install",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf 'extra/cowsay 3.8.4-1\\nextra/hello 1.0-1\\n'\nexit 0\n",
                args_file.display()
            ),
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let preview = backend
            .preview_operation(OperationKind::Install, "cowsay")
            .await
            .unwrap();
        let args = fs::read_to_string(&args_file).unwrap();
        assert!(args.lines().any(|line| line == "--print"));
        assert!(args.lines().any(|line| line == "--needed"));
        assert!(!args.lines().any(|line| line == "-Sy"));
        assert!(!args.lines().any(|line| line == "-Syu"));
        assert!(preview.contains("extra/cowsay 3.8.4-1"));
        assert!(preview.contains("No database refresh"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn preview_remove_documents_dependency_removal_and_nosave() {
        let dir = temp_dir("preview-remove");
        let args_file = dir.join("args");
        let script = temp_script(
            "pacman-preview-remove",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf 'extra/hello 1.0-1\\n'\nexit 0\n",
                args_file.display()
            ),
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let preview = backend
            .preview_operation(OperationKind::Remove, "hello")
            .await
            .unwrap();
        let args = fs::read_to_string(&args_file).unwrap();
        assert!(args.lines().any(|line| line == "-Rs"));
        assert!(args.lines().any(|line| line == "--print"));
        assert!(!args.lines().any(|line| line == "-n"));
        assert!(preview.contains("-Rns"));
        assert!(preview.contains("pacsave"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn preview_reports_stale_database_without_mutating() {
        let script = temp_script(
            "pacman-preview-stale",
            "#!/bin/sh\nprintf 'error: target not found: hello\\n' >&2\nexit 1\n",
        );
        let backend = ArchBackend::with_program(script.to_string_lossy());
        let error = backend
            .preview_operation(OperationKind::Install, "hello")
            .await
            .unwrap_err();
        assert!(error.contains("pacman preview failed"));
        assert!(error.contains("target not found"));
    }

    #[tokio::test]
    async fn maps_pacman_transaction_errors() {
        let dir = temp_dir("error-map");
        let cases = [
            ("unable to lock database", "busy"),
            ("error: target not found: hello", "package_not_found"),
            (
                "error: failed to prepare transaction (could not satisfy dependencies)",
                "dependency_conflict",
            ),
            ("error: database is inconsistent", "database_error"),
        ];
        for (index, (message, expected)) in cases.iter().enumerate() {
            let script = temp_script(
                &format!("pacman-map-{index}"),
                &format!("#!/bin/sh\nprintf '%s\\n' '{}' >&2\nexit 1\n", message),
            );
            let backend = ArchBackend::with_program(script.to_string_lossy());
            let result = backend
                .execute_operation(OperationKind::Install, "hello", None)
                .await
                .unwrap();
            assert!(!result.success);
            assert_eq!(result.error_code.as_deref(), Some(*expected));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("webb-arch-dir-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
