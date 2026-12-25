use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use webb_backend::admin::{AdminService, AdminServiceOptions};
use webb_backend::authorization::POLKIT_ACTION_ID;
use webb_backend::authorization::{DBusIdentityResolver, PolkitAuthorizer};
use webb_backend::backend::{PackageBackend, create_backend};
use webb_backend::operations::MAX_HISTORY;
use webb_backend::os::detect_os;
use webb_backend::transaction::run_transaction_worker;

const SERVICE_NAME: &str = "org.webbshell.PackagesAdmin";
const OBJECT_PATH: &str = "/org/webbshell/PackagesAdmin";
const DEFAULT_STATE_FILE: &str = "/var/lib/webb-shell-admin/operations.json";
const MAINTENANCE_INTERVAL: Duration = Duration::from_millis(100);

fn worker_journal_arg(args: &[std::ffi::OsString]) -> Option<PathBuf> {
    let flag = std::ffi::OsStr::new("--worker");
    let index = args.iter().position(|arg| arg == flag)?;
    args.get(index + 1).map(PathBuf::from)
}

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();

    if args.iter().any(|arg| arg == "--worker") {
        let Some(journal_path) = worker_journal_arg(&args) else {
            eprintln!("[webb-admin] event=worker_mode_failed reason=missing_journal_path");
            std::process::exit(2);
        };
        let os = detect_os();
        let backend: Arc<dyn PackageBackend> = Arc::from(create_backend(&os));
        if let Err(error) = run_transaction_worker(backend, journal_path).await {
            eprintln!(
                "[webb-admin] event=worker_failed os={} error={}",
                os,
                error.replace('\n', " ")
            );
            std::process::exit(1);
        }
        return Ok(());
    }

    let os = detect_os();
    let connection = zbus::Connection::system().await?;

    let backend: Arc<dyn PackageBackend> = Arc::from(create_backend(&os));
    let authorizer = Arc::new(PolkitAuthorizer::new(connection.clone()));
    let identity = Arc::new(DBusIdentityResolver);
    let state_file = std::env::var("WEBB_ADMIN_STATE_FILE")
        .ok()
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_STATE_FILE));

    let options = AdminServiceOptions {
        state_path: Some(state_file.clone()),
        max_history: MAX_HISTORY,
        action_id: POLKIT_ACTION_ID.to_string(),
    };

    let service = AdminService::with_options(backend, authorizer, identity, options);
    let maintenance_service = service.clone();
    tokio::spawn(async move {
        loop {
            maintenance_service.maintenance();
            tokio::time::sleep(MAINTENANCE_INTERVAL).await;
        }
    });

    connection.object_server().at(OBJECT_PATH, service).await?;
    connection.request_name(SERVICE_NAME).await?;

    println!("Webb-shell administration backend");
    println!("Version: {}", env!("CARGO_PKG_VERSION"));
    println!("Operating system: {}", os);
    println!("State file: {}", state_file.display());
    println!("D-Bus system service running...");

    std::future::pending::<()>().await;

    Ok(())
}
