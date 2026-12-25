use crate::backend::{BackendFuture, BackendResult, OperationExecution, PackageBackend};
use crate::nixos::generations::get_generations;
use crate::nixos::model::parse_search_results;
use crate::nixos::search::NixConfig;
use crate::operations::{
    DistributionCapabilities, OperationError, OperationKind, is_valid_nix_attribute,
    validate_kind_and_shape,
};
use crate::process::{CommandPlan, OutputCallback, run_mutation_command, run_operation_command};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_CONFIG_DIR: &str = "/etc/nixos";
const PACKAGE_FILE_RELATIVE: &str = "modules/software/packages.json";
const TX_DIRECTORY: &str = ".webb-backend-tx";
const PACKAGE_JOURNAL_FILE: &str = "package-edit.json";
const UPDATE_JOURNAL_FILE: &str = "flake-update.json";
const JOURNAL_VERSION: u32 = 1;
const EVAL_TIMEOUT: Duration = Duration::from_secs(300);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(600);
const TERMINATE_GRACE: Duration = Duration::from_secs(15);

static TX_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct FileMetadata {
    mode: u32,
    uid: u32,
    gid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct TransactionJournal {
    version: u32,
    kind: String,
    path: String,
    metadata: FileMetadata,
    original: Vec<u8>,
    candidate: Option<Vec<u8>>,
    backup_path: Option<String>,
}

enum RestoreError {
    ConcurrentModified(String),
    Io(String),
}

pub struct NixBackend {
    config_dir: PathBuf,
    hostname: String,
    nix_program: String,
    rebuild_program: String,
    recovery_issue: Mutex<Option<String>>,
}

impl NixBackend {
    pub fn new() -> Self {
        let config_dir = env::var("WEBB_NIXOS_CONFIG")
            .ok()
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_DIR));

        let hostname = env::var("WEBB_NIXOS_HOST")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(read_hostname);

        Self {
            config_dir,
            hostname,
            nix_program: String::from("nix"),
            rebuild_program: String::from("nixos-rebuild"),
            recovery_issue: Mutex::new(None),
        }
    }

    pub fn with_paths(
        config_dir: PathBuf,
        hostname: String,
        nix_program: String,
        rebuild_program: String,
    ) -> Self {
        Self {
            config_dir,
            hostname,
            nix_program,
            rebuild_program,
            recovery_issue: Mutex::new(None),
        }
    }

    pub fn recovery_error(&self) -> Option<String> {
        self.recovery_issue.lock().unwrap().clone()
    }

    fn require_recovered(&self) -> Result<(), String> {
        if let Some(error) = self.recovery_error() {
            return Err(format!(
                "recovery_failed: unresolved configuration transaction: {error}"
            ));
        }
        Ok(())
    }

    pub fn package_file(&self) -> PathBuf {
        self.config_dir.join(PACKAGE_FILE_RELATIVE)
    }

    fn eval_plan(&self) -> CommandPlan {
        CommandPlan::new(
            &self.nix_program,
            [
                "eval",
                "--raw",
                "--no-write-lock-file",
                &format!(
                    "{}#nixosConfigurations.{}.config.system.build.toplevel.drvPath",
                    self.config_dir.display(),
                    self.hostname
                ),
            ],
        )
    }

    fn update_plan(&self) -> CommandPlan {
        CommandPlan::new(
            &self.nix_program,
            [
                "flake",
                "update",
                "--flake",
                &self.config_dir.display().to_string(),
            ],
        )
    }

    fn rebuild_plan(&self) -> CommandPlan {
        CommandPlan::new(
            &self.rebuild_program,
            [
                "switch",
                "--flake",
                &format!("{}#{}", self.config_dir.display(), self.hostname),
            ],
        )
    }

    fn rollback_plan(&self) -> CommandPlan {
        CommandPlan::new(&self.rebuild_program, ["switch", "--rollback"])
    }

    fn validate_configuration(&self) -> Result<(), String> {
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
}

impl Default for NixBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl PackageBackend for NixBackend {
    fn name(&self) -> &str {
        "nix"
    }

    fn capabilities(&self) -> DistributionCapabilities {
        DistributionCapabilities {
            os: String::from("nixos"),
            backend: self.name().to_string(),
            declarative: true,
            search: true,
            selected_packages: true,
            generations: true,
            operations: vec![
                OperationKind::Install.as_str().to_string(),
                OperationKind::Remove.as_str().to_string(),
                OperationKind::Rebuild.as_str().to_string(),
                OperationKind::Update.as_str().to_string(),
                OperationKind::Rollback.as_str().to_string(),
            ],
            selected_packages_scope: String::from("declarative_selection"),
        }
    }

    fn selected_packages(&self) -> BackendResult<Vec<String>> {
        self.require_recovered()?;
        let path = self.package_file();
        let contents = fs::read_to_string(&path).map_err(|error| {
            format!(
                "Selected package file unavailable at {}: {error}",
                path.display()
            )
        })?;

        parse_selected_packages(&contents).map_err(|error| error.to_string())
    }

    fn search<'a>(&'a self, query: &'a str) -> BackendFuture<'a, String> {
        Box::pin(async move {
            let query =
                crate::operations::validate_search_query(query).map_err(|error| error.format())?;

            if query.is_empty() {
                return Ok(String::from("[]"));
            }

            let config = NixConfig::detect().await?;
            let raw = config.search_raw(query).await?;
            let packages = parse_search_results(&raw, query)?;

            serde_json::to_string(&packages).map_err(|error| error.to_string())
        })
    }

    fn generations(&self) -> BackendFuture<'_, String> {
        Box::pin(async {
            let generations = get_generations().await?;

            serde_json::to_string(&generations).map_err(|error| error.to_string())
        })
    }

    fn validate_operation(&self, kind: OperationKind, target: &str) -> Result<(), OperationError> {
        validate_kind_and_shape(kind.as_str(), target)?;

        if kind.requires_target() && !is_valid_nix_attribute(target.trim()) {
            return Err(OperationError::invalid(
                "invalid_target",
                "Invalid package attribute",
            ));
        }

        Ok(())
    }

    fn recover(&self) -> BackendResult<()> {
        match recover_pending_transactions(&self.config_dir) {
            Ok(()) => {
                *self.recovery_issue.lock().unwrap() = None;
                Ok(())
            }
            Err(error) => {
                *self.recovery_issue.lock().unwrap() = Some(error.clone());
                Err(error)
            }
        }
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
            self.require_recovered()?;

            match kind {
                OperationKind::Install | OperationKind::Remove => {
                    let path = self.package_file();
                    let original_text = fs::read_to_string(&path).map_err(|error| {
                        format!(
                            "Failed to read package selection {}: {error}",
                            path.display()
                        )
                    })?;
                    let mut packages: Vec<String> = serde_json::from_str(&original_text)
                        .map_err(|error| format!("Invalid package selection JSON: {error}"))?;
                    match kind {
                        OperationKind::Install => {
                            packages.push(target.to_string());
                            packages.sort();
                            packages.dedup();
                        }
                        OperationKind::Remove => {
                            if !packages.iter().any(|package| package == target) {
                                return Err(format!(
                                    "package_not_selected: {target} is not managed by Webb-shell"
                                ));
                            }
                            packages.retain(|package| package != target);
                        }
                        _ => unreachable!(),
                    }
                    let candidate = format!(
                        "{}\n",
                        serde_json::to_string_pretty(&packages)
                            .map_err(|error| error.to_string())?
                    );
                    Ok(format!(
                        "NixOS package selection preview ({kind} {target}):\n{candidate}\nThe candidate list will be validated with nix eval before it is kept. A rebuild is required to apply it to the running system.",
                        kind = kind.as_str()
                    ))
                }
                OperationKind::Rebuild => Ok(format!(
                    "NixOS rebuild preview: will run nixos-rebuild switch --flake {}#{} to build and activate the current configuration. This can download packages and restart services.",
                    self.config_dir.display(),
                    self.hostname
                )),
                OperationKind::Update => Ok(format!(
                    "NixOS flake update preview: will back up {} and update flake inputs in {}. It will not switch the running system; a rebuild is required afterwards.",
                    self.config_dir.join("flake.lock").display(),
                    self.config_dir.display()
                )),
                OperationKind::Rollback => Ok(String::from(
                    "NixOS rollback preview: will run nixos-rebuild switch --rollback to activate the previous generation. Configuration files and flake.lock are not reverted.",
                )),
            }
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

            if let Err(error) = self.require_recovered() {
                return Ok(OperationExecution::failure(
                    "recovery_failed",
                    error,
                    String::new(),
                    false,
                    None,
                ));
            }

            match kind {
                OperationKind::Install | OperationKind::Remove => {
                    self.execute_package_edit(kind, target, progress).await
                }
                OperationKind::Rebuild => self.execute_rebuild(progress).await,
                OperationKind::Update => self.execute_update(progress).await,
                OperationKind::Rollback => self.execute_rollback(progress).await,
            }
        })
    }
}

impl NixBackend {
    async fn execute_package_edit(
        &self,
        kind: OperationKind,
        target: &str,
        progress: Option<OutputCallback>,
    ) -> BackendResult<OperationExecution> {
        let path = self.package_file();
        let original_bytes = fs::read(&path).map_err(|error| {
            format!(
                "Failed to read package selection {}: {error}",
                path.display()
            )
        })?;
        let original_text =
            String::from_utf8(original_bytes.clone()).map_err(|error| error.to_string())?;
        let metadata = file_metadata(&path)?;

        let mut packages: Vec<String> = serde_json::from_str(&original_text)
            .map_err(|error| format!("Invalid package selection JSON: {error}"))?;

        match kind {
            OperationKind::Install => {
                packages.push(target.to_string());
                packages.sort();
                packages.dedup();
            }
            OperationKind::Remove => {
                if !packages.iter().any(|package| package == target) {
                    return Ok(OperationExecution::failure(
                        "package_not_selected",
                        format!("{target} is not managed by Webb-shell"),
                        String::new(),
                        false,
                        None,
                    ));
                }

                packages.retain(|package| package != target);
            }
            _ => unreachable!(),
        }

        let candidate = format!(
            "{}\n",
            serde_json::to_string_pretty(&packages).map_err(|e| e.to_string())?
        );
        let candidate_bytes = candidate.as_bytes().to_vec();
        let proposed = format!(
            "Proposed package selection:\n{candidate}\nValidating NixOS configuration...\n"
        );

        if let Some(callback) = &progress {
            callback(&proposed);
        }

        let journal = TransactionJournal {
            version: JOURNAL_VERSION,
            kind: String::from("package_edit"),
            path: path.to_string_lossy().to_string(),
            metadata,
            original: original_bytes.clone(),
            candidate: Some(candidate_bytes.clone()),
            backup_path: None,
        };

        if let Err(error) = write_journal(&self.config_dir, PACKAGE_JOURNAL_FILE, &journal) {
            return Ok(OperationExecution::failure(
                "backup_failed",
                format!("Failed to preserve original package configuration: {error}"),
                String::new(),
                false,
                None,
            ));
        }

        match fs::read(&path) {
            Ok(current) if current == original_bytes => {}
            Ok(_) => {
                let _ = archive_conflict_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                return Ok(OperationExecution::failure(
                    "concurrent_modification",
                    "Package selection changed externally before the candidate was written",
                    String::new(),
                    false,
                    None,
                ));
            }
            Err(error) => {
                let _ = remove_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                return Ok(OperationExecution::failure(
                    "configuration_write_failed",
                    format!("Failed to re-read package selection: {error}"),
                    String::new(),
                    false,
                    None,
                ));
            }
        }

        if let Err(error) = atomic_write_owned(&path, &candidate_bytes, metadata) {
            let candidate_landed = fs::read(&path)
                .map(|current| current == candidate_bytes)
                .unwrap_or(false);

            if candidate_landed {
                match restore_package_original(&path, &journal) {
                    Ok(()) => {
                        let _ = remove_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                    }
                    Err(RestoreError::ConcurrentModified(reason)) => {
                        let _ = archive_conflict_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                        return Ok(OperationExecution::failure(
                            "concurrent_modification",
                            format!(
                                "Package selection was modified externally after candidate write: {reason}"
                            ),
                            String::new(),
                            false,
                            None,
                        ));
                    }
                    Err(RestoreError::Io(restore_error)) => {
                        return Ok(OperationExecution::uncertain(
                            "restore_failed",
                            format!(
                                "Failed to write candidate and failed to restore original configuration: {restore_error}"
                            ),
                            String::new(),
                            false,
                            false,
                            None,
                        ));
                    }
                }
            } else {
                let _ = remove_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
            }

            return Ok(OperationExecution::failure(
                "configuration_write_failed",
                format!("Failed to write package selection: {error}"),
                String::new(),
                false,
                None,
            ));
        }

        let plan = self.eval_plan();
        let result = run_operation_command(&plan, EVAL_TIMEOUT, progress, TERMINATE_GRACE).await;

        let mut output = format!("{proposed}{}", result.output);
        let mut truncated = result.output_truncated;
        crate::operations::append_limited_output(&mut output, &mut truncated, "");

        if result.spawn_error.is_some() || result.timed_out || !result.success {
            let (code, message) = if let Some(error) = result.spawn_error.clone() {
                (String::from("executable_unavailable"), error)
            } else if result.timed_out {
                (
                    String::from("execution_timeout"),
                    format!(
                        "nix eval timed out after {} seconds",
                        EVAL_TIMEOUT.as_secs()
                    ),
                )
            } else {
                (
                    String::from("nix_eval_failed"),
                    format!(
                        "NixOS configuration validation failed: {}",
                        crate::operations::truncate_for_log(result.output.trim())
                    ),
                )
            };

            return match restore_package_original(&path, &journal) {
                Ok(()) => {
                    let _ = remove_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                    Ok(OperationExecution::failure(
                        &code,
                        message,
                        output,
                        truncated,
                        result.exit_code,
                    ))
                }
                Err(RestoreError::ConcurrentModified(reason)) => {
                    let _ = archive_conflict_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                    Ok(OperationExecution::failure(
                        "concurrent_modification",
                        format!(
                            "Validation failed ({message}) and package selection was modified externally; original not restored: {reason}"
                        ),
                        output,
                        truncated,
                        result.exit_code,
                    ))
                }
                Err(RestoreError::Io(error)) => Ok(OperationExecution::uncertain(
                    "restore_failed",
                    format!(
                        "Validation failed ({message}) and restoring the original package selection failed: {error}"
                    ),
                    output,
                    truncated,
                    result.output_incomplete,
                    result.exit_code,
                )),
            };
        }

        match fs::read(&path) {
            Ok(current) if current == candidate_bytes => {}
            Ok(_) => {
                let _ = archive_conflict_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                return Ok(OperationExecution::failure(
                    "concurrent_modification",
                    "Package selection was modified externally during validation; candidate not accepted",
                    output,
                    truncated,
                    result.exit_code,
                ));
            }
            Err(error) => {
                let _ = archive_conflict_journal(&self.config_dir, PACKAGE_JOURNAL_FILE);
                return Ok(OperationExecution::failure(
                    "concurrent_modification",
                    format!(
                        "Package selection disappeared during validation and was not recreated: {error}"
                    ),
                    output,
                    truncated,
                    result.exit_code,
                ));
            }
        }

        if let Err(error) = remove_journal(&self.config_dir, PACKAGE_JOURNAL_FILE) {
            return Ok(OperationExecution::uncertain(
                "journal_cleanup_failed",
                format!(
                    "Validated configuration could not finalize its transaction journal: {error}"
                ),
                output,
                truncated,
                result.output_incomplete,
                result.exit_code,
            ));
        }

        Ok(OperationExecution::success(
            output,
            truncated,
            result.exit_code,
        ))
    }

    async fn execute_rebuild(
        &self,
        progress: Option<OutputCallback>,
    ) -> BackendResult<OperationExecution> {
        if let Err(error) = self.validate_configuration() {
            return Ok(OperationExecution::failure(
                "configuration_invalid",
                error,
                String::new(),
                false,
                None,
            ));
        }

        let result = run_mutation_command(&self.rebuild_plan(), progress, TERMINATE_GRACE).await;
        self.mutation_result(result, "rebuild_failed", "nixos-rebuild")
    }

    async fn execute_rollback(
        &self,
        progress: Option<OutputCallback>,
    ) -> BackendResult<OperationExecution> {
        if let Err(error) = self.validate_configuration() {
            return Ok(OperationExecution::failure(
                "configuration_invalid",
                error,
                String::new(),
                false,
                None,
            ));
        }

        let result = run_mutation_command(&self.rollback_plan(), progress, TERMINATE_GRACE).await;
        self.mutation_result(result, "rollback_failed", "nixos-rebuild")
    }

    fn mutation_result(
        &self,
        result: crate::process::OperationCommandResult,
        failure_code: &str,
        program_label: &str,
    ) -> BackendResult<OperationExecution> {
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

        Ok(OperationExecution::failure(
            failure_code,
            format!(
                "{program_label} exited with {}: {}",
                result.exit_code.unwrap_or(-1),
                crate::operations::truncate_for_log(result.output.trim())
            ),
            result.output,
            result.output_truncated,
            result.exit_code,
        )
        .with_output_incomplete(result.output_incomplete))
    }

    async fn execute_update(
        &self,
        progress: Option<OutputCallback>,
    ) -> BackendResult<OperationExecution> {
        if let Err(error) = self.validate_configuration() {
            return Ok(OperationExecution::failure(
                "configuration_invalid",
                error,
                String::new(),
                false,
                None,
            ));
        }

        let lock_path = self.config_dir.join("flake.lock");
        let original_lock = fs::read(&lock_path).map_err(|error| {
            format!("Failed to read flake.lock {}: {error}", lock_path.display())
        })?;
        let metadata = file_metadata(&lock_path)?;

        match fs::read(&lock_path) {
            Ok(current) if current == original_lock => {}
            Ok(_) => {
                return Ok(OperationExecution::failure(
                    "concurrent_modification",
                    "flake.lock changed externally before the update started",
                    String::new(),
                    false,
                    None,
                ));
            }
            Err(error) => {
                return Ok(OperationExecution::failure(
                    "backup_failed",
                    format!("Failed to re-read flake.lock: {error}"),
                    String::new(),
                    false,
                    None,
                ));
            }
        }

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut backup_path = self
            .config_dir
            .join(format!("flake.lock.backup-{timestamp}"));

        if backup_path.exists() {
            let mut suffix = 1;
            while backup_path.exists() {
                backup_path = self
                    .config_dir
                    .join(format!("flake.lock.backup-{timestamp}-{suffix}"));
                suffix += 1;
            }
        }

        let backup_summary = format!(
            "Backing up flake.lock to {}\nUpdating flake inputs...\n",
            backup_path.display()
        );

        if let Some(callback) = &progress {
            callback(&backup_summary);
        }

        if let Err(error) = atomic_write_owned(&backup_path, &original_lock, metadata) {
            return Ok(OperationExecution::failure(
                "backup_failed",
                format!("Failed to back up flake.lock: {error}"),
                String::new(),
                false,
                None,
            ));
        }

        let journal = TransactionJournal {
            version: JOURNAL_VERSION,
            kind: String::from("flake_update"),
            path: lock_path.to_string_lossy().to_string(),
            metadata,
            original: original_lock.clone(),
            candidate: None,
            backup_path: Some(backup_path.to_string_lossy().to_string()),
        };

        if let Err(error) = write_journal(&self.config_dir, UPDATE_JOURNAL_FILE, &journal) {
            return Ok(OperationExecution::failure(
                "backup_failed",
                format!("Failed to record flake.lock transaction journal: {error}"),
                String::new(),
                false,
                None,
            ));
        }

        let plan = self.update_plan();
        let result = run_operation_command(&plan, UPDATE_TIMEOUT, progress, TERMINATE_GRACE).await;

        let mut output = format!("{backup_summary}{}", result.output);
        let mut truncated = result.output_truncated;

        let update_failed = result.spawn_error.is_some() || result.timed_out || !result.success;
        let invalid_lock = if !update_failed {
            match fs::read(&lock_path) {
                Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                    Ok(_) => false,
                    Err(error) => {
                        crate::operations::append_limited_output(
                            &mut output,
                            &mut truncated,
                            &format!("\nUpdated flake.lock is not valid JSON: {error}\n"),
                        );
                        true
                    }
                },
                Err(error) => {
                    crate::operations::append_limited_output(
                        &mut output,
                        &mut truncated,
                        &format!("\nUpdated flake.lock could not be read: {error}\n"),
                    );
                    true
                }
            }
        } else {
            false
        };

        if update_failed || invalid_lock {
            match restore_update_lock(&lock_path, &journal) {
                Ok(()) => {
                    let _ = remove_journal(&self.config_dir, UPDATE_JOURNAL_FILE);
                    crate::operations::append_limited_output(
                        &mut output,
                        &mut truncated,
                        "\nFlake update failed; previous flake.lock restored.\n",
                    );
                }
                Err(RestoreError::ConcurrentModified(reason)) => {
                    let _ = archive_conflict_journal(&self.config_dir, UPDATE_JOURNAL_FILE);
                    return Ok(OperationExecution::uncertain(
                        "restore_failed",
                        format!("Flake update failed and flake.lock restore was refused: {reason}"),
                        output,
                        truncated,
                        result.output_incomplete,
                        result.exit_code,
                    ));
                }
                Err(RestoreError::Io(error)) => {
                    return Ok(OperationExecution::uncertain(
                        "restore_failed",
                        format!("Flake update failed and flake.lock restore failed: {error}"),
                        output,
                        truncated,
                        result.output_incomplete,
                        result.exit_code,
                    ));
                }
            }

            if let Some(error) = result.spawn_error {
                return Ok(OperationExecution::failure(
                    "executable_unavailable",
                    error,
                    output,
                    truncated,
                    result.exit_code,
                )
                .with_output_incomplete(result.output_incomplete));
            }

            if result.timed_out {
                return Ok(OperationExecution::failure(
                    "execution_timeout",
                    format!(
                        "nix flake update timed out after {} seconds",
                        UPDATE_TIMEOUT.as_secs()
                    ),
                    output,
                    truncated,
                    result.exit_code,
                )
                .with_output_incomplete(result.output_incomplete));
            }

            if invalid_lock {
                return Ok(OperationExecution::failure(
                    "flake_lock_invalid",
                    "Updated flake.lock was not valid JSON; previous lock restored",
                    output,
                    truncated,
                    result.exit_code,
                )
                .with_output_incomplete(result.output_incomplete));
            }

            return Ok(OperationExecution::failure(
                "flake_update_failed",
                format!(
                    "nix flake update failed: {}",
                    crate::operations::truncate_for_log(result.output.trim())
                ),
                output,
                truncated,
                result.exit_code,
            )
            .with_output_incomplete(result.output_incomplete));
        }

        if let Err(error) = remove_journal(&self.config_dir, UPDATE_JOURNAL_FILE) {
            return Ok(OperationExecution::uncertain(
                "journal_cleanup_failed",
                format!("Flake update succeeded but transaction journal cleanup failed: {error}"),
                output,
                truncated,
                result.output_incomplete,
                result.exit_code,
            ));
        }

        crate::operations::append_limited_output(
            &mut output,
            &mut truncated,
            &format!(
                "\nFlake inputs updated. Previous lock: {}\nA rebuild is required to apply these changes.\n",
                backup_path.display()
            ),
        );

        Ok(
            OperationExecution::success(output, truncated, result.exit_code)
                .with_output_incomplete(result.output_incomplete),
        )
    }
}

fn read_hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|value| value.trim().to_string())
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| String::from("nixos"))
}

fn file_metadata(path: &Path) -> Result<FileMetadata, String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    Ok(FileMetadata {
        mode: metadata.mode() & 0o7777,
        uid: metadata.uid(),
        gid: metadata.gid(),
    })
}

fn atomic_write_owned(path: &Path, contents: &[u8], metadata: FileMetadata) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("Target path has no parent directory"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| String::from("Target path has no filename"))?;

    let mut attempt = 0u32;
    let (temp_path, mut file) = loop {
        let nonce = format!(
            "{}-{}-{}-{}",
            now_nanos_for_file(),
            std::process::id(),
            TX_TEMP_SEQ.fetch_add(1, Ordering::SeqCst),
            attempt
        );
        let temp_path = parent.join(format!(".{file_name}.tmp-{nonce}"));
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp_path)
        {
            Ok(file) => break (temp_path, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 64 => {
                attempt += 1;
            }
            Err(error) => return Err(error.to_string()),
        }
    };

    let mut renamed = false;
    let result = (|| -> Result<(), String> {
        file.write_all(contents)
            .map_err(|error| error.to_string())?;

        let chown_result = unsafe { libc::fchown(file.as_raw_fd(), metadata.uid, metadata.gid) };
        if chown_result != 0 {
            return Err(format!(
                "Unable to preserve ownership: {}",
                std::io::Error::last_os_error()
            ));
        }

        let chmod_result = unsafe { libc::fchmod(file.as_raw_fd(), metadata.mode as libc::mode_t) };
        if chmod_result != 0 {
            return Err(format!(
                "Unable to preserve permissions: {}",
                std::io::Error::last_os_error()
            ));
        }

        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        fs::rename(&temp_path, path).map_err(|error| error.to_string())?;
        renamed = true;
        fsync_directory(parent)?;
        Ok(())
    })();

    if result.is_err() && !renamed {
        let _ = fs::remove_file(&temp_path);
    }

    result
}

fn now_nanos_for_file() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn fsync_directory(parent: &Path) -> Result<(), String> {
    let directory = File::open(parent).map_err(|error| error.to_string())?;
    directory.sync_all().map_err(|error| error.to_string())
}

fn write_journal(
    config_dir: &Path,
    name: &str,
    journal: &TransactionJournal,
) -> Result<(), String> {
    let tx_dir = config_dir.join(TX_DIRECTORY);

    if !tx_dir.exists() {
        fs::create_dir_all(&tx_dir).map_err(|error| error.to_string())?;
        fs::set_permissions(&tx_dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        fsync_directory(config_dir)?;
    }

    let journal_path = tx_dir.join(name);
    if journal_path.exists() {
        return Err(format!(
            "Unresolved transaction journal already exists at {}",
            journal_path.display()
        ));
    }

    let payload = serde_json::to_string(journal).map_err(|error| error.to_string())?;
    let mut attempt = 0u32;
    let (temp_path, mut file) = loop {
        let nonce = format!(
            "{}-{}-{}-{}",
            now_nanos_for_file(),
            std::process::id(),
            TX_TEMP_SEQ.fetch_add(1, Ordering::SeqCst),
            attempt
        );
        let temp_path = tx_dir.join(format!(".{name}.tmp-{nonce}"));
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp_path)
        {
            Ok(file) => break (temp_path, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 64 => {
                attempt += 1;
            }
            Err(error) => return Err(error.to_string()),
        }
    };

    let mut renamed = false;
    let result = (|| -> Result<(), String> {
        file.write_all(payload.as_bytes())
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
        fs::rename(&temp_path, &journal_path).map_err(|error| error.to_string())?;
        renamed = true;
        fsync_directory(&tx_dir)?;
        Ok(())
    })();

    if result.is_err() && !renamed {
        let _ = fs::remove_file(&temp_path);
    }

    result
}

fn remove_journal(config_dir: &Path, name: &str) -> Result<(), String> {
    let tx_dir = config_dir.join(TX_DIRECTORY);
    let journal_path = tx_dir.join(name);
    match fs::remove_file(&journal_path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    fsync_directory(&tx_dir)
}

fn archive_conflict_journal(config_dir: &Path, name: &str) -> Result<(), String> {
    let tx_dir = config_dir.join(TX_DIRECTORY);
    let journal_path = tx_dir.join(name);
    if !journal_path.exists() {
        return Ok(());
    }
    let target = tx_dir.join(format!(
        "conflict-{}-{}-{}.json",
        name.trim_end_matches(".json"),
        now_nanos_for_file(),
        TX_TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    fs::rename(&journal_path, &target).map_err(|error| error.to_string())?;
    fsync_directory(&tx_dir)
}

fn restore_package_original(path: &Path, journal: &TransactionJournal) -> Result<(), RestoreError> {
    let current = match fs::read(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(RestoreError::ConcurrentModified(String::from(
                "configuration file was removed externally",
            )));
        }
        Err(error) => return Err(RestoreError::Io(error.to_string())),
    };

    if current == journal.original {
        return Ok(());
    }

    let candidate = journal.candidate.as_ref().ok_or_else(|| {
        RestoreError::Io(String::from(
            "package transaction journal lacks candidate data",
        ))
    })?;

    if current != *candidate {
        return Err(RestoreError::ConcurrentModified(String::from(
            "configuration file no longer matches the original or candidate contents",
        )));
    }

    atomic_write_owned(path, &journal.original, journal.metadata).map_err(RestoreError::Io)?;

    let restored = fs::read(path).map_err(|error| RestoreError::Io(error.to_string()))?;
    if restored != journal.original {
        return Err(RestoreError::Io(String::from(
            "restored configuration did not match the original contents",
        )));
    }

    Ok(())
}

fn restore_update_lock(path: &Path, journal: &TransactionJournal) -> Result<(), RestoreError> {
    let current = match fs::read(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(RestoreError::Io(String::from(
                "flake.lock is missing after failed update",
            )));
        }
        Err(error) => return Err(RestoreError::Io(error.to_string())),
    };

    if current == journal.original {
        return Ok(());
    }

    atomic_write_owned(path, &journal.original, journal.metadata).map_err(RestoreError::Io)?;

    let restored = fs::read(path).map_err(|error| RestoreError::Io(error.to_string()))?;
    if restored != journal.original {
        return Err(RestoreError::Io(String::from(
            "restored flake.lock did not match the original contents",
        )));
    }

    Ok(())
}

fn recover_pending_transactions(config_dir: &Path) -> Result<(), String> {
    let tx_dir = config_dir.join(TX_DIRECTORY);

    if !tx_dir.exists() {
        return Ok(());
    }

    let mut errors = Vec::new();

    for name in [PACKAGE_JOURNAL_FILE, UPDATE_JOURNAL_FILE] {
        let journal_path = tx_dir.join(name);
        if !journal_path.exists() {
            continue;
        }

        let contents = match fs::read_to_string(&journal_path) {
            Ok(contents) => contents,
            Err(error) => {
                errors.push(format!(
                    "Unable to read transaction journal {}: {error}",
                    journal_path.display()
                ));
                continue;
            }
        };
        let journal: TransactionJournal = match serde_json::from_str(&contents) {
            Ok(journal) => journal,
            Err(error) => {
                errors.push(format!(
                    "Unable to parse transaction journal {}: {error}",
                    journal_path.display()
                ));
                continue;
            }
        };

        if journal.version != JOURNAL_VERSION {
            errors.push(format!(
                "Unsupported transaction journal version {} in {}",
                journal.version,
                journal_path.display()
            ));
            continue;
        }

        match journal.kind.as_str() {
            "package_edit" => {
                let path = PathBuf::from(&journal.path);
                let result = match fs::read(&path) {
                    Ok(current) if current == journal.original => {
                        remove_journal(config_dir, name).map_err(RestoreError::Io)
                    }
                    Ok(current)
                        if journal
                            .candidate
                            .as_ref()
                            .map(|candidate| current == *candidate)
                            .unwrap_or(false) =>
                    {
                        match atomic_write_owned(&path, &journal.original, journal.metadata) {
                            Ok(()) => match fs::read(&path) {
                                Ok(restored) if restored == journal.original => {
                                    remove_journal(config_dir, name).map_err(RestoreError::Io)
                                }
                                Ok(_) => Err(RestoreError::Io(String::from(
                                    "restored configuration did not match journal original",
                                ))),
                                Err(error) => Err(RestoreError::Io(error.to_string())),
                            },
                            Err(error) => Err(RestoreError::Io(error)),
                        }
                    }
                    Ok(_) => Err(RestoreError::ConcurrentModified(format!(
                        "{} was modified externally; transaction journal preserved",
                        path.display()
                    ))),
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        Err(RestoreError::ConcurrentModified(format!(
                            "{} is missing; transaction journal preserved",
                            path.display()
                        )))
                    }
                    Err(error) => Err(RestoreError::Io(format!(
                        "Unable to read {}: {error}",
                        path.display()
                    ))),
                };

                match result {
                    Ok(()) => {}
                    Err(RestoreError::ConcurrentModified(reason)) => {
                        let _ = archive_conflict_journal(config_dir, name);
                        errors.push(reason);
                    }
                    Err(RestoreError::Io(error)) => errors.push(format!(
                        "Package configuration recovery failed for {}: {error}",
                        journal.path
                    )),
                }
            }
            "flake_update" => {
                let path = PathBuf::from(&journal.path);
                let result = match fs::read(&path) {
                    Ok(current) if current == journal.original => {
                        remove_journal(config_dir, name).map_err(RestoreError::Io)
                    }
                    Ok(_) => match atomic_write_owned(&path, &journal.original, journal.metadata) {
                        Ok(()) => match fs::read(&path) {
                            Ok(restored) if restored == journal.original => {
                                remove_journal(config_dir, name).map_err(RestoreError::Io)
                            }
                            Ok(_) => Err(RestoreError::Io(String::from(
                                "restored flake.lock did not match journal original",
                            ))),
                            Err(error) => Err(RestoreError::Io(error.to_string())),
                        },
                        Err(error) => Err(RestoreError::Io(error)),
                    },
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        match atomic_write_owned(&path, &journal.original, journal.metadata) {
                            Ok(()) => remove_journal(config_dir, name).map_err(RestoreError::Io),
                            Err(error) => Err(RestoreError::Io(error)),
                        }
                    }
                    Err(error) => Err(RestoreError::Io(format!(
                        "Unable to read {}: {error}",
                        path.display()
                    ))),
                };

                match result {
                    Ok(()) => {}
                    Err(RestoreError::ConcurrentModified(reason)) => {
                        let _ = archive_conflict_journal(config_dir, name);
                        errors.push(reason);
                    }
                    Err(RestoreError::Io(error)) => errors.push(format!(
                        "flake.lock recovery failed for {}: {error}",
                        journal.path
                    )),
                }
            }
            other => errors.push(format!(
                "Unknown transaction journal kind {other:?} in {}",
                journal_path.display()
            )),
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn parse_selected_packages(contents: &str) -> serde_json::Result<Vec<String>> {
    serde_json::from_str(contents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("webb-nix-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_script(dir: &Path, name: &str, body: &str) -> String {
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
        path.to_string_lossy().to_string()
    }

    fn fixture_config(dir: &Path) -> PathBuf {
        fs::create_dir_all(dir.join("modules/software")).unwrap();
        fs::write(dir.join("flake.nix"), "{}\n").unwrap();
        fs::write(dir.join("flake.lock"), "{\"locks\":{}}\n").unwrap();
        fs::write(dir.join("modules/software/packages.json"), "[]\n").unwrap();
        dir.to_path_buf()
    }

    #[test]
    fn parses_empty_package_list() {
        let packages = parse_selected_packages("[]").unwrap();

        assert!(packages.is_empty());
    }

    #[test]
    fn parses_single_package() {
        let packages = parse_selected_packages(r#"["hello"]"#).unwrap();

        assert_eq!(packages, vec!["hello"]);
    }

    #[test]
    fn parses_multiple_packages() {
        let packages = parse_selected_packages(r#"["firefox", "freecad", "hello"]"#).unwrap();

        assert_eq!(packages, vec!["firefox", "freecad", "hello"]);
    }

    #[test]
    fn parses_nested_package_attribute() {
        let packages = parse_selected_packages(r#"["python3Packages.numpy"]"#).unwrap();

        assert_eq!(packages, vec!["python3Packages.numpy"]);
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse_selected_packages("invalid").is_err());
    }

    #[test]
    fn rejects_json_object() {
        assert!(parse_selected_packages("{}").is_err());
    }

    #[test]
    fn rejects_non_string_packages() {
        assert!(parse_selected_packages("[123]").is_err());
    }

    #[test]
    fn builds_structured_operation_commands() {
        let backend = NixBackend::with_paths(
            PathBuf::from("/etc/nixos"),
            String::from("nixos-desktop"),
            String::from("nix"),
            String::from("nixos-rebuild"),
        );

        assert_eq!(
            backend.eval_plan().args,
            vec![
                "eval",
                "--raw",
                "--no-write-lock-file",
                "/etc/nixos#nixosConfigurations.nixos-desktop.config.system.build.toplevel.drvPath"
            ]
        );
        assert_eq!(
            backend.rebuild_plan().args,
            vec!["switch", "--flake", "/etc/nixos#nixos-desktop"]
        );
        assert_eq!(
            backend.update_plan().args,
            vec!["flake", "update", "--flake", "/etc/nixos"]
        );
        assert_eq!(backend.rollback_plan().args, vec!["switch", "--rollback"]);
    }

    #[test]
    fn rejects_invalid_operation_targets() {
        let backend = NixBackend::new();

        assert!(
            backend
                .validate_operation(OperationKind::Install, "hello;rm -rf /")
                .is_err()
        );
        assert!(
            backend
                .validate_operation(OperationKind::Rebuild, "extra")
                .is_err()
        );
        assert!(
            backend
                .validate_operation(OperationKind::Install, "python3Packages.numpy")
                .is_ok()
        );
    }

    #[test]
    fn declares_declarative_selection_scope() {
        let backend = NixBackend::with_paths(
            temp_dir("scope"),
            String::from("nixos-desktop"),
            String::from("nix"),
            String::from("nixos-rebuild"),
        );
        assert_eq!(
            backend.capabilities().selected_packages_scope,
            "declarative_selection"
        );
    }

    #[tokio::test]
    async fn install_adds_sorted_unique_package_after_validation() {
        let dir = temp_dir("install");
        fixture_config(&dir);
        let log = dir.join("nix.log");
        let nix = temp_script(
            &dir,
            "fake-nix",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nprintf 'drv-path'\nexit 0\n",
                log.display()
            ),
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Install, "hello", None)
            .await
            .unwrap();

        assert!(result.success);
        let packages: Vec<String> = serde_json::from_str(
            &fs::read_to_string(dir.join("modules/software/packages.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(packages, vec!["hello"]);
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("eval"));
        assert!(logged.contains("nixosConfigurations.nixos-desktop"));
        assert!(!dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn failed_validation_restores_original_package_file() {
        let dir = temp_dir("restore");
        fixture_config(&dir);
        let original = "[\"firefox\"]\n";
        fs::write(dir.join("modules/software/packages.json"), original).unwrap();
        let packages_path = dir.join("modules/software/packages.json");
        fs::set_permissions(&packages_path, fs::Permissions::from_mode(0o640)).unwrap();
        let nix = temp_script(
            &dir,
            "fake-nix-fail",
            "#!/bin/sh\nprintf 'evaluation failed\n' >&2\nexit 1\n",
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Install, "hello", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(result.error_code.as_deref(), Some("nix_eval_failed"));
        assert_eq!(fs::read_to_string(&packages_path).unwrap(), original);
        assert_eq!(fs::metadata(&packages_path).unwrap().mode() & 0o777, 0o640);
        assert!(!dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn restore_failure_leaves_journal_and_recovery_restores() {
        let dir = temp_dir("restore-fail");
        fixture_config(&dir);
        let original = "[\"firefox\"]\n";
        let packages_path = dir.join("modules/software/packages.json");
        fs::write(&packages_path, original).unwrap();
        let software_dir = dir.join("modules/software");
        let nix = temp_script(
            &dir,
            "fake-nix-fail",
            &format!(
                "#!/bin/sh\nchmod 500 '{}'\nprintf 'evaluation failed\n' >&2\nexit 1\n",
                software_dir.display()
            ),
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Install, "hello", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(result.error_code.as_deref(), Some("restore_failed"));
        assert!(result.outcome_uncertain);
        assert!(dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        assert_ne!(fs::read_to_string(&packages_path).unwrap(), original);

        fs::set_permissions(&software_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let recovered = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            String::from("/nonexistent/rebuild"),
        );
        recovered.recover().unwrap();
        assert!(recovered.recovery_error().is_none());
        assert_eq!(fs::read_to_string(&packages_path).unwrap(), original);
        assert!(!dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_external_change_during_validation_is_preserved() {
        let dir = temp_dir("concurrent-during");
        fixture_config(&dir);
        let packages_path = dir.join("modules/software/packages.json");
        let nix = temp_script(
            &dir,
            "fake-nix-external",
            &format!(
                "#!/bin/sh\nprintf 'external change' > '{}'\nprintf 'drv-path'\nexit 0\n",
                packages_path.display()
            ),
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Install, "hello", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(
            result.error_code.as_deref(),
            Some("concurrent_modification")
        );
        assert_eq!(
            fs::read_to_string(&packages_path).unwrap(),
            "external change"
        );
        assert!(!dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovers_interrupted_package_edit_candidate_state() {
        let dir = temp_dir("recover-candidate");
        fixture_config(&dir);
        let packages_path = dir.join("modules/software/packages.json");
        let original = b"[\"firefox\"]\n".to_vec();
        let candidate = b"[\"firefox\",\"hello\"]\n".to_vec();
        fs::write(&packages_path, &original).unwrap();
        fs::set_permissions(&packages_path, fs::Permissions::from_mode(0o640)).unwrap();
        let metadata = file_metadata(&packages_path).unwrap();
        let journal = TransactionJournal {
            version: JOURNAL_VERSION,
            kind: String::from("package_edit"),
            path: packages_path.to_string_lossy().to_string(),
            metadata,
            original: original.clone(),
            candidate: Some(candidate.clone()),
            backup_path: None,
        };
        write_journal(&dir, PACKAGE_JOURNAL_FILE, &journal).unwrap();
        fs::write(&packages_path, &candidate).unwrap();

        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            String::from("/nonexistent/rebuild"),
        );
        assert!(backend.recovery_error().is_none());
        assert_eq!(fs::read(&packages_path).unwrap(), candidate);
        backend.recover().unwrap();

        assert!(backend.recovery_error().is_none());
        assert_eq!(fs::read(&packages_path).unwrap(), original);
        assert_eq!(fs::metadata(&packages_path).unwrap().mode() & 0o777, 0o640);
        assert!(!dir.join(TX_DIRECTORY).join(PACKAGE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_refuses_to_overwrite_external_modification() {
        let dir = temp_dir("recover-conflict");
        fixture_config(&dir);
        let packages_path = dir.join("modules/software/packages.json");
        let original = b"[\"firefox\"]\n".to_vec();
        let candidate = b"[\"firefox\",\"hello\"]\n".to_vec();
        fs::write(&packages_path, &original).unwrap();
        let metadata = file_metadata(&packages_path).unwrap();
        let journal = TransactionJournal {
            version: JOURNAL_VERSION,
            kind: String::from("package_edit"),
            path: packages_path.to_string_lossy().to_string(),
            metadata,
            original,
            candidate: Some(candidate),
            backup_path: None,
        };
        write_journal(&dir, PACKAGE_JOURNAL_FILE, &journal).unwrap();
        fs::write(&packages_path, "external-edit").unwrap();

        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            String::from("/nonexistent/rebuild"),
        );
        assert!(backend.recovery_error().is_none());
        assert!(backend.recover().is_err());

        assert!(backend.recovery_error().is_some());
        assert_eq!(fs::read_to_string(&packages_path).unwrap(), "external-edit");
        let conflicts: Vec<_> = fs::read_dir(dir.join(TX_DIRECTORY))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("conflict-"))
            .collect();
        assert_eq!(conflicts.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remove_rejects_unselected_package_without_mutation() {
        let dir = temp_dir("remove-missing");
        fixture_config(&dir);
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Remove, "hello", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(result.error_code.as_deref(), Some("package_not_selected"));
        assert_eq!(
            fs::read_to_string(dir.join("modules/software/packages.json")).unwrap(),
            "[]\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remove_preserves_order_and_removes_target() {
        let dir = temp_dir("remove");
        fixture_config(&dir);
        fs::write(
            dir.join("modules/software/packages.json"),
            "[\"alpha\",\"beta\",\"gamma\"]\n",
        )
        .unwrap();
        let nix = temp_script(&dir, "fake-nix", "#!/bin/sh\nexit 0\n");
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Remove, "beta", None)
            .await
            .unwrap();

        assert!(result.success);
        let packages: Vec<String> = serde_json::from_str(
            &fs::read_to_string(dir.join("modules/software/packages.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(packages, vec!["alpha", "gamma"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn failed_flake_update_restores_lock_and_keeps_backup() {
        let dir = temp_dir("update-fail");
        fixture_config(&dir);
        let original = "{\"locks\":{\"original\":true}}\n";
        fs::write(dir.join("flake.lock"), original).unwrap();
        let nix = temp_script(
            &dir,
            "fake-nix-fail",
            "#!/bin/sh\nprintf 'network error\n' >&2\nexit 1\n",
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Update, "", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(result.error_code.as_deref(), Some("flake_update_failed"));
        assert_eq!(
            fs::read_to_string(dir.join("flake.lock")).unwrap(),
            original
        );
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("flake.lock.backup-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(!dir.join(TX_DIRECTORY).join(UPDATE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn invalid_updated_lock_is_restored_and_reported() {
        let dir = temp_dir("update-invalid");
        fixture_config(&dir);
        let original = "{\"locks\":{\"original\":true}}\n";
        fs::write(dir.join("flake.lock"), original).unwrap();
        let nix = temp_script(
            &dir,
            "fake-nix-invalid",
            "#!/bin/sh\nprintf 'not-json' > \"$4/flake.lock\"\nexit 0\n",
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Update, "", None)
            .await
            .unwrap();

        assert!(!result.success);
        assert_eq!(result.error_code.as_deref(), Some("flake_lock_invalid"));
        assert_eq!(
            fs::read_to_string(dir.join("flake.lock")).unwrap(),
            original
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovers_interrupted_flake_update_and_keeps_backup() {
        let dir = temp_dir("recover-update");
        fixture_config(&dir);
        let lock_path = dir.join("flake.lock");
        let original = b"{\"locks\":{\"original\":true}}\n".to_vec();
        fs::write(&lock_path, &original).unwrap();
        let metadata = file_metadata(&lock_path).unwrap();
        let backup_path = dir.join("flake.lock.backup-test");
        atomic_write_owned(&backup_path, &original, metadata).unwrap();
        let journal = TransactionJournal {
            version: JOURNAL_VERSION,
            kind: String::from("flake_update"),
            path: lock_path.to_string_lossy().to_string(),
            metadata,
            original: original.clone(),
            candidate: None,
            backup_path: Some(backup_path.to_string_lossy().to_string()),
        };
        write_journal(&dir, UPDATE_JOURNAL_FILE, &journal).unwrap();
        fs::write(&lock_path, "{\"locks\":{\"partial\":true}}\n").unwrap();

        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            String::from("/nonexistent/rebuild"),
        );
        assert!(backend.recovery_error().is_none());
        backend.recover().unwrap();

        assert!(backend.recovery_error().is_none());
        assert_eq!(fs::read(&lock_path).unwrap(), original);
        assert!(backup_path.exists());
        assert!(!dir.join(TX_DIRECTORY).join(UPDATE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rebuild_uses_switch_flake_arguments() {
        let dir = temp_dir("rebuild");
        fixture_config(&dir);
        let log = dir.join("rebuild.log");
        let rebuild = temp_script(
            &dir,
            "fake-rebuild",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                log.display()
            ),
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            rebuild,
        );

        let result = backend
            .execute_operation(OperationKind::Rebuild, "", None)
            .await
            .unwrap();

        assert!(result.success);
        let args = fs::read_to_string(&log).unwrap();
        assert!(args.contains("switch"));
        assert!(args.contains("--flake"));
        assert!(args.contains(&format!("{}#nixos-desktop", dir.display())));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rollback_uses_switch_rollback_arguments() {
        let dir = temp_dir("rollback");
        fixture_config(&dir);
        let log = dir.join("rollback.log");
        let rebuild = temp_script(
            &dir,
            "fake-rebuild",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                log.display()
            ),
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            String::from("/nonexistent/nix"),
            rebuild,
        );

        let result = backend
            .execute_operation(OperationKind::Rollback, "", None)
            .await
            .unwrap();

        assert!(result.success);
        let args = fs::read_to_string(&log).unwrap();
        assert_eq!(args.trim(), "switch\n--rollback");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn update_success_keeps_new_lock_and_backup() {
        let dir = temp_dir("update-ok");
        fixture_config(&dir);
        let nix = temp_script(
            &dir,
            "fake-nix-update",
            "#!/bin/sh\nprintf '{\"locks\":{\"updated\":true}}\n' > \"$4/flake.lock\"\nprintf 'updated inputs\n'\nexit 0\n",
        );
        let backend = NixBackend::with_paths(
            dir.clone(),
            String::from("nixos-desktop"),
            nix,
            String::from("nixos-rebuild"),
        );

        let result = backend
            .execute_operation(OperationKind::Update, "", None)
            .await
            .unwrap();

        assert!(result.success);
        assert!(
            fs::read_to_string(dir.join("flake.lock"))
                .unwrap()
                .contains("updated")
        );
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("flake.lock.backup-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(!dir.join(TX_DIRECTORY).join(UPDATE_JOURNAL_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
