use crate::backend::{PackageBackend, create_backend};
use crate::operations::{
    CapabilitiesView, DistributionCapabilities, OperationError, validate_kind_and_shape,
    validate_token,
};
use std::time::Duration;

const ADMIN_SERVICE: &str = "org.webbshell.PackagesAdmin";
const ADMIN_OBJECT: &str = "/org/webbshell/PackagesAdmin";
const ADMIN_INTERFACE: &str = "org.webbshell.PackagesAdmin1";
const ADMIN_TIMEOUT: Duration = Duration::from_secs(5);

pub struct PackageService {
    os: String,
    backend: Box<dyn PackageBackend>,
    admin_connection: tokio::sync::Mutex<Option<zbus::Connection>>,
}

impl PackageService {
    pub fn new(os: String) -> Self {
        let backend = create_backend(&os);

        Self {
            os,
            backend,
            admin_connection: tokio::sync::Mutex::new(None),
        }
    }

    async fn admin_connection(&self) -> Result<zbus::Connection, String> {
        let mut guard = self.admin_connection.lock().await;

        if let Some(connection) = guard.as_ref() {
            return Ok(connection.clone());
        }

        let connection = match tokio::time::timeout(ADMIN_TIMEOUT, zbus::Connection::system()).await
        {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) => {
                return Err(format!(
                    "admin_unavailable: system bus unavailable: {error}"
                ));
            }
            Err(_) => {
                return Err(String::from(
                    "admin_unavailable: system bus connection timed out",
                ));
            }
        };

        *guard = Some(connection.clone());

        Ok(connection)
    }

    async fn reset_admin_connection(&self) {
        let mut guard = self.admin_connection.lock().await;
        *guard = None;
    }

    fn admin_error_to_string(error: zbus::Error) -> String {
        let text = error.to_string();
        let lower = text.to_ascii_lowercase();

        for code in [
            "busy",
            "unknown_operation",
            "invalid_target",
            "invalid_token",
            "unsupported_operation",
            "caller_identity_unavailable",
            "lock_unavailable",
            "operation_running",
            "serialization_failed",
            "token_conflict",
            "access_denied",
            "state_write_failed",
        ] {
            let needle = format!("{code}:");
            if let Some(position) = lower.find(&needle) {
                return text[position..].to_string();
            }
        }

        if lower.contains("serviceunknown")
            || lower.contains("service unknown")
            || lower.contains("namehasnoowner")
            || lower.contains("name has no owner")
            || lower.contains("unknownmethod")
            || lower.contains("unknown method")
            || lower.contains("connection refused")
            || lower.contains("no such file")
            || lower.contains("failed to connect")
        {
            format!("admin_unavailable: {text}")
        } else {
            format!("admin_error: {text}")
        }
    }

    async fn admin_call<T>(&self, method: &str, body: T) -> Result<String, String>
    where
        T: serde::Serialize + zbus::DynamicType,
    {
        let connection = self.admin_connection().await?;

        let proxy =
            match zbus::Proxy::new(&connection, ADMIN_SERVICE, ADMIN_OBJECT, ADMIN_INTERFACE).await
            {
                Ok(proxy) => proxy,
                Err(error) => {
                    self.reset_admin_connection().await;
                    return Err(Self::admin_error_to_string(error));
                }
            };

        match tokio::time::timeout(ADMIN_TIMEOUT, proxy.call::<_, _, String>(method, &body)).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(error)) => {
                let mapped = Self::admin_error_to_string(error);
                if mapped.starts_with("admin_unavailable:") {
                    self.reset_admin_connection().await;
                }
                Err(mapped)
            }
            Err(_) => Err(format!("admin_unavailable: {method} timed out")),
        }
    }

    fn validate_operation_request(
        &self,
        kind: &str,
        target: &str,
        token: &str,
    ) -> Result<(), OperationError> {
        let kind = validate_kind_and_shape(kind, target)?;
        validate_token(token)?;
        self.backend.validate_operation(kind, target.trim())
    }

    async fn preview_operation_request(
        &self,
        kind: &str,
        target: &str,
    ) -> Result<String, OperationError> {
        let kind = validate_kind_and_shape(kind, target)?;
        let target = target.trim();
        self.backend.validate_operation(kind, target)?;
        self.backend
            .preview_operation(kind, target)
            .await
            .map_err(|error| OperationError::new("preview_failed", error))
    }

    async fn combined_capabilities(&self) -> CapabilitiesView {
        let distribution = self.backend.capabilities();

        match self.admin_call("GetCapabilities", ()).await {
            Ok(raw) => match serde_json::from_str::<DistributionCapabilities>(&raw) {
                Ok(admin_capabilities) => {
                    if admin_capabilities.os == distribution.os
                        && admin_capabilities.backend == distribution.backend
                    {
                        let supported = distribution.search
                            || distribution.selected_packages
                            || distribution.generations
                            || !distribution.operations.is_empty();
                        CapabilitiesView {
                            distribution: DistributionCapabilities {
                                operations: admin_capabilities.operations,
                                ..distribution
                            },
                            supported,
                            transport: String::from("dbus"),
                            admin_available: true,
                            admin_error: None,
                        }
                    } else {
                        let supported = distribution.search
                            || distribution.selected_packages
                            || distribution.generations;
                        CapabilitiesView {
                            distribution,
                            supported,
                            transport: String::from("dbus"),
                            admin_available: false,
                            admin_error: Some(format!(
                                "admin_unavailable: capability mismatch ({} / {})",
                                admin_capabilities.os, admin_capabilities.backend
                            )),
                        }
                    }
                }
                Err(error) => {
                    let supported = distribution.search
                        || distribution.selected_packages
                        || distribution.generations;
                    CapabilitiesView {
                        distribution,
                        supported,
                        transport: String::from("dbus"),
                        admin_available: false,
                        admin_error: Some(format!(
                            "admin_unavailable: malformed capability response: {error}"
                        )),
                    }
                }
            },
            Err(error) => {
                let supported = distribution.search
                    || distribution.selected_packages
                    || distribution.generations;
                CapabilitiesView {
                    distribution,
                    supported,
                    transport: String::from("dbus"),
                    admin_available: false,
                    admin_error: Some(error),
                }
            }
        }
    }

    async fn verify_session_caller(
        &self,
        connection: &zbus::Connection,
        header: &zbus::message::Header<'_>,
    ) -> Result<(), OperationError> {
        let sender = header
            .sender()
            .map(|name| name.to_string())
            .ok_or_else(|| {
                OperationError::invalid(
                    "caller_identity_unavailable",
                    "Session request did not include a sender identity",
                )
            })?;

        let proxy = zbus::fdo::DBusProxy::new(connection)
            .await
            .map_err(|error| {
                OperationError::new(
                    "caller_identity_unavailable",
                    format!("Unable to contact session bus: {error}"),
                )
            })?;
        let name = zbus::names::BusName::try_from(sender.as_str()).map_err(|error| {
            OperationError::new(
                "caller_identity_unavailable",
                format!("Invalid session bus caller identity: {error}"),
            )
        })?;
        let uid = proxy
            .get_connection_unix_user(name)
            .await
            .map_err(|error| {
                OperationError::new(
                    "caller_identity_unavailable",
                    format!("Unable to resolve session caller uid: {error}"),
                )
            })?;

        let own_uid = unsafe { libc::geteuid() };

        if uid != own_uid {
            return Err(OperationError::new(
                "caller_identity_unavailable",
                "Session bus caller does not match the session user",
            ));
        }

        Ok(())
    }
}

#[zbus::interface(name = "org.webbshell.Packages1")]
impl PackageService {
    fn get_version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn get_os(&self) -> &str {
        &self.os
    }

    fn get_backend(&self) -> &str {
        self.backend.name()
    }

    fn get_selected_packages(&self) -> zbus::fdo::Result<Vec<String>> {
        self.backend
            .selected_packages()
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn search(&self, query: &str) -> zbus::fdo::Result<String> {
        self.backend
            .search(query)
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn get_generations(&self) -> zbus::fdo::Result<String> {
        self.backend
            .generations()
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn get_capabilities(&self) -> zbus::fdo::Result<String> {
        let capabilities = self.combined_capabilities().await;

        serde_json::to_string(&capabilities)
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }

    async fn preview_operation(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        kind: &str,
        target: &str,
    ) -> zbus::fdo::Result<String> {
        self.verify_session_caller(connection, &header)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        self.preview_operation_request(kind, target)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.format()))
    }

    async fn request_operation(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        kind: &str,
        target: &str,
        token: &str,
    ) -> zbus::fdo::Result<String> {
        self.verify_session_caller(connection, &header)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        self.validate_operation_request(kind, target, token)
            .map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        let target = target.trim().to_string();
        let kind = kind.to_string();
        let token = token.to_string();

        self.admin_call("RequestOperation", (kind, target, token))
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn get_operation(&self, id: &str) -> zbus::fdo::Result<String> {
        validate_operation_id(id).map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        self.admin_call("GetOperation", &id)
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn get_active_operation(&self) -> zbus::fdo::Result<String> {
        self.admin_call("GetActiveOperation", ())
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn get_recent_operations(&self, limit: u32) -> zbus::fdo::Result<String> {
        self.admin_call("GetRecentOperations", (limit,))
            .await
            .map_err(zbus::fdo::Error::Failed)
    }

    async fn cancel_operation(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: &str,
    ) -> zbus::fdo::Result<String> {
        self.verify_session_caller(connection, &header)
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        validate_operation_id(id).map_err(|error| zbus::fdo::Error::Failed(error.format()))?;

        self.admin_call("CancelOperation", &id)
            .await
            .map_err(zbus::fdo::Error::Failed)
    }
}

fn validate_operation_id(id: &str) -> Result<(), OperationError> {
    if id.is_empty() || id.len() > 128 || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(OperationError::invalid(
            "invalid_operation_id",
            "Operation identifier is invalid",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_nix_backend() {
        let service = PackageService::new(String::from("nixos"));

        assert_eq!(service.get_backend(), "nix");
    }

    #[test]
    fn reports_arch_backend() {
        let service = PackageService::new(String::from("arch"));

        assert_eq!(service.get_backend(), "pacman");
    }

    #[test]
    fn reports_unknown_backend() {
        let service = PackageService::new(String::from("unknown"));

        assert_eq!(service.get_backend(), "unsupported");
    }

    #[tokio::test]
    async fn search_rejects_unsupported_os() {
        let service = PackageService::new(String::from("unknown"));

        assert!(service.search("hello").await.is_err());
    }

    #[tokio::test]
    async fn search_handles_empty_query() {
        let service = PackageService::new(String::from("nixos"));

        let result = service.search("").await.unwrap();

        assert_eq!(result, "[]");
    }

    #[tokio::test]
    async fn search_handles_whitespace_query() {
        let service = PackageService::new(String::from("nixos"));

        let result = service.search("   ").await.unwrap();

        assert_eq!(result, "[]");
    }

    #[tokio::test]
    async fn generations_rejects_arch() {
        let service = PackageService::new(String::from("arch"));

        assert!(service.get_generations().await.is_err());
    }

    #[tokio::test]
    async fn generations_rejects_unknown_os() {
        let service = PackageService::new(String::from("unknown"));

        assert!(service.get_generations().await.is_err());
    }

    #[test]
    fn rejects_unknown_operation_before_admin_call() {
        let service = PackageService::new(String::from("nixos"));

        assert_eq!(
            service
                .validate_operation_request("shell", "", "token")
                .unwrap_err()
                .code,
            "unknown_operation"
        );
    }

    #[test]
    fn rejects_invalid_operation_id() {
        assert!(validate_operation_id("bad id").is_err());
        assert!(validate_operation_id("").is_err());
        assert!(validate_operation_id("abc-123").is_ok());
    }
}
