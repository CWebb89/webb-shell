use crate::arch::ArchBackend;
use crate::nixos::backend::NixBackend;
use crate::operations::{DistributionCapabilities, OperationError, OperationKind};
use crate::process::OutputCallback;
use std::future::Future;
use std::pin::Pin;

pub type BackendResult<T> = Result<T, String>;

pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = BackendResult<T>> + Send + 'a>>;

#[derive(Debug, Clone)]
pub struct OperationExecution {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub output_truncated: bool,
    pub output_incomplete: bool,
    pub outcome_uncertain: bool,
    pub error_code: Option<String>,
    pub error: Option<String>,
}

impl OperationExecution {
    pub fn success(output: String, output_truncated: bool, exit_code: Option<i32>) -> Self {
        Self {
            success: true,
            exit_code,
            output,
            output_truncated,
            output_incomplete: false,
            outcome_uncertain: false,
            error_code: None,
            error: None,
        }
    }

    pub fn failure(
        code: &str,
        error: impl Into<String>,
        output: String,
        output_truncated: bool,
        exit_code: Option<i32>,
    ) -> Self {
        Self {
            success: false,
            exit_code,
            output,
            output_truncated,
            output_incomplete: false,
            outcome_uncertain: false,
            error_code: Some(code.to_string()),
            error: Some(error.into()),
        }
    }

    pub fn uncertain(
        code: &str,
        error: impl Into<String>,
        output: String,
        output_truncated: bool,
        output_incomplete: bool,
        exit_code: Option<i32>,
    ) -> Self {
        Self {
            success: false,
            exit_code,
            output,
            output_truncated,
            output_incomplete,
            outcome_uncertain: true,
            error_code: Some(code.to_string()),
            error: Some(error.into()),
        }
    }

    pub fn with_output_incomplete(mut self, incomplete: bool) -> Self {
        self.output_incomplete = self.output_incomplete || incomplete;
        self
    }
}

pub trait PackageBackend: Send + Sync {
    fn name(&self) -> &str;

    fn capabilities(&self) -> DistributionCapabilities;

    fn selected_packages(&self) -> BackendResult<Vec<String>>;

    fn search<'a>(&'a self, query: &'a str) -> BackendFuture<'a, String>;

    fn generations(&self) -> BackendFuture<'_, String>;

    fn validate_operation(&self, kind: OperationKind, target: &str) -> Result<(), OperationError>;

    fn recover(&self) -> BackendResult<()> {
        Ok(())
    }

    fn preview_operation<'a>(
        &'a self,
        kind: OperationKind,
        target: &'a str,
    ) -> BackendFuture<'a, String> {
        Box::pin(async move {
            let _ = (kind, target);
            Err(String::from(
                "preview_unavailable: no transaction preview is available for this backend",
            ))
        })
    }

    fn execute_operation<'a>(
        &'a self,
        kind: OperationKind,
        target: &'a str,
        progress: Option<OutputCallback>,
    ) -> BackendFuture<'a, OperationExecution>;

    fn lock_path(&self) -> &str {
        "/run/webb-package.lock"
    }
}

pub fn create_backend(os: &str) -> Box<dyn PackageBackend> {
    match os {
        "nixos" => Box::new(NixBackend::new()),
        "arch" => Box::new(ArchBackend::new()),
        _ => Box::new(UnsupportedBackend {
            name: "unsupported",
            os: os.to_string(),
        }),
    }
}

struct UnsupportedBackend {
    name: &'static str,
    os: String,
}

impl PackageBackend for UnsupportedBackend {
    fn name(&self) -> &str {
        self.name
    }

    fn capabilities(&self) -> DistributionCapabilities {
        DistributionCapabilities {
            os: self.os.clone(),
            backend: self.name.to_string(),
            declarative: false,
            search: false,
            selected_packages: false,
            generations: false,
            operations: Vec::new(),
            selected_packages_scope: String::from("unsupported"),
        }
    }

    fn selected_packages(&self) -> BackendResult<Vec<String>> {
        Err(String::from("Package backend not implemented"))
    }

    fn search<'a>(&'a self, _query: &'a str) -> BackendFuture<'a, String> {
        Box::pin(async { Err(String::from("Package backend not implemented")) })
    }

    fn generations(&self) -> BackendFuture<'_, String> {
        Box::pin(async { Err(String::from("Generation management requires NixOS")) })
    }

    fn validate_operation(
        &self,
        _kind: OperationKind,
        _target: &str,
    ) -> Result<(), OperationError> {
        Err(OperationError::invalid(
            "unsupported_operation",
            "No package backend is available for this distribution",
        ))
    }

    fn execute_operation<'a>(
        &'a self,
        _kind: OperationKind,
        _target: &'a str,
        _progress: Option<OutputCallback>,
    ) -> BackendFuture<'a, OperationExecution> {
        Box::pin(async {
            Ok(OperationExecution::failure(
                "unsupported_operation",
                "No package backend is available for this distribution",
                String::new(),
                false,
                None,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_nix_backend() {
        assert_eq!(create_backend("nixos").name(), "nix");
    }

    #[test]
    fn creates_arch_backend() {
        assert_eq!(create_backend("arch").name(), "pacman");
    }

    #[test]
    fn handles_unknown_distribution() {
        assert_eq!(create_backend("unknown").name(), "unsupported");
    }

    #[test]
    fn unsupported_selected_packages_returns_error() {
        assert!(create_backend("unknown").selected_packages().is_err());
    }

    #[test]
    fn arch_capabilities_exclude_nixos_only_operations() {
        let capabilities = create_backend("arch").capabilities();

        assert_eq!(capabilities.backend, "pacman");
        assert!(!capabilities.declarative);
        assert!(!capabilities.generations);
        assert!(capabilities.operations.contains(&"install".to_string()));
        assert!(capabilities.operations.contains(&"remove".to_string()));
        assert!(!capabilities.operations.contains(&"rebuild".to_string()));
        assert!(!capabilities.operations.contains(&"rollback".to_string()));
    }

    #[test]
    fn nix_capabilities_include_declarative_operations() {
        let capabilities = create_backend("nixos").capabilities();

        assert_eq!(capabilities.backend, "nix");
        assert!(capabilities.declarative);
        assert!(capabilities.generations);
        assert_eq!(capabilities.operations.len(), 5);
        assert!(capabilities.operations.contains(&"rollback".to_string()));
    }

    #[tokio::test]
    async fn unsupported_search_returns_error() {
        assert!(create_backend("unknown").search("hello").await.is_err());
    }

    #[tokio::test]
    async fn unsupported_generations_returns_error() {
        assert!(create_backend("unknown").generations().await.is_err());
    }

    #[tokio::test]
    async fn arch_generations_are_unsupported() {
        assert!(create_backend("arch").generations().await.is_err());
    }

    #[test]
    fn unsupported_rejects_all_operations() {
        let backend = create_backend("unknown");

        assert!(
            backend
                .validate_operation(OperationKind::Install, "hello")
                .is_err()
        );
    }
}
