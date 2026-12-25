use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

pub const POLKIT_ACTION_ID: &str = "org.webbshell.Packages.admin";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizationOutcome {
    Authorized,
    Denied,
    Cancelled,
    MissingAgent,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerIdentity {
    pub bus_name: String,
    pub uid: u32,
    pub pid: Option<u32>,
    pub username: Option<String>,
}

impl CallerIdentity {
    pub fn actor(&self) -> String {
        match &self.username {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("uid:{}", self.uid),
        }
    }
}

pub trait Authorizer: Send + Sync {
    fn authorize<'a>(
        &'a self,
        bus_name: &'a str,
        action_id: &'a str,
        cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = AuthorizationOutcome> + Send + 'a>>;

    fn cancel<'a>(
        &'a self,
        cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

pub trait IdentityResolver: Send + Sync {
    fn resolve<'a>(
        &'a self,
        connection: &'a zbus::Connection,
        bus_name: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<CallerIdentity, String>> + Send + 'a>>;
}

pub struct DBusIdentityResolver;

impl IdentityResolver for DBusIdentityResolver {
    fn resolve<'a>(
        &'a self,
        connection: &'a zbus::Connection,
        bus_name: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<CallerIdentity, String>> + Send + 'a>> {
        Box::pin(async move {
            let proxy = zbus::fdo::DBusProxy::new(connection)
                .await
                .map_err(|error| format!("Failed to contact the system bus: {error}"))?;
            let name = zbus::names::BusName::try_from(bus_name)
                .map_err(|error| format!("Invalid caller bus name: {error}"))?;

            let uid = proxy
                .get_connection_unix_user(name.clone())
                .await
                .map_err(|error| format!("Unable to resolve caller uid: {error}"))?;

            let pid = proxy.get_connection_unix_process_id(name).await.ok();

            Ok(CallerIdentity {
                bus_name: bus_name.to_string(),
                uid,
                pid,
                username: lookup_username(uid),
            })
        })
    }
}

pub fn lookup_username(uid: u32) -> Option<String> {
    let contents = std::fs::read_to_string("/etc/passwd").ok()?;

    for line in contents.lines() {
        let mut fields = line.split(':');

        let name = fields.next()?;
        let _password = fields.next()?;
        let id = fields.next()?;

        if id.parse::<u32>().ok() == Some(uid) {
            return Some(name.to_string());
        }
    }

    None
}

pub struct PolkitAuthorizer {
    connection: zbus::Connection,
}

impl PolkitAuthorizer {
    pub fn new(connection: zbus::Connection) -> Self {
        Self { connection }
    }

    async fn proxy(&self) -> Result<zbus::Proxy<'_>, zbus::Error> {
        zbus::Proxy::new(
            &self.connection,
            "org.freedesktop.PolicyKit1",
            "/org/freedesktop/PolicyKit1/Authority",
            "org.freedesktop.PolicyKit1.Authority",
        )
        .await
    }
}

impl Authorizer for PolkitAuthorizer {
    fn authorize<'a>(
        &'a self,
        bus_name: &'a str,
        action_id: &'a str,
        cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = AuthorizationOutcome> + Send + 'a>> {
        Box::pin(async move {
            let proxy = match self.proxy().await {
                Ok(proxy) => proxy,
                Err(error) => {
                    return AuthorizationOutcome::Unavailable(format!(
                        "PolicyKit authority unavailable: {error}"
                    ));
                }
            };

            let mut details: HashMap<String, zbus::OwnedVariant> = HashMap::new();
            details.insert(
                String::from("name"),
                zbus::OwnedVariant::try_from(zbus::Variant::new(bus_name))
                    .expect("bus name is a valid string variant"),
            );

            let subject = (String::from("system-bus-name"), details);
            let check_details: HashMap<String, String> = HashMap::new();
            let flags: u32 = 1;

            let result: Result<(bool, bool, HashMap<String, String>), zbus::Error> = proxy
                .call(
                    "CheckAuthorization",
                    &(subject, action_id, check_details, flags, cancellation_id),
                )
                .await;

            match result {
                Ok((authorized, _challenge, result_details)) => {
                    if authorized {
                        return AuthorizationOutcome::Authorized;
                    }

                    let dismissed = result_details.iter().any(|(key, value)| {
                        let key_lower = key.to_ascii_lowercase();
                        let value_lower = value.to_ascii_lowercase();

                        (key_lower.contains("dismiss") || key_lower.contains("cancel"))
                            && (value_lower == "true" || value_lower == "1" || value_lower == "yes")
                    });

                    if dismissed {
                        AuthorizationOutcome::Cancelled
                    } else {
                        AuthorizationOutcome::Denied
                    }
                }
                Err(error) => {
                    let text = error.to_string();
                    let lower = text.to_ascii_lowercase();

                    if lower.contains("no authentication agent")
                        || lower.contains("authentication agent") && lower.contains("not found")
                    {
                        AuthorizationOutcome::MissingAgent
                    } else if lower.contains("cancel") || lower.contains("dismiss") {
                        AuthorizationOutcome::Cancelled
                    } else {
                        AuthorizationOutcome::Unavailable(format!(
                            "PolicyKit authorization failed: {text}"
                        ))
                    }
                }
            }
        })
    }

    fn cancel<'a>(
        &'a self,
        cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let proxy = self
                .proxy()
                .await
                .map_err(|error| format!("PolicyKit authority unavailable: {error}"))?;

            proxy
                .call::<_, _, ()>("CancelCheckAuthorization", &cancellation_id)
                .await
                .map_err(|error| format!("Failed to cancel PolicyKit check: {error}"))
        })
    }
}

pub type MockOutcomeQueue = std::sync::Mutex<std::collections::VecDeque<AuthorizationOutcome>>;

pub struct MockAuthorizer {
    outcomes: MockOutcomeQueue,
    cancelled: std::sync::Mutex<Vec<String>>,
}

impl MockAuthorizer {
    pub fn new(outcomes: impl IntoIterator<Item = AuthorizationOutcome>) -> Self {
        Self {
            outcomes: std::sync::Mutex::new(outcomes.into_iter().collect()),
            cancelled: std::sync::Mutex::new(Vec::new()),
        }
    }

    pub fn cancelled_ids(&self) -> Vec<String> {
        self.cancelled.lock().unwrap().clone()
    }
}

impl Authorizer for MockAuthorizer {
    fn authorize<'a>(
        &'a self,
        _bus_name: &'a str,
        _action_id: &'a str,
        _cancellation_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = AuthorizationOutcome> + Send + 'a>> {
        Box::pin(async move {
            self.outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(AuthorizationOutcome::Denied)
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

pub struct MockIdentityResolver {
    identity: Result<CallerIdentity, String>,
}

impl MockIdentityResolver {
    pub fn new(uid: u32, username: &str) -> Self {
        Self {
            identity: Ok(CallerIdentity {
                bus_name: String::from(":1.100"),
                uid,
                pid: Some(1234),
                username: Some(username.to_string()),
            }),
        }
    }

    pub fn failing(message: &str) -> Self {
        Self {
            identity: Err(message.to_string()),
        }
    }
}

impl IdentityResolver for MockIdentityResolver {
    fn resolve<'a>(
        &'a self,
        _connection: &'a zbus::Connection,
        _bus_name: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<CallerIdentity, String>> + Send + 'a>> {
        Box::pin(async move { self.identity.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actor_prefers_username() {
        let identity = CallerIdentity {
            bus_name: String::from(":1.2"),
            uid: 1000,
            pid: Some(42),
            username: Some(String::from("cwebb")),
        };

        assert_eq!(identity.actor(), "cwebb");
    }

    #[test]
    fn actor_falls_back_to_uid() {
        let identity = CallerIdentity {
            bus_name: String::from(":1.2"),
            uid: 1000,
            pid: Some(42),
            username: None,
        };

        assert_eq!(identity.actor(), "uid:1000");
    }
}
