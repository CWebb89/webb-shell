use webb_backend::os::detect_os;
use webb_backend::packages::PackageService;

fn session_bus_available() -> bool {
    std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .map(|value| !value.is_empty())
        .unwrap_or(false)
}

#[tokio::test]
async fn arch_read_only_dbus_ipc() {
    if detect_os() != "arch" {
        eprintln!("skipping Arch D-Bus read-only test on non-Arch host");
        return;
    }

    if !session_bus_available() {
        eprintln!("skipping Arch D-Bus read-only test: no session bus");
        return;
    }

    let service = PackageService::new(String::from("arch"));
    let name = format!("org.webbshell.TestArchReadOnly{}", std::process::id());
    let server = zbus::connection::Builder::session()
        .name(name.clone())
        .serve_at("/org/webbshell/Packages", service)
        .build()
        .await
        .unwrap();
    let client = zbus::Connection::session().await.unwrap();
    let proxy = zbus::Proxy::new(
        &client,
        name.as_str(),
        "/org/webbshell/Packages",
        "org.webbshell.Packages1",
    )
    .await
    .unwrap();

    let version: String = proxy.call("GetVersion", &()).await.unwrap();
    assert!(!version.is_empty());

    let capabilities: String = proxy.call("GetCapabilities", &()).await.unwrap();
    let capabilities: serde_json::Value = serde_json::from_str(&capabilities).unwrap();
    assert_eq!(capabilities["os"], "arch");
    assert_eq!(capabilities["backend"], "pacman");
    assert_eq!(capabilities["selectedPackages"], true);
    assert_eq!(capabilities["selectedPackagesScope"], "explicit_installed");
    assert_eq!(capabilities["search"], true);
    assert_eq!(capabilities["generations"], false);
    let operations = capabilities["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 2);

    let installed: Vec<String> = proxy.call("GetSelectedPackages", &()).await.unwrap();
    assert!(
        !installed.is_empty(),
        "Arch host should have explicit packages"
    );
    assert!(
        installed
            .iter()
            .all(|package| webb_backend::operations::is_valid_arch_package(package))
    );

    let search: String = proxy.call("Search", &"hello").await.unwrap();
    let search: serde_json::Value = serde_json::from_str(&search).unwrap();
    assert!(
        search
            .as_array()
            .map(|items| !items.is_empty())
            .unwrap_or(false),
        "read-only search should return matches for a common package"
    );
    assert!(search[0].get("repository").is_some());

    let no_match: String = proxy
        .call("Search", &"webb-shell-definitely-no-match-xyz")
        .await
        .unwrap();
    assert_eq!(no_match, "[]");

    let error = proxy
        .call::<_, _, String>("Search", &"-Syu")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("invalid_query"));

    let preview: String = proxy
        .call("PreviewOperation", &("install", "bash"))
        .await
        .unwrap();
    assert!(preview.contains("pacman transaction preview"));
    assert!(preview.contains("No database refresh"));

    let invalid_preview = proxy
        .call::<_, _, String>("PreviewOperation", &("install", "-Syu"))
        .await
        .unwrap_err();
    assert!(invalid_preview.to_string().contains("invalid_target"));

    drop(proxy);
    drop(client);
    drop(server);
}
