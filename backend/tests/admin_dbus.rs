use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use webb_backend::admin::{AdminService, AdminServiceOptions};
use webb_backend::authorization::{
    AuthorizationOutcome, Authorizer, DBusIdentityResolver, POLKIT_ACTION_ID,
};
use webb_backend::backend::{BackendFuture, BackendResult, OperationExecution, PackageBackend};
use webb_backend::operations::{
    DistributionCapabilities, OperationError, OperationKind, validate_kind_and_shape,
};
use webb_backend::process::OutputCallback;
use webb_backend::transaction::{
    LauncherFuture, TransactionLaunchSpec, TransactionLauncher, run_transaction_worker,
};

static NEXT_NAME: AtomicUsize = AtomicUsize::new(1);

struct TestBackend {
    lock_path: String,
    calls: Mutex<Vec<(OperationKind, String)>>,
}

impl TestBackend {
    fn new(lock_path: &std::path::Path) -> Self {
        Self {
            lock_path: lock_path.to_string_lossy().to_string(),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<(OperationKind, String)> {
        self.calls.lock().unwrap().clone()
    }
}

impl PackageBackend for TestBackend {
    fn name(&self) -> &str {
        "test-nix"
    }

    fn capabilities(&self) -> DistributionCapabilities {
        DistributionCapabilities {
            os: String::from("nixos"),
            backend: String::from("test-nix"),
            declarative: true,
            search: true,
            selected_packages: true,
            generations: true,
            operations: vec![
                "install".into(),
                "remove".into(),
                "rebuild".into(),
                "update".into(),
                "rollback".into(),
            ],
            selected_packages_scope: String::from("declarative_selection"),
        }
    }

    fn selected_packages(&self) -> BackendResult<Vec<String>> {
        Ok(Vec::new())
    }

    fn search<'a>(&'a self, _query: &'a str) -> BackendFuture<'a, String> {
        Box::pin(async { Ok(String::from("[]")) })
    }

    fn generations(&self) -> BackendFuture<'_, String> {
        Box::pin(async { Ok(String::from("[]")) })
    }

    fn validate_operation(&self, kind: OperationKind, target: &str) -> Result<(), OperationError> {
        validate_kind_and_shape(kind.as_str(), target)?;
        Ok(())
    }

    fn execute_operation<'a>(
        &'a self,
        kind: OperationKind,
        target: &'a str,
        _progress: Option<OutputCallback>,
    ) -> BackendFuture<'a, OperationExecution> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((kind, target.to_string()));
            Ok(OperationExecution::success(
                String::from("dbus test output"),
                false,
                Some(0),
            ))
        })
    }

    fn lock_path(&self) -> &str {
        &self.lock_path
    }
}

struct GateAuthorizer {
    gate: Arc<tokio::sync::Semaphore>,
    outcome: AuthorizationOutcome,
    cancelled: Mutex<Vec<String>>,
}

impl Authorizer for GateAuthorizer {
    fn authorize<'a>(
        &'a self,
        _bus_name: &'a str,
        _action_id: &'a str,
        _cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = AuthorizationOutcome> + Send + 'a>> {
        Box::pin(async move {
            self.gate.acquire().await.unwrap().forget();
            self.outcome.clone()
        })
    }

    fn cancel<'a>(
        &'a self,
        cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            self.cancelled
                .lock()
                .unwrap()
                .push(cancellation_id.to_string());
            Ok(())
        })
    }
}

struct TestLauncher {
    backend: Arc<dyn PackageBackend>,
}

impl TransactionLauncher for TestLauncher {
    fn launch<'a>(&'a self, spec: &'a TransactionLaunchSpec) -> LauncherFuture<'a> {
        let backend = Arc::clone(&self.backend);
        let journal_path = spec.journal_path.clone();
        let worker_name = format!("webb-dbus-worker-{}", spec.operation_id);
        Box::pin(async move {
            std::thread::Builder::new()
                .name(worker_name)
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("worker runtime");
                    if let Err(error) =
                        runtime.block_on(run_transaction_worker(backend, journal_path))
                    {
                        eprintln!("[webb-dbus-test] event=worker_failed error={error}");
                    }
                })
                .map_err(|error| format!("Unable to spawn test transaction worker: {error}"))?;
            Ok(())
        })
    }
}

fn test_launcher(backend: Arc<dyn PackageBackend>) -> Arc<dyn TransactionLauncher> {
    Arc::new(TestLauncher { backend })
}

fn session_bus_available() -> bool {
    std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .map(|value| !value.is_empty())
        .unwrap_or(false)
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "webb-dbus-test-{}-{}-{}",
        name,
        std::process::id(),
        NEXT_NAME.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn wait_terminal(proxy: &zbus::Proxy<'_>, id: &str) -> serde_json::Value {
    for _ in 0..200 {
        let json: String = proxy.call("GetOperation", &id).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let state = value["state"].as_str().unwrap_or("");
        if matches!(state, "succeeded" | "failed" | "cancelled" | "interrupted") {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("operation did not reach terminal state");
}

#[tokio::test]
async fn dbus_lifecycle_reconnect_and_idempotency() {
    if !session_bus_available() {
        eprintln!("skipping D-Bus integration test: no session bus");
        return;
    }

    let dir = temp_dir("lifecycle");
    let backend = Arc::new(TestBackend::new(&dir.join("lock")));
    let authorizer = Arc::new(GateAuthorizer {
        gate: Arc::new(tokio::sync::Semaphore::new(0)),
        outcome: AuthorizationOutcome::Authorized,
        cancelled: Mutex::new(Vec::new()),
    });
    let service = AdminService::with_options_and_launcher(
        backend.clone(),
        authorizer.clone(),
        Arc::new(DBusIdentityResolver),
        AdminServiceOptions {
            state_path: Some(dir.join("operations.json")),
            max_history: 25,
            action_id: POLKIT_ACTION_ID.to_string(),
        },
        test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>),
    );
    let service_name = format!(
        "org.webbshell.TestAdminLifecycle{}",
        NEXT_NAME.fetch_add(1, Ordering::SeqCst)
    );
    let server = zbus::connection::Builder::session()
        .name(service_name.clone())
        .serve_at("/org/webbshell/PackagesAdmin", service)
        .build()
        .await
        .unwrap();

    let client = zbus::Connection::session().await.unwrap();
    let proxy = zbus::Proxy::new(
        &client,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();

    let capabilities: String = proxy.call("GetCapabilities", &()).await.unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&capabilities).unwrap();
    assert_eq!(parsed["operations"].as_array().unwrap().len(), 5);

    let accepted: String = proxy
        .call("RequestOperation", &("install", "hello", "dbus-token-1"))
        .await
        .unwrap();
    let accepted: serde_json::Value = serde_json::from_str(&accepted).unwrap();
    let id = accepted["id"].as_str().unwrap().to_string();

    // While authorization is pending, a second request is rejected as busy.
    let busy = proxy
        .call::<_, _, String>("RequestOperation", &("install", "world", "dbus-token-2"))
        .await
        .unwrap_err();
    assert!(busy.to_string().contains("busy:"));

    authorizer.gate.add_permits(1);
    let terminal = wait_terminal(&proxy, &id).await;
    assert_eq!(terminal["state"], "succeeded");
    assert_eq!(terminal["output"], "dbus test output");

    // Reconnect with a new client connection and recover the terminal result.
    drop(proxy);
    drop(client);
    let reconnect = zbus::Connection::session().await.unwrap();
    let proxy = zbus::Proxy::new(
        &reconnect,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();
    let recovered: String = proxy.call("GetOperation", &id).await.unwrap();
    let recovered: serde_json::Value = serde_json::from_str(&recovered).unwrap();
    assert_eq!(recovered["id"], id);
    assert_eq!(recovered["state"], "succeeded");

    // Duplicate request token returns the existing operation without rerun.
    let duplicate: String = proxy
        .call("RequestOperation", &("install", "hello", "dbus-token-1"))
        .await
        .unwrap();
    let duplicate: serde_json::Value = serde_json::from_str(&duplicate).unwrap();
    assert_eq!(duplicate["id"], id);
    assert_eq!(backend.calls().len(), 1);

    drop(proxy);
    drop(reconnect);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dbus_cancel_and_concurrent_requests() {
    if !session_bus_available() {
        eprintln!("skipping D-Bus integration test: no session bus");
        return;
    }

    let dir = temp_dir("cancel");
    let backend = Arc::new(TestBackend::new(&dir.join("lock")));
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let authorizer = Arc::new(GateAuthorizer {
        gate: gate.clone(),
        outcome: AuthorizationOutcome::Authorized,
        cancelled: Mutex::new(Vec::new()),
    });
    let service = AdminService::with_options_and_launcher(
        backend.clone(),
        authorizer.clone(),
        Arc::new(DBusIdentityResolver),
        AdminServiceOptions {
            state_path: Some(dir.join("operations.json")),
            max_history: 25,
            action_id: POLKIT_ACTION_ID.to_string(),
        },
        test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>),
    );
    let service_name = format!(
        "org.webbshell.TestAdminCancel{}",
        NEXT_NAME.fetch_add(1, Ordering::SeqCst)
    );
    let server = zbus::connection::Builder::session()
        .name(service_name.clone())
        .serve_at("/org/webbshell/PackagesAdmin", service)
        .build()
        .await
        .unwrap();
    let client = zbus::Connection::session().await.unwrap();
    let proxy = zbus::Proxy::new(
        &client,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();

    let accepted: String = proxy
        .call(
            "RequestOperation",
            &("remove", "hello", "dbus-cancel-token"),
        )
        .await
        .unwrap();
    let accepted: serde_json::Value = serde_json::from_str(&accepted).unwrap();
    let id = accepted["id"].as_str().unwrap().to_string();

    for _ in 0..100 {
        let json: String = proxy.call("GetOperation", &id).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        if value["state"] == "awaiting_authorization" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let cancelled: String = proxy.call("CancelOperation", &id).await.unwrap();
    let cancelled: serde_json::Value = serde_json::from_str(&cancelled).unwrap();
    assert_eq!(cancelled["state"], "cancelled");

    gate.add_permits(4);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(backend.calls().is_empty());

    let active: String = proxy.call("GetActiveOperation", &()).await.unwrap();
    assert_eq!(active, "null");
    let recent: String = proxy.call("GetRecentOperations", &1u32).await.unwrap();
    let recent: serde_json::Value = serde_json::from_str(&recent).unwrap();
    assert_eq!(recent.as_array().unwrap().len(), 1);

    drop(proxy);
    drop(client);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

struct MapIdentityResolver {
    identities: Arc<Mutex<std::collections::HashMap<String, u32>>>,
}

impl webb_backend::authorization::IdentityResolver for MapIdentityResolver {
    fn resolve<'a>(
        &'a self,
        _connection: &'a zbus::Connection,
        bus_name: &'a str,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<webb_backend::authorization::CallerIdentity, String>>
                + Send
                + 'a,
        >,
    > {
        let name = bus_name.to_string();
        let identities = Arc::clone(&self.identities);
        Box::pin(async move {
            let uid = *identities
                .lock()
                .unwrap()
                .get(&name)
                .ok_or_else(|| String::from("mock identity unknown"))?;
            Ok(webb_backend::authorization::CallerIdentity {
                bus_name: name,
                uid,
                pid: Some(1),
                username: None,
            })
        })
    }
}

#[tokio::test]
async fn dbus_caller_isolation_with_mock_identities() {
    if !session_bus_available() {
        eprintln!("skipping D-Bus identity test: no session bus");
        return;
    }

    let client_owner = zbus::Connection::session().await.unwrap();
    let client_other = zbus::Connection::session().await.unwrap();
    let client_root = zbus::Connection::session().await.unwrap();
    let client_unknown = zbus::Connection::session().await.unwrap();

    let mut map = std::collections::HashMap::new();
    map.insert(client_owner.unique_name().unwrap().to_string(), 1000u32);
    map.insert(client_other.unique_name().unwrap().to_string(), 1001u32);
    map.insert(client_root.unique_name().unwrap().to_string(), 0u32);

    let dir = temp_dir("identity");
    let backend = Arc::new(TestBackend::new(&dir.join("lock")));
    let authorizer = Arc::new(GateAuthorizer {
        gate: Arc::new(tokio::sync::Semaphore::new(10)),
        outcome: AuthorizationOutcome::Authorized,
        cancelled: Mutex::new(Vec::new()),
    });
    let service = AdminService::with_options_and_launcher(
        backend.clone(),
        authorizer,
        Arc::new(MapIdentityResolver {
            identities: Arc::new(Mutex::new(map)),
        }),
        AdminServiceOptions {
            state_path: Some(dir.join("operations.json")),
            max_history: 25,
            action_id: POLKIT_ACTION_ID.to_string(),
        },
        test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>),
    );
    let service_name = format!(
        "org.webbshell.TestAdminIdentity{}",
        NEXT_NAME.fetch_add(1, Ordering::SeqCst)
    );
    let server = zbus::connection::Builder::session()
        .name(service_name.clone())
        .serve_at("/org/webbshell/PackagesAdmin", service)
        .build()
        .await
        .unwrap();

    let owner_proxy = zbus::Proxy::new(
        &client_owner,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();
    let other_proxy = zbus::Proxy::new(
        &client_other,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();
    let root_proxy = zbus::Proxy::new(
        &client_root,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();
    let unknown_proxy = zbus::Proxy::new(
        &client_unknown,
        service_name.as_str(),
        "/org/webbshell/PackagesAdmin",
        "org.webbshell.PackagesAdmin1",
    )
    .await
    .unwrap();

    let accepted: String = owner_proxy
        .call("RequestOperation", &("install", "hello", "owner-token"))
        .await
        .unwrap();
    let accepted: serde_json::Value = serde_json::from_str(&accepted).unwrap();
    let id = accepted["id"].as_str().unwrap().to_string();
    let terminal = wait_terminal(&owner_proxy, &id).await;
    assert_eq!(terminal["state"], "succeeded");
    assert_eq!(terminal["callerUid"], 1000);

    assert_eq!(backend.calls().len(), 1);

    let denied_read = other_proxy
        .call::<_, _, String>("GetOperation", &id)
        .await
        .unwrap_err();
    assert!(denied_read.to_string().contains("access_denied"));

    let other_recent: String = other_proxy
        .call("GetRecentOperations", &10u32)
        .await
        .unwrap();
    let other_recent: serde_json::Value = serde_json::from_str(&other_recent).unwrap();
    assert_eq!(other_recent.as_array().unwrap().len(), 0);

    let other_active: String = other_proxy.call("GetActiveOperation", &()).await.unwrap();
    assert_eq!(other_active, "null");

    let denied_cancel = other_proxy
        .call::<_, _, String>("CancelOperation", &id)
        .await
        .unwrap_err();
    assert!(denied_cancel.to_string().contains("access_denied"));

    let token_conflict = other_proxy
        .call::<_, _, String>("RequestOperation", &("install", "hello", "owner-token"))
        .await
        .unwrap_err();
    assert!(token_conflict.to_string().contains("token_conflict"));

    let root_read: String = root_proxy.call("GetOperation", &id).await.unwrap();
    let root_read: serde_json::Value = serde_json::from_str(&root_read).unwrap();
    assert_eq!(root_read["id"], id);
    let root_recent: String = root_proxy
        .call("GetRecentOperations", &10u32)
        .await
        .unwrap();
    let root_recent: serde_json::Value = serde_json::from_str(&root_recent).unwrap();
    assert_eq!(root_recent.as_array().unwrap().len(), 1);

    let unknown_error = unknown_proxy
        .call::<_, _, String>("GetActiveOperation", &())
        .await
        .unwrap_err();
    assert!(
        unknown_error
            .to_string()
            .contains("caller_identity_unavailable")
    );

    drop(owner_proxy);
    drop(other_proxy);
    drop(root_proxy);
    drop(unknown_proxy);
    drop(client_owner);
    drop(client_other);
    drop(client_root);
    drop(client_unknown);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
