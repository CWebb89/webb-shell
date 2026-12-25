use webb_backend::arch::ArchBackend;
use webb_backend::backend::PackageBackend;
use webb_backend::operations::OperationKind;
use webb_backend::os::detect_os;

#[tokio::test]
#[ignore = "requires an Arch Linux host with pacman"]
async fn arch_live_read_only_adapter() {
    if detect_os() != "arch" {
        return;
    }

    let backend = ArchBackend::new();
    let capabilities = backend.capabilities();

    assert_eq!(capabilities.os, "arch");
    assert_eq!(capabilities.backend, "pacman");
    assert!(!capabilities.declarative);
    assert!(capabilities.search);
    assert!(capabilities.selected_packages);
    assert!(!capabilities.generations);
    assert_eq!(
        capabilities.operations,
        vec!["install".to_string(), "remove".to_string()]
    );

    let installed = backend.selected_packages().expect("pacman -Qqe");
    assert!(
        !installed.is_empty(),
        "host should have explicit pacman packages"
    );
    assert!(
        installed
            .iter()
            .all(|package| webb_backend::operations::is_valid_arch_package(package))
    );

    let results = backend.search("hello").await.expect("pacman -Ss hello");
    let packages: serde_json::Value = serde_json::from_str(&results).unwrap();
    assert!(
        packages
            .as_array()
            .map(|items| !items.is_empty())
            .unwrap_or(false),
        "pacman search should return matches for a common package"
    );

    let preview = backend
        .preview_operation(OperationKind::Install, "bash")
        .await
        .expect("pacman install preview (read-only --print)");
    assert!(preview.contains("pacman transaction preview"));
    assert!(preview.contains("No database refresh"));

    assert!(backend.generations().await.is_err());
    assert!(
        backend
            .validate_operation(OperationKind::Rebuild, "")
            .is_err()
    );
    assert!(
        backend
            .validate_operation(OperationKind::Install, "-Syu")
            .is_err()
    );
    assert!(
        backend
            .validate_operation(OperationKind::Install, "hello")
            .is_ok()
    );
}

#[test]
#[ignore = "requires an Arch Linux host with pacman"]
fn arch_live_missing_pacman_reports_error() {
    if detect_os() != "arch" {
        return;
    }

    let backend = ArchBackend::with_program("/nonexistent/webb-pacman");
    assert!(backend.selected_packages().is_err());
}
