use crate::authorization::{AuthorizationOutcome, Authorizer, CallerIdentity, IdentityResolver};
use crate::backend::PackageBackend;
use crate::operations::{
    MAX_HISTORY, MAX_PROGRESS_PERSIST_INTERVAL_MS, OperationError, OperationRecord, OperationState,
    append_limited_output, now_millis, now_nanos, sanitize_text, truncate_for_log,
    validate_kind_and_shape, validate_token,
};
#[cfg(test)]
use crate::process::OutputCallback;
use crate::transaction::{
    LockHandoffListener, SystemdTransactionLauncher, TransactionJournal, TransactionJournalState,
    TransactionLaunchSpec, TransactionLauncher, TransactionLock, TransactionLockError,
    WORKER_HANDOFF_WAIT, ensure_transaction_dir, journal_path, read_journal, remove_journal,
    transaction_dir_for_state, try_acquire_transaction_lock, write_journal,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

const DEFAULT_ADMIN_STATE_FILE: &str = "/var/lib/webb-shell-admin/operations.json";
const ADMIN_ACTION_ID: &str = crate::authorization::POLKIT_ACTION_ID;
const WORKER_LAUNCH_GRACE_MS: u64 = 10_000;

static NEXT_OPERATION_SEQ: AtomicU64 = AtomicU64::new(1);
static NEXT_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Serialize, Deserialize, Default)]
struct PersistedAdminState {
    #[serde(default)]
    operations: Vec<OperationRecord>,
}

struct AdminState {
    operations: VecDeque<OperationRecord>,
    tokens: HashMap<String, String>,
    max_history: usize,
}

impl AdminState {
    fn new(max_history: usize) -> Self {
        Self {
            operations: VecDeque::new(),
            tokens: HashMap::new(),
            max_history: max_history.max(1),
        }
    }

    fn from_operations(operations: Vec<OperationRecord>, max_history: usize) -> Self {
        let mut state = Self::new(max_history);

        for operation in operations {
            if !operation.request_token.is_empty() {
                state
                    .tokens
                    .insert(operation.request_token.clone(), operation.id.clone());
            }
            state.operations.push_back(operation);
        }

        state.prune();
        state
    }

    fn prune(&mut self) {
        while self.operations.len() > self.max_history {
            if let Some(position) = self
                .operations
                .iter()
                .position(|operation| operation.state.is_terminal())
            {
                if let Some(removed) = self.operations.remove(position)
                    && self.tokens.get(&removed.request_token) == Some(&removed.id)
                {
                    self.tokens.remove(&removed.request_token);
                }
            } else {
                break;
            }
        }
    }

    fn find(&self, id: &str) -> Option<&OperationRecord> {
        self.operations.iter().find(|operation| operation.id == id)
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut OperationRecord> {
        self.operations
            .iter_mut()
            .find(|operation| operation.id == id)
    }

    fn remove_operation(&mut self, id: &str) -> Option<OperationRecord> {
        let position = self
            .operations
            .iter()
            .position(|operation| operation.id == id)?;
        let removed = self.operations.remove(position)?;
        if self.tokens.get(&removed.request_token) == Some(&removed.id) {
            self.tokens.remove(&removed.request_token);
        }
        Some(removed)
    }

    fn active(&self) -> Option<&OperationRecord> {
        self.operations
            .iter()
            .rev()
            .find(|operation| operation.state.is_active())
    }

    fn to_persisted(&self) -> PersistedAdminState {
        PersistedAdminState {
            operations: self.operations.iter().cloned().collect(),
        }
    }
}

#[derive(Clone)]
pub struct AdminService {
    inner: Arc<AdminInner>,
}

struct AdminInner {
    store: Mutex<AdminState>,
    persist_gate: Mutex<()>,
    accept_gate: Mutex<()>,
    pending_cancels: Mutex<HashMap<String, oneshot::Sender<()>>>,
    backend: Arc<dyn PackageBackend>,
    authorizer: Arc<dyn Authorizer>,
    identity: Arc<dyn IdentityResolver>,
    state_path: Option<PathBuf>,
    persistence_blocked: Option<String>,
    action_id: String,
    last_progress_persist: Mutex<u64>,
    transaction_dir: Option<PathBuf>,
    launcher: Arc<dyn TransactionLauncher>,
    reconcile_gate: Mutex<()>,
    configuration_recovery_done: Mutex<bool>,
}

pub struct AdminServiceOptions {
    pub state_path: Option<PathBuf>,
    pub max_history: usize,
    pub action_id: String,
}

impl Default for AdminServiceOptions {
    fn default() -> Self {
        Self {
            state_path: Some(PathBuf::from(DEFAULT_ADMIN_STATE_FILE)),
            max_history: MAX_HISTORY,
            action_id: ADMIN_ACTION_ID.to_string(),
        }
    }
}

impl AdminService {
    pub fn new(
        backend: Arc<dyn PackageBackend>,
        authorizer: Arc<dyn Authorizer>,
        identity: Arc<dyn IdentityResolver>,
    ) -> Self {
        Self::with_options(
            backend,
            authorizer,
            identity,
            AdminServiceOptions::default(),
        )
    }

    pub fn with_options(
        backend: Arc<dyn PackageBackend>,
        authorizer: Arc<dyn Authorizer>,
        identity: Arc<dyn IdentityResolver>,
        options: AdminServiceOptions,
    ) -> Self {
        Self::with_options_and_launcher(
            backend,
            authorizer,
            identity,
            options,
            Arc::new(SystemdTransactionLauncher::new()),
        )
    }

    pub fn with_options_and_launcher(
        backend: Arc<dyn PackageBackend>,
        authorizer: Arc<dyn Authorizer>,
        identity: Arc<dyn IdentityResolver>,
        options: AdminServiceOptions,
        launcher: Arc<dyn TransactionLauncher>,
    ) -> Self {
        let mut operations = Vec::new();
        let mut persistence_blocked = None;

        if let Some(path) = &options.state_path {
            match fs::read_to_string(path) {
                Ok(contents) => match serde_json::from_str::<PersistedAdminState>(&contents) {
                    Ok(state) => operations = state.operations,
                    Err(error) => {
                        eprintln!(
                            "[webb-admin] event=state_load_failed path={} error={}",
                            path.display(),
                            sanitize_text(&error.to_string())
                        );

                        match quarantine_state_file(path, "corrupt") {
                            Ok(preserved) => {
                                eprintln!(
                                    "[webb-admin] event=state_preserved path={} preserved_as={}",
                                    path.display(),
                                    preserved.display()
                                );
                            }
                            Err(error) => {
                                eprintln!(
                                    "[webb-admin] event=state_preserve_failed path={} error={}",
                                    path.display(),
                                    sanitize_text(&error)
                                );
                                persistence_blocked = Some(format!(
                                    "Existing unreadable state file could not be preserved: {error}"
                                ));
                            }
                        }
                    }
                },
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    eprintln!(
                        "[webb-admin] event=state_read_failed path={} error={}",
                        path.display(),
                        sanitize_text(&error.to_string())
                    );

                    match quarantine_state_file(path, "unreadable") {
                        Ok(preserved) => {
                            eprintln!(
                                "[webb-admin] event=state_preserved path={} preserved_as={}",
                                path.display(),
                                preserved.display()
                            );
                        }
                        Err(error) => {
                            eprintln!(
                                "[webb-admin] event=state_preserve_failed path={} error={}",
                                path.display(),
                                sanitize_text(&error)
                            );
                            persistence_blocked = Some(format!(
                                "Existing unreadable state file could not be preserved: {error}"
                            ));
                        }
                    }
                }
            }
        }

        let transaction_dir = options
            .state_path
            .as_ref()
            .and_then(|path| transaction_dir_for_state(path));
        let state = AdminState::from_operations(operations, options.max_history);
        let inner = AdminInner {
            store: Mutex::new(state),
            persist_gate: Mutex::new(()),
            accept_gate: Mutex::new(()),
            pending_cancels: Mutex::new(HashMap::new()),
            backend,
            authorizer,
            identity,
            state_path: options.state_path,
            persistence_blocked,
            action_id: options.action_id,
            last_progress_persist: Mutex::new(0),
            transaction_dir,
            launcher,
            reconcile_gate: Mutex::new(()),
            configuration_recovery_done: Mutex::new(false),
        };

        let service = Self {
            inner: Arc::new(inner),
        };
        service.inner.reconcile_pending(true);

        if service.inner.state_path.is_some()
            && service.inner.persistence_blocked.is_none()
            && let Err(error) = service.inner.persist()
        {
            eprintln!(
                "[webb-admin] event=startup_state_persist_failed error={}",
                sanitize_text(&error)
            );
        }

        service
    }

    pub async fn resolve_caller(
        &self,
        connection: &zbus::Connection,
        sender: &str,
    ) -> Result<CallerIdentity, OperationError> {
        self.inner
            .identity
            .resolve(connection, sender)
            .await
            .map_err(|error| {
                OperationError::new(
                    "caller_identity_unavailable",
                    format!("Unable to establish D-Bus caller identity: {error}"),
                )
            })
    }

    pub async fn request_operation(
        &self,
        identity: CallerIdentity,
        kind: &str,
        target: &str,
        token: &str,
    ) -> Result<String, OperationError> {
        self.inner.request_operation(identity, kind, target, token)
    }

    pub fn get_operation_json(&self, id: &str) -> Result<String, OperationError> {
        self.inner.get_operation_json_for(id, None)
    }

    pub fn get_operation_json_for(
        &self,
        id: &str,
        caller: Option<&CallerIdentity>,
    ) -> Result<String, OperationError> {
        self.inner.get_operation_json_for(id, caller)
    }

    pub fn get_active_operation_json(&self) -> String {
        self.inner.get_active_operation_json_for(None)
    }

    pub fn get_active_operation_json_for(&self, caller: Option<&CallerIdentity>) -> String {
        self.inner.get_active_operation_json_for(caller)
    }

    pub fn get_recent_operations_json(&self, limit: u32) -> String {
        self.inner.get_recent_operations_json_for(limit, None)
    }

    pub fn get_recent_operations_json_for(
        &self,
        limit: u32,
        caller: Option<&CallerIdentity>,
    ) -> String {
        self.inner.get_recent_operations_json_for(limit, caller)
    }

    pub fn capabilities_json(&self) -> Result<String, OperationError> {
        serde_json::to_string(&self.inner.backend.capabilities())
            .map_err(|error| OperationError::new("serialization_failed", error.to_string()))
    }

    pub async fn cancel_operation(&self, id: &str) -> Result<String, OperationError> {
        self.inner.cancel_operation_for(id, None).await
    }

    pub async fn cancel_operation_for(
        &self,
        id: &str,
        caller: Option<&CallerIdentity>,
    ) -> Result<String, OperationError> {
        self.inner.cancel_operation_for(id, caller).await
    }

    pub fn maintenance(&self) {
        self.inner.maintenance();
    }
}

fn caller_can_access(caller: Option<&CallerIdentity>, operation: &OperationRecord) -> bool {
    match caller {
        None => true,
        Some(identity) if identity.uid == 0 => true,
        Some(identity) => operation.caller_uid == Some(identity.uid),
    }
}

impl AdminInner {
    fn store(&self) -> &Mutex<AdminState> {
        &self.store
    }

    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };

        if let Some(reason) = &self.persistence_blocked {
            return Err(reason.clone());
        }

        let _gate = self.persist_gate.lock().unwrap();
        let payload = {
            let state = self.store().lock().unwrap();
            serde_json::to_string_pretty(&state.to_persisted())
                .map_err(|error| format!("state serialization failed: {error}"))?
        };

        write_state_file(path, payload.as_bytes()).inspect_err(|error| {
            eprintln!(
                "[webb-admin] event=state_write_failed path={} error={}",
                path.display(),
                sanitize_text(error)
            );
        })
    }

    fn maintenance(&self) {
        self.reconcile_pending(false);
        self.recover_configuration_once();
    }

    fn recover_configuration_once(&self) {
        if *self.configuration_recovery_done.lock().unwrap() {
            return;
        }
        match try_acquire_transaction_lock(self.backend.lock_path()) {
            Err(TransactionLockError::Busy) => {}
            Err(TransactionLockError::Unavailable(error)) => {
                eprintln!(
                    "[webb-admin] event=recovery_lock_failed error={}",
                    sanitize_text(&error)
                );
            }
            Ok(lock) => {
                let result = self.backend.recover();
                drop(lock);
                *self.configuration_recovery_done.lock().unwrap() = true;
                if let Err(error) = result {
                    eprintln!(
                        "[webb-admin] event=startup_recovery_failed error={}",
                        sanitize_text(&error)
                    );
                }
            }
        }
    }

    fn reconcile_pending(&self, startup: bool) {
        let _gate = self.reconcile_gate.lock().unwrap();
        let active_ids: Vec<String> = {
            let state = self.store.lock().unwrap();
            state
                .operations
                .iter()
                .filter(|operation| {
                    operation.state.is_active()
                        && (startup || operation.state == OperationState::Running)
                })
                .map(|operation| operation.id.clone())
                .collect()
        };
        for id in active_ids {
            self.reconcile_operation(&id, startup);
        }
    }

    fn reconcile_operation(&self, id: &str, startup: bool) {
        let (op_state, outcome_recorded) = {
            let state = self.store.lock().unwrap();
            let Some(operation) = state.find(id) else {
                return;
            };
            if !operation.state.is_active() {
                return;
            }
            if !startup && operation.state != OperationState::Running {
                return;
            }
            (operation.state, operation.outcome_recorded)
        };

        if matches!(
            op_state,
            OperationState::Queued | OperationState::AwaitingAuthorization
        ) {
            self.mark_service_restarted(id);
            return;
        }

        if outcome_recorded {
            self.finish_recorded_outcome(id);
            return;
        }

        let Some(dir) = self.transaction_dir.clone() else {
            self.mark_interrupted_uncertain(
                id,
                "outcome_uncertain",
                "Administration service restarted while the operation was running; no transaction journal store is configured and the outcome is uncertain",
            );
            return;
        };
        let journal_file = journal_path(&dir, id);
        match read_journal(&journal_file) {
            Ok(Some(journal)) => match journal.state {
                TransactionJournalState::Completed => {
                    self.apply_journal_completion(id, &journal_file, journal)
                }
                TransactionJournalState::Running | TransactionJournalState::Launching => {
                    self.update_output_from_journal(id, &journal);
                    self.check_worker_lifecycle(id, &journal_file, Some(journal.state));
                }
            },
            Ok(None) => {
                let message = if startup {
                    "Administration service restarted while the operation was running; the outcome is unknown and the operation was not retried"
                } else {
                    "Operation is running without a transaction journal; the outcome is uncertain and the operation was not retried"
                };
                self.mark_interrupted_uncertain(id, "outcome_uncertain", message);
            }
            Err(error) => {
                eprintln!(
                    "[webb-admin] event=transaction_journal_read_failed id={} error={}",
                    id,
                    sanitize_text(&error)
                );
                self.check_worker_lifecycle(id, &journal_file, None);
            }
        }
    }

    fn update_output_from_journal(&self, id: &str, journal: &TransactionJournal) {
        if journal.output.is_empty() && !journal.output_truncated && !journal.output_incomplete {
            return;
        }
        let changed = {
            let mut state = self.store.lock().unwrap();
            let Some(operation) = state.find_mut(id) else {
                return;
            };
            if operation.state != OperationState::Running {
                return;
            }
            if operation.output != journal.output
                || operation.output_truncated != journal.output_truncated
                || operation.output_incomplete != journal.output_incomplete
            {
                operation.output = journal.output.clone();
                operation.output_truncated = journal.output_truncated;
                operation.output_incomplete = journal.output_incomplete;
                operation.updated_at = now_millis();
                true
            } else {
                false
            }
        };
        if changed {
            let now = now_millis();
            let mut last = self.last_progress_persist.lock().unwrap();
            if now.saturating_sub(*last) >= MAX_PROGRESS_PERSIST_INTERVAL_MS {
                *last = now;
                drop(last);
                if let Err(error) = self.persist() {
                    eprintln!(
                        "[webb-admin] event=progress_persist_failed id={} error={}",
                        id,
                        sanitize_text(&error)
                    );
                }
            }
        }
    }

    fn check_worker_lifecycle(
        &self,
        id: &str,
        journal_file: &Path,
        known_state: Option<TransactionJournalState>,
    ) {
        match try_acquire_transaction_lock(self.backend.lock_path()) {
            Err(TransactionLockError::Busy) => {}
            Err(TransactionLockError::Unavailable(error)) => {
                eprintln!(
                    "[webb-admin] event=transaction_lock_probe_failed id={} error={}",
                    id,
                    sanitize_text(&error)
                );
            }
            Ok(lock) => match read_journal(journal_file) {
                Ok(Some(journal)) if journal.state == TransactionJournalState::Completed => {
                    drop(lock);
                    self.apply_journal_completion(id, journal_file, journal);
                }
                Ok(Some(journal)) => {
                    if journal.state == TransactionJournalState::Launching
                        && known_state
                            .is_none_or(|state| state == TransactionJournalState::Launching)
                        && now_millis().saturating_sub(journal.updated_at) < WORKER_LAUNCH_GRACE_MS
                    {
                        drop(lock);
                        return;
                    }
                    let _ = remove_journal(journal_file);
                    drop(lock);
                    self.mark_interrupted_uncertain(
                            id,
                            "outcome_uncertain",
                            "Transaction worker terminated without durable completion evidence; the outcome is uncertain and the operation was not retried",
                        );
                }
                Ok(None) => {
                    drop(lock);
                    self.mark_interrupted_uncertain(
                            id,
                            "outcome_uncertain",
                            "Transaction journal disappeared before worker completion; the outcome is uncertain and the operation was not retried",
                        );
                }
                Err(error) => {
                    let _ = remove_journal(journal_file);
                    drop(lock);
                    eprintln!(
                        "[webb-admin] event=transaction_journal_read_failed id={} error={}",
                        id,
                        sanitize_text(&error)
                    );
                    self.mark_interrupted_uncertain(
                            id,
                            "outcome_uncertain",
                            "Transaction journal was unreadable and the outcome is uncertain; the operation was not retried",
                        );
                }
            },
        }
    }

    fn mark_service_restarted(&self, id: &str) {
        let mut store = self.store.lock().unwrap();
        let Some(operation) = store.find_mut(id) else {
            return;
        };
        if operation.state.is_terminal() {
            return;
        }
        operation.cancel_requested = false;
        let previous = operation.state;
        let now = now_millis();
        if !operation.try_transition(OperationState::Interrupted, now) {
            operation.force_state(OperationState::Interrupted, now);
        }
        operation.set_error(
            "service_restarted",
            "Administration service restarted before execution started",
        );
        log_event(
            "state_reconciled",
            operation,
            &format!("from={} evidence=pre_execution", previous.as_str()),
        );
        drop(store);
        if let Err(error) = self.persist() {
            eprintln!(
                "[webb-admin] event=reconcile_persist_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
        }
    }

    fn finish_recorded_outcome(&self, id: &str) {
        let mut store = self.store.lock().unwrap();
        let Some(operation) = store.find_mut(id) else {
            return;
        };
        if operation.state.is_terminal() || operation.state != OperationState::Running {
            return;
        }
        let previous = operation.state;
        let now = now_millis();
        if operation.outcome_uncertain {
            let code = operation
                .error_code
                .clone()
                .unwrap_or_else(|| String::from("outcome_uncertain"));
            let message = operation.error.clone().unwrap_or_else(|| {
                String::from("Operation ran but its outcome is uncertain; it was not retried")
            });
            if !operation.try_transition(OperationState::Interrupted, now) {
                operation.force_state(OperationState::Interrupted, now);
            }
            operation.set_error(&code, message);
            log_event(
                "state_reconciled",
                operation,
                &format!("from={} evidence=recorded_uncertain", previous.as_str()),
            );
        } else if operation.outcome_success == Some(true) {
            if !operation.try_transition(OperationState::Succeeded, now) {
                operation.force_state(OperationState::Succeeded, now);
            }
            log_event(
                "state_reconciled",
                operation,
                &format!("from={} evidence=recorded_success", previous.as_str()),
            );
        } else if operation.outcome_success == Some(false) {
            if !operation.try_transition(OperationState::Failed, now) {
                operation.force_state(OperationState::Failed, now);
            }
            if operation.error_code.is_none() {
                operation.set_error(
                    "operation_failed",
                    "Operation failed before the service restarted",
                );
            }
            log_event(
                "state_reconciled",
                operation,
                &format!("from={} evidence=recorded_failure", previous.as_str()),
            );
        } else {
            if !operation.try_transition(OperationState::Interrupted, now) {
                operation.force_state(OperationState::Interrupted, now);
            }
            operation.set_error(
                "outcome_uncertain",
                "Operation recorded an incomplete outcome before the service restarted",
            );
            log_event(
                "state_reconciled",
                operation,
                &format!("from={} evidence=incomplete", previous.as_str()),
            );
        }
        drop(store);
        if let Err(error) = self.persist() {
            eprintln!(
                "[webb-admin] event=reconcile_persist_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
        }
    }

    fn mark_interrupted_uncertain(&self, id: &str, code: &str, message: &str) {
        let mut store = self.store.lock().unwrap();
        let Some(operation) = store.find_mut(id) else {
            return;
        };
        if operation.state.is_terminal() || operation.state != OperationState::Running {
            return;
        }
        let now = now_millis();
        if !operation.try_transition(OperationState::Interrupted, now) {
            operation.force_state(OperationState::Interrupted, now);
        }
        operation.outcome_recorded = true;
        operation.outcome_success = Some(false);
        operation.outcome_uncertain = true;
        operation.set_error(code, message);
        log_event(
            "operation_uncertain",
            operation,
            "reason=worker_not_completed",
        );
        drop(store);
        if let Err(error) = self.persist() {
            eprintln!(
                "[webb-admin] event=reconcile_persist_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
        }
    }

    fn apply_journal_completion(&self, id: &str, journal_file: &Path, journal: TransactionJournal) {
        let Some(outcome) = journal.outcome.clone() else {
            self.mark_interrupted_uncertain(
                id,
                "outcome_uncertain",
                "Transaction journal completed without outcome evidence; the outcome is uncertain and the operation was not retried",
            );
            let _ = remove_journal(journal_file);
            return;
        };
        {
            let mut state = self.store.lock().unwrap();
            let Some(operation) = state.find_mut(id) else {
                drop(state);
                let _ = remove_journal(journal_file);
                return;
            };
            if operation.state.is_terminal() {
                drop(state);
                let _ = remove_journal(journal_file);
                return;
            }
            if operation.state != OperationState::Running {
                return;
            }
            let now = now_millis();
            operation.exit_code = outcome.exit_code;
            let mut bounded = String::new();
            let mut truncated = outcome.output_truncated;
            append_limited_output(&mut bounded, &mut truncated, &outcome.output);
            operation.output = bounded;
            operation.output_truncated = truncated;
            operation.output_incomplete = outcome.output_incomplete;
            if !outcome.success {
                let code = outcome.error_code.as_deref().unwrap_or("operation_failed");
                let message = outcome
                    .error
                    .clone()
                    .unwrap_or_else(|| String::from("Operation failed"));
                operation.set_error(code, message);
            }
            operation.outcome_recorded = true;
            operation.outcome_success = Some(outcome.success && !outcome.uncertain);
            operation.outcome_uncertain = outcome.uncertain;
            let next = if outcome.uncertain {
                OperationState::Interrupted
            } else if outcome.success {
                OperationState::Succeeded
            } else {
                OperationState::Failed
            };
            if !operation.try_transition(next, now) {
                operation.force_state(next, now);
            }
            if outcome.uncertain && operation.error_code.is_none() {
                operation.set_error(
                    "outcome_uncertain",
                    "Operation completed with an uncertain outcome",
                );
            }
            if outcome.uncertain {
                log_event("operation_uncertain", operation, "evidence=worker_journal");
            } else if outcome.success {
                log_event("operation_completed", operation, "evidence=worker_journal");
            } else {
                log_event("operation_failed", operation, "evidence=worker_journal");
            }
        }

        if let Err(error) = self.persist() {
            eprintln!(
                "[webb-admin] event=post_execution_persist_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
            let mut state = self.store.lock().unwrap();
            if let Some(operation) = state.find_mut(id) {
                let now = now_millis();
                operation.force_state(OperationState::Interrupted, now);
                operation.outcome_uncertain = true;
                operation.outcome_success = Some(false);
                operation.set_error(
                    "outcome_uncertain",
                    format!(
                        "Operation executed but its result could not be persisted; the outcome is uncertain: {error}"
                    ),
                );
                log_event(
                    "operation_uncertain",
                    operation,
                    "reason=post_execution_persist_failed",
                );
            }
            drop(state);
            let _ = self.persist();
            return;
        }

        if let Err(error) = remove_journal(journal_file) {
            eprintln!(
                "[webb-admin] event=transaction_journal_cleanup_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
        }
    }

    fn request_operation(
        self: &Arc<Self>,
        identity: CallerIdentity,
        kind: &str,
        target: &str,
        token: &str,
    ) -> Result<String, OperationError> {
        let kind = validate_kind_and_shape(kind, target)?;
        validate_token(token)?;

        let target = target.trim().to_string();

        self.backend.validate_operation(kind, &target)?;

        self.reconcile_pending(false);

        let _accept_gate = self.accept_gate.lock().unwrap();
        let mut state = self.store().lock().unwrap();

        if let Some(existing_id) = state.tokens.get(token).cloned() {
            if let Some(existing) = state.find(&existing_id) {
                if existing.caller_uid != Some(identity.uid)
                    || existing.kind != kind
                    || existing.target != target
                {
                    return Err(OperationError::new(
                        "token_conflict",
                        "Request token was already used for a different operation",
                    ));
                }

                return serde_json::to_string(existing).map_err(|error| {
                    OperationError::new("serialization_failed", error.to_string())
                });
            }
            state.tokens.remove(token);
        }

        if let Some(active) = state.active() {
            return Err(OperationError::new(
                "busy",
                format!(
                    "Another package operation is already active ({})",
                    active.state.as_str()
                ),
            ));
        }

        let lock = match try_acquire_lock(self.backend.lock_path()) {
            Ok(lock) => lock,
            Err(error) if error.code == "busy" => {
                let previous_finished = state
                    .operations
                    .back()
                    .and_then(|operation| operation.finished_at)
                    .is_some();
                if !previous_finished {
                    return Err(error);
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
                loop {
                    if std::time::Instant::now() >= deadline {
                        return Err(error);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    match try_acquire_lock(self.backend.lock_path()) {
                        Ok(lock) => break lock,
                        Err(retry) if retry.code == "busy" => continue,
                        Err(retry) => return Err(retry),
                    }
                }
            }
            Err(error) => return Err(error),
        };

        let now = now_millis();
        let id = loop {
            let sequence = NEXT_OPERATION_SEQ.fetch_add(1, Ordering::SeqCst);
            let candidate = format!("{:x}-{:x}-{:x}", now_nanos(), std::process::id(), sequence);
            if state.find(&candidate).is_none() {
                break candidate;
            }
        };

        let operation = OperationRecord {
            id: id.clone(),
            request_token: token.to_string(),
            kind,
            target: target.clone(),
            state: OperationState::Queued,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
            caller_uid: Some(identity.uid),
            actor: Some(identity.actor()),
            authorized: None,
            exit_code: None,
            error_code: None,
            error: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            outcome_recorded: false,
            outcome_success: None,
            outcome_uncertain: false,
            cancel_requested: false,
            subject_bus_name: identity.bus_name.clone(),
        };

        log_event("operation_accepted", &operation, "");
        state.operations.push_back(operation.clone());
        state.tokens.insert(token.to_string(), id.clone());
        state.prune();

        let snapshot = match serde_json::to_string(&operation) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                state.remove_operation(&id);
                return Err(OperationError::new(
                    "serialization_failed",
                    error.to_string(),
                ));
            }
        };
        drop(state);

        if let Err(error) = self.persist() {
            let mut state = self.store().lock().unwrap();
            state.remove_operation(&id);
            return Err(OperationError::new(
                "state_write_failed",
                format!("Unable to persist operation acceptance: {error}"),
            ));
        }

        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.pending_cancels
            .lock()
            .unwrap()
            .insert(id.clone(), cancel_tx);

        let inner = Arc::clone(self);
        let operation_id = id.clone();
        tokio::spawn(async move {
            run_operation(inner, operation_id, lock, cancel_rx).await;
        });

        Ok(snapshot)
    }

    fn get_operation_json_for(
        &self,
        id: &str,
        caller: Option<&CallerIdentity>,
    ) -> Result<String, OperationError> {
        let state = self.store().lock().unwrap();
        let operation = state
            .find(id)
            .ok_or_else(|| OperationError::new("unknown_operation", "Operation was not found"))?;

        if !caller_can_access(caller, operation) {
            return Err(OperationError::new(
                "access_denied",
                "Operation belongs to a different caller",
            ));
        }

        serde_json::to_string(operation)
            .map_err(|error| OperationError::new("serialization_failed", error.to_string()))
    }

    fn get_active_operation_json_for(&self, caller: Option<&CallerIdentity>) -> String {
        let state = self.store().lock().unwrap();

        let active =
            state.operations.iter().rev().find(|operation| {
                operation.state.is_active() && caller_can_access(caller, operation)
            });

        match active {
            Some(operation) => {
                serde_json::to_string(operation).unwrap_or_else(|_| String::from("null"))
            }
            None => String::from("null"),
        }
    }

    fn get_recent_operations_json_for(
        &self,
        limit: u32,
        caller: Option<&CallerIdentity>,
    ) -> String {
        let state = self.store().lock().unwrap();
        let limit = (limit as usize).clamp(1, state.max_history);
        let operations: Vec<&OperationRecord> = state
            .operations
            .iter()
            .rev()
            .filter(|operation| caller_can_access(caller, operation))
            .take(limit)
            .collect();

        serde_json::to_string(&operations).unwrap_or_else(|_| String::from("[]"))
    }

    async fn cancel_operation_for(
        &self,
        id: &str,
        caller: Option<&CallerIdentity>,
    ) -> Result<String, OperationError> {
        {
            let mut state = self.store().lock().unwrap();
            let operation = state.find_mut(id).ok_or_else(|| {
                OperationError::new("unknown_operation", "Operation was not found")
            })?;

            if !caller_can_access(caller, operation) {
                return Err(OperationError::new(
                    "access_denied",
                    "Operation belongs to a different caller",
                ));
            }

            if operation.state == OperationState::Running {
                return Err(OperationError::new(
                    "operation_running",
                    "A running package transaction cannot be cancelled safely",
                ));
            }

            if operation.state.is_terminal() {
                return serde_json::to_string(operation).map_err(|error| {
                    OperationError::new("serialization_failed", error.to_string())
                });
            }

            operation.cancel_requested = true;
            let now = now_millis();

            if !operation.try_transition(OperationState::Cancelled, now) {
                return Err(OperationError::new(
                    "invalid_state_transition",
                    "Operation could not be cancelled from its current state",
                ));
            }

            operation.set_error(
                "cancelled_by_request",
                "Operation cancelled before execution",
            );
            log_event(
                "state_transition",
                operation,
                "to=cancelled reason=caller_request",
            );
        }

        if let Some(sender) = self.pending_cancels.lock().unwrap().remove(id) {
            let _ = sender.send(());
        }

        if let Err(error) = self.authorizer.cancel(id).await {
            eprintln!(
                "[webb-admin] event=cancel_request_failed id={} error={}",
                id,
                sanitize_text(&error)
            );
        }

        if let Err(error) = self.persist() {
            return Err(OperationError::new(
                "state_write_failed",
                format!("Operation cancelled but state could not be persisted: {error}"),
            ));
        }

        self.get_operation_json_for(id, caller)
    }
}

async fn run_operation(
    inner: Arc<AdminInner>,
    id: String,
    lock: TransactionLock,
    cancel_rx: oneshot::Receiver<()>,
) {
    let mut hold_lock = Some(lock);

    let (bus_name, initial_state) = {
        let mut state = inner.store.lock().unwrap();
        let Some(operation) = state.find_mut(&id) else {
            inner.pending_cancels.lock().unwrap().remove(&id);
            return;
        };

        if operation.state == OperationState::Queued && !operation.cancel_requested {
            let _ = operation.try_transition(OperationState::AwaitingAuthorization, now_millis());
            log_event("state_transition", operation, "to=awaiting_authorization");
            (operation.subject_bus_name.clone(), Some(operation.state))
        } else if operation.state == OperationState::Queued {
            let _ = operation.try_transition(OperationState::Cancelled, now_millis());
            operation.set_error(
                "cancelled_by_request",
                "Operation cancelled before execution",
            );
            log_event(
                "state_transition",
                operation,
                "to=cancelled reason=cancelled_before_worker",
            );
            (String::new(), None)
        } else {
            (String::new(), None)
        }
    };

    let Some(initial_state) = initial_state else {
        inner.pending_cancels.lock().unwrap().remove(&id);
        drop(hold_lock.take());
        let _ = inner.persist();
        return;
    };

    if initial_state != OperationState::AwaitingAuthorization {
        inner.pending_cancels.lock().unwrap().remove(&id);
        drop(hold_lock.take());
        let _ = inner.persist();
        return;
    }

    if let Err(error) = inner.persist() {
        inner.pending_cancels.lock().unwrap().remove(&id);
        drop(hold_lock.take());
        finish_without_execution(
            &inner,
            &id,
            None,
            OperationState::Failed,
            "state_write_failed",
            &format!("Unable to persist pre-authorization state: {error}"),
        );
        return;
    }

    let outcome = tokio::select! {
        outcome = inner.authorizer.authorize(&bus_name, &inner.action_id, &id) => outcome,
        _ = cancel_rx => AuthorizationOutcome::Cancelled,
    };

    inner.pending_cancels.lock().unwrap().remove(&id);

    match outcome {
        AuthorizationOutcome::Authorized => {}
        AuthorizationOutcome::Denied => {
            drop(hold_lock.take());
            finish_without_execution(
                &inner,
                &id,
                Some(false),
                OperationState::Failed,
                "authorization_denied",
                "Authorization was denied",
            );
            return;
        }
        AuthorizationOutcome::Cancelled => {
            drop(hold_lock.take());
            let cancel_requested = inner
                .store
                .lock()
                .unwrap()
                .find(&id)
                .map(|operation| operation.cancel_requested)
                .unwrap_or(false);
            let (code, message) = if cancel_requested {
                (
                    "cancelled_by_request",
                    "Operation cancelled before execution",
                )
            } else {
                ("authorization_cancelled", "Authorization was cancelled")
            };
            finish_without_execution(
                &inner,
                &id,
                Some(false),
                OperationState::Cancelled,
                code,
                message,
            );
            return;
        }
        AuthorizationOutcome::MissingAgent => {
            drop(hold_lock.take());
            finish_without_execution(
                &inner,
                &id,
                Some(false),
                OperationState::Failed,
                "authorization_missing_agent",
                "No PolicyKit authentication agent is available",
            );
            return;
        }
        AuthorizationOutcome::Unavailable(message) => {
            drop(hold_lock.take());
            finish_without_execution(
                &inner,
                &id,
                Some(false),
                OperationState::Failed,
                "authorization_unavailable",
                &message,
            );
            return;
        }
    }

    let (kind, target) = {
        let mut state = inner.store.lock().unwrap();
        let Some(operation) = state.find_mut(&id) else {
            drop(hold_lock.take());
            return;
        };

        if operation.state != OperationState::AwaitingAuthorization {
            drop(state);
            drop(hold_lock.take());
            return;
        }

        operation.authorized = Some(true);
        if !operation.try_transition(OperationState::Running, now_millis()) {
            operation.force_state(OperationState::Running, now_millis());
        }
        log_event("state_transition", operation, "to=running");
        (operation.kind, operation.target.clone())
    };

    let transaction_dir = match inner.transaction_dir.clone() {
        Some(dir) => dir,
        None => {
            drop(hold_lock.take());
            finish_without_execution(
                &inner,
                &id,
                Some(true),
                OperationState::Failed,
                "transaction_store_unavailable",
                "Transaction journal store is not configured",
            );
            return;
        }
    };
    if let Err(error) = ensure_transaction_dir(&transaction_dir) {
        drop(hold_lock.take());
        finish_without_execution(
            &inner,
            &id,
            Some(true),
            OperationState::Failed,
            "journal_write_failed",
            &format!("Unable to create transaction journal directory: {error}"),
        );
        return;
    }
    let journal_file = journal_path(&transaction_dir, &id);
    let initial_journal = TransactionJournal::launching(&id, kind, &target, now_millis());
    if let Err(error) = write_journal(&journal_file, &initial_journal) {
        drop(hold_lock.take());
        finish_without_execution(
            &inner,
            &id,
            Some(true),
            OperationState::Failed,
            "journal_write_failed",
            &format!("Unable to write transaction journal before execution: {error}"),
        );
        return;
    }

    if let Err(error) = inner.persist() {
        let _ = remove_journal(&journal_file);
        drop(hold_lock.take());
        finish_without_execution(
            &inner,
            &id,
            Some(true),
            OperationState::Failed,
            "state_write_failed",
            &format!("Unable to persist pre-execution state: {error}"),
        );
        return;
    }

    let handoff = match LockHandoffListener::bind(&journal_file) {
        Ok(handoff) => handoff,
        Err(error) => {
            let _ = remove_journal(&journal_file);
            drop(hold_lock.take());
            inner.pending_cancels.lock().unwrap().remove(&id);
            finish_without_execution(
                &inner,
                &id,
                Some(true),
                OperationState::Failed,
                "worker_launch_failed",
                &format!("Unable to prepare transaction lock handoff: {error}"),
            );
            return;
        }
    };

    let launch_spec = TransactionLaunchSpec {
        operation_id: id.clone(),
        journal_path: journal_file.clone(),
    };
    if let Err(error) = inner.launcher.launch(&launch_spec).await {
        let _ = remove_journal(&journal_file);
        drop(handoff);
        drop(hold_lock.take());
        inner.pending_cancels.lock().unwrap().remove(&id);
        finish_without_execution(
            &inner,
            &id,
            Some(true),
            OperationState::Failed,
            "worker_launch_failed",
            &format!("Unable to start transaction worker: {error}"),
        );
        return;
    }

    let handoff_result = match hold_lock.as_ref() {
        Some(lock) => handoff.handoff(lock, WORKER_HANDOFF_WAIT).await,
        None => Err(String::from(
            "Transaction lock was not held during worker launch",
        )),
    };
    if let Err(error) = handoff_result {
        let _ = remove_journal(&journal_file);
        drop(handoff);
        drop(hold_lock.take());
        inner.pending_cancels.lock().unwrap().remove(&id);
        finish_without_execution(
            &inner,
            &id,
            Some(true),
            OperationState::Failed,
            "worker_launch_failed",
            &format!("Unable to hand off transaction lock to worker: {error}"),
        );
        return;
    }
    drop(handoff);
    drop(hold_lock.take());
    inner.pending_cancels.lock().unwrap().remove(&id);

    loop {
        inner.reconcile_pending(false);
        let terminal = {
            let state = inner.store.lock().unwrap();
            state
                .find(&id)
                .map(|operation| operation.state.is_terminal())
                .unwrap_or(true)
        };
        if terminal {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}
fn finish_without_execution(
    inner: &Arc<AdminInner>,
    id: &str,
    authorized: Option<bool>,
    state: OperationState,
    code: &str,
    message: &str,
) {
    let mut store = inner.store.lock().unwrap();
    let Some(operation) = store.find_mut(id) else {
        return;
    };

    if operation.state.is_terminal() {
        return;
    }

    if authorized.is_some() {
        operation.authorized = authorized;
    }
    if !operation.try_transition(state, now_millis()) {
        operation.force_state(state, now_millis());
    }
    operation.set_error(code, message);
    log_event(
        "state_transition",
        operation,
        &format!("to={}", state.as_str()),
    );
    drop(store);
    if let Err(error) = inner.persist() {
        eprintln!(
            "[webb-admin] event=terminal_state_persist_failed id={} error={}",
            id,
            sanitize_text(&error)
        );
    }
}

fn try_acquire_lock(path: &str) -> Result<TransactionLock, OperationError> {
    match try_acquire_transaction_lock(path) {
        Ok(lock) => Ok(lock),
        Err(TransactionLockError::Busy) => Err(OperationError::new(
            "busy",
            "Another package operation is already running",
        )),
        Err(TransactionLockError::Unavailable(error)) => {
            Err(OperationError::new("lock_unavailable", error))
        }
    }
}

fn quarantine_state_file(path: &Path, label: &str) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("State path has no parent"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| String::from("State path has no filename"))?;

    let mut attempt = 0u32;
    let target = loop {
        let nonce = format!(
            "{}-{}-{}-{}",
            now_nanos(),
            std::process::id(),
            NEXT_TEMP_SEQ.fetch_add(1, Ordering::SeqCst),
            attempt
        );
        let candidate = parent.join(format!(".{file_name}.{label}-{nonce}"));
        if !candidate.exists() {
            break candidate;
        }
        attempt += 1;
        if attempt > 64 {
            return Err(String::from("Unable to allocate a preservation filename"));
        }
    };

    fs::rename(path, &target).map_err(|error| error.to_string())?;
    fsync_directory(parent)?;
    Ok(target)
}

fn write_state_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("State path has no parent"))?;

    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| String::from("State path has no filename"))?;

    let mut attempt = 0u32;
    let (temp_path, mut file) = loop {
        let nonce = format!(
            "{}-{}-{}-{}",
            now_nanos(),
            std::process::id(),
            NEXT_TEMP_SEQ.fetch_add(1, Ordering::SeqCst),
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
        file.write_all(b"\n").map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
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

fn fsync_directory(parent: &Path) -> Result<(), String> {
    let directory = File::open(parent).map_err(|error| error.to_string())?;
    directory.sync_all().map_err(|error| error.to_string())
}

fn log_event(event: &str, operation: &OperationRecord, extra: &str) {
    let target = sanitize_text(&operation.target);
    let actor = operation
        .actor
        .as_deref()
        .map(sanitize_text)
        .unwrap_or_default();
    let output = if operation.state.is_terminal() {
        format!(" output={:?}", truncate_for_log(&operation.output))
    } else {
        String::new()
    };

    eprintln!(
        "[webb-admin] event={} id={} kind={} target={:?} state={} actor={:?} authorized={:?} exit={:?} error_code={:?} {} {}",
        event,
        operation.id,
        operation.kind.as_str(),
        target,
        operation.state.as_str(),
        actor,
        operation.authorized,
        operation.exit_code,
        operation.error_code,
        extra,
        output
    );
}

fn map_error(error: OperationError) -> zbus::fdo::Error {
    zbus::fdo::Error::Failed(error.format())
}

fn header_sender(header: &zbus::message::Header<'_>) -> Result<String, OperationError> {
    header.sender().map(|name| name.to_string()).ok_or_else(|| {
        OperationError::new(
            "caller_identity_unavailable",
            "D-Bus request did not include a sender identity",
        )
    })
}

#[zbus::interface(name = "org.webbshell.PackagesAdmin1")]
impl AdminService {
    fn get_version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn get_capabilities(&self) -> zbus::fdo::Result<String> {
        self.capabilities_json().map_err(map_error)
    }

    #[zbus(name = "RequestOperation")]
    async fn request_operation_dbus(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        kind: &str,
        target: &str,
        token: &str,
    ) -> zbus::fdo::Result<String> {
        let sender = header_sender(&header).map_err(map_error)?;
        let identity = self
            .resolve_caller(connection, &sender)
            .await
            .map_err(map_error)?;

        self.request_operation(identity, kind, target, token)
            .await
            .map_err(map_error)
    }

    #[zbus(name = "GetOperation")]
    async fn get_operation_dbus(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: &str,
    ) -> zbus::fdo::Result<String> {
        let sender = header_sender(&header).map_err(map_error)?;
        let identity = self
            .resolve_caller(connection, &sender)
            .await
            .map_err(map_error)?;

        self.get_operation_json_for(id, Some(&identity))
            .map_err(map_error)
    }

    #[zbus(name = "GetActiveOperation")]
    async fn get_active_operation_dbus(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let sender = header_sender(&header).map_err(map_error)?;
        let identity = self
            .resolve_caller(connection, &sender)
            .await
            .map_err(map_error)?;

        Ok(self.get_active_operation_json_for(Some(&identity)))
    }

    #[zbus(name = "GetRecentOperations")]
    async fn get_recent_operations_dbus(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        limit: u32,
    ) -> zbus::fdo::Result<String> {
        let sender = header_sender(&header).map_err(map_error)?;
        let identity = self
            .resolve_caller(connection, &sender)
            .await
            .map_err(map_error)?;

        Ok(self.get_recent_operations_json_for(limit, Some(&identity)))
    }

    #[zbus(name = "CancelOperation")]
    async fn cancel_operation_dbus(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        id: &str,
    ) -> zbus::fdo::Result<String> {
        let sender = header_sender(&header).map_err(map_error)?;
        let identity = self
            .resolve_caller(connection, &sender)
            .await
            .map_err(map_error)?;

        self.cancel_operation_for(id, Some(&identity))
            .await
            .map_err(map_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authorization::MockAuthorizer;
    use crate::backend::{BackendFuture, BackendResult, OperationExecution};
    use crate::operations::{
        DistributionCapabilities, MAX_OUTPUT_BYTES, OperationKind, is_valid_nix_attribute,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tokio::sync::Semaphore;

    struct MockBackend {
        lock_path: String,
        calls: Mutex<Vec<(OperationKind, String)>>,
        result: Mutex<OperationExecution>,
    }

    impl MockBackend {
        fn new(lock_path: PathBuf) -> Self {
            Self {
                lock_path: lock_path.to_string_lossy().to_string(),
                calls: Mutex::new(Vec::new()),
                result: Mutex::new(OperationExecution::success(
                    String::from("ok"),
                    false,
                    Some(0),
                )),
            }
        }

        fn calls(&self) -> Vec<(OperationKind, String)> {
            self.calls.lock().unwrap().clone()
        }

        fn set_result(&self, result: OperationExecution) {
            *self.result.lock().unwrap() = result;
        }
    }

    impl PackageBackend for MockBackend {
        fn name(&self) -> &str {
            "mock"
        }

        fn capabilities(&self) -> DistributionCapabilities {
            DistributionCapabilities {
                os: String::from("nixos"),
                backend: String::from("mock"),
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

        fn validate_operation(
            &self,
            kind: OperationKind,
            target: &str,
        ) -> Result<(), OperationError> {
            validate_kind_and_shape(kind.as_str(), target)?;

            if kind.requires_target() && !is_valid_nix_attribute(target.trim()) {
                return Err(OperationError::invalid("invalid_target", "Invalid target"));
            }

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
                let result = self.result.lock().unwrap().clone();
                Ok(result)
            })
        }

        fn lock_path(&self) -> &str {
            &self.lock_path
        }
    }

    struct ThreadLauncher {
        backend: Arc<dyn PackageBackend>,
        handles: Mutex<Vec<std::thread::JoinHandle<()>>>,
    }

    impl ThreadLauncher {
        fn new(backend: Arc<dyn PackageBackend>) -> Self {
            Self {
                backend,
                handles: Mutex::new(Vec::new()),
            }
        }

        fn join_all(&self) {
            let handles: Vec<_> = std::mem::take(&mut *self.handles.lock().unwrap());
            for handle in handles {
                let _ = handle.join();
            }
        }
    }

    impl TransactionLauncher for ThreadLauncher {
        fn launch<'a>(
            &'a self,
            spec: &'a TransactionLaunchSpec,
        ) -> crate::transaction::LauncherFuture<'a> {
            let backend = Arc::clone(&self.backend);
            let journal_path = spec.journal_path.clone();
            let worker_name = format!("webb-worker-{}", spec.operation_id);
            let handle = match std::thread::Builder::new()
                .name(worker_name)
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("worker runtime");
                    if let Err(error) = runtime.block_on(
                        crate::transaction::run_transaction_worker(backend, journal_path),
                    ) {
                        eprintln!("[webb-admin-test] event=worker_failed error={error}");
                    }
                }) {
                Ok(handle) => handle,
                Err(error) => {
                    let message = format!("Unable to spawn test transaction worker: {error}");
                    return Box::pin(async move { Err(message) });
                }
            };
            self.handles.lock().unwrap().push(handle);
            Box::pin(async { Ok(()) })
        }
    }

    fn test_launcher(backend: Arc<dyn PackageBackend>) -> Arc<dyn TransactionLauncher> {
        Arc::new(ThreadLauncher::new(backend))
    }

    fn temp_state_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("webb-admin-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn identity() -> CallerIdentity {
        CallerIdentity {
            bus_name: String::from(":1.42"),
            uid: 1000,
            pid: Some(123),
            username: Some(String::from("cwebb")),
        }
    }

    fn identity_for(uid: u32, username: &str) -> CallerIdentity {
        CallerIdentity {
            bus_name: format!(":1.{uid}"),
            uid,
            pid: Some(123),
            username: Some(username.to_string()),
        }
    }

    fn persisted_operation(
        id: &str,
        token: &str,
        state: OperationState,
        now: u64,
    ) -> OperationRecord {
        OperationRecord {
            id: id.to_string(),
            request_token: token.to_string(),
            kind: OperationKind::Rebuild,
            target: String::new(),
            state,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
            caller_uid: Some(1000),
            actor: Some(String::from("cwebb")),
            authorized: Some(true),
            exit_code: None,
            error_code: None,
            error: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            outcome_recorded: false,
            outcome_success: None,
            outcome_uncertain: false,
            cancel_requested: false,
            subject_bus_name: String::new(),
        }
    }

    fn service(
        dir: &Path,
        authorizer: Arc<dyn Authorizer>,
        backend: Arc<MockBackend>,
    ) -> AdminService {
        let launcher = test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>);
        AdminService::with_options_and_launcher(
            backend,
            authorizer,
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: MAX_HISTORY,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher,
        )
    }

    async fn wait_terminal(service: &AdminService, id: &str) -> serde_json::Value {
        for _ in 0..200 {
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json(id).unwrap()).unwrap();

            if value["state"]
                .as_str()
                .map(|state| matches!(state, "succeeded" | "failed" | "cancelled" | "interrupted"))
                == Some(true)
            {
                return value;
            }

            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        panic!("operation did not reach a terminal state");
    }

    #[tokio::test]
    async fn accepted_operation_runs_to_success() {
        let dir = temp_state_dir("success");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend.clone(),
        );

        let snapshot = service
            .request_operation(identity(), "install", "hello", "token-1")
            .await
            .unwrap();
        let accepted: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = accepted["id"].as_str().unwrap().to_string();

        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["state"], "succeeded");
        assert_eq!(terminal["authorized"], true);
        assert_eq!(terminal["actor"], "cwebb");
        assert_eq!(terminal["callerUid"], 1000);
        assert_eq!(terminal["exitCode"], 0);
        assert_eq!(
            backend.calls(),
            vec![(OperationKind::Install, "hello".into())]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn denied_authorization_does_not_execute() {
        let dir = temp_state_dir("denied");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Denied])),
            backend.clone(),
        );
        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-denied")
            .await
            .unwrap();
        let id: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = id["id"].as_str().unwrap().to_string();

        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["state"], "failed");
        assert_eq!(terminal["errorCode"], "authorization_denied");
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cancelled_authorization_is_cancelled() {
        let dir = temp_state_dir("cancelled");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Cancelled])),
            backend.clone(),
        );
        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-cancel")
            .await
            .unwrap();
        let id: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = id["id"].as_str().unwrap().to_string();

        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["state"], "cancelled");
        assert_eq!(terminal["errorCode"], "authorization_cancelled");
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn missing_agent_and_unavailable_are_distinct() {
        let dir = temp_state_dir("missing-agent");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([
                AuthorizationOutcome::MissingAgent,
                AuthorizationOutcome::Unavailable(String::from("no polkit")),
            ])),
            backend,
        );

        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-missing")
            .await
            .unwrap();
        let id: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = id["id"].as_str().unwrap().to_string();
        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["errorCode"], "authorization_missing_agent");

        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-unavailable")
            .await
            .unwrap();
        let id: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = id["id"].as_str().unwrap().to_string();
        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["errorCode"], "authorization_unavailable");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_invalid_requests_and_tokens() {
        let dir = temp_state_dir("invalid");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(&dir, Arc::new(MockAuthorizer::new([])), backend);

        assert_eq!(
            service
                .request_operation(identity(), "shell", "", "token")
                .await
                .unwrap_err()
                .code,
            "unknown_operation"
        );
        assert_eq!(
            service
                .request_operation(identity(), "install", "bad;target", "token")
                .await
                .unwrap_err()
                .code,
            "invalid_target"
        );
        assert_eq!(
            service
                .request_operation(identity(), "install", "hello", "bad token")
                .await
                .unwrap_err()
                .code,
            "invalid_token"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    struct GateAuthorizer {
        gate: Arc<Semaphore>,
        outcome: AuthorizationOutcome,
    }

    impl Authorizer for GateAuthorizer {
        fn authorize<'a>(
            &'a self,
            _bus_name: &'a str,
            _action_id: &'a str,
            _cancellation_id: &'a str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AuthorizationOutcome> + Send + 'a>>
        {
            Box::pin(async move {
                self.gate.acquire().await.unwrap().forget();
                self.outcome.clone()
            })
        }

        fn cancel<'a>(
            &'a self,
            _cancellation_id: &'a str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
        {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn concurrent_requests_are_rejected_as_busy() {
        let dir = temp_state_dir("busy");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(GateAuthorizer {
                gate: Arc::clone(&gate),
                outcome: AuthorizationOutcome::Authorized,
            }),
            backend.clone(),
        );

        let first = service
            .request_operation(identity(), "install", "hello", "token-a")
            .await
            .unwrap();
        let second = service
            .request_operation(identity(), "install", "world", "token-b")
            .await
            .unwrap_err();
        assert_eq!(second.code, "busy");

        gate.add_permits(1);
        let first: serde_json::Value = serde_json::from_str(&first).unwrap();
        let id = first["id"].as_str().unwrap().to_string();
        wait_terminal(&service, &id).await;
        assert_eq!(backend.calls().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn external_shared_lock_causes_busy() {
        let dir = temp_state_dir("external-lock");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend,
        );

        let _held = try_acquire_lock(dir.join("lock").to_string_lossy().as_ref()).unwrap();
        let error = service
            .request_operation(identity(), "install", "hello", "token-lock")
            .await
            .unwrap_err();
        assert_eq!(error.code, "busy");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn duplicate_token_returns_existing_operation_without_rerun() {
        let dir = temp_state_dir("idempotent");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend.clone(),
        );

        let first = service
            .request_operation(identity(), "install", "hello", "same-token")
            .await
            .unwrap();
        let first: serde_json::Value = serde_json::from_str(&first).unwrap();
        let id = first["id"].as_str().unwrap().to_string();
        wait_terminal(&service, &id).await;

        let second = service
            .request_operation(identity(), "install", "hello", "same-token")
            .await
            .unwrap();
        let second: serde_json::Value = serde_json::from_str(&second).unwrap();
        assert_eq!(second["id"], first["id"]);
        assert_eq!(backend.calls().len(), 1);

        let mismatch_target = service
            .request_operation(identity(), "install", "world", "same-token")
            .await
            .unwrap_err();
        assert_eq!(mismatch_target.code, "token_conflict");

        let mismatch_kind = service
            .request_operation(identity(), "remove", "hello", "same-token")
            .await
            .unwrap_err();
        assert_eq!(mismatch_kind.code, "token_conflict");

        let mismatch_caller = service
            .request_operation(
                identity_for(1001, "other"),
                "install",
                "hello",
                "same-token",
            )
            .await
            .unwrap_err();
        assert_eq!(mismatch_caller.code, "token_conflict");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn queued_operation_cancelled_before_worker_starts_is_terminal() {
        let dir = temp_state_dir("cancel-queued");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend.clone(),
        );

        let snapshot = service
            .request_operation(identity(), "install", "hello", "token-queued")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();
        assert_eq!(snapshot["state"], "queued");

        let cancelled = service.cancel_operation(&id).await.unwrap();
        let cancelled: serde_json::Value = serde_json::from_str(&cancelled).unwrap();
        assert_eq!(cancelled["state"], "cancelled");

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let after: serde_json::Value =
            serde_json::from_str(&service.get_operation_json(&id).unwrap()).unwrap();
        assert_eq!(after["state"], "cancelled");
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cancelling_awaiting_operation_prevents_execution() {
        let dir = temp_state_dir("cancel-pending");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let authorizer = Arc::new(GateAuthorizer {
            gate: Arc::clone(&gate),
            outcome: AuthorizationOutcome::Authorized,
        });
        let service = service(&dir, authorizer, backend.clone());

        let snapshot = service
            .request_operation(identity(), "install", "hello", "token-cancel-pending")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        for _ in 0..100 {
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json(&id).unwrap()).unwrap();
            if value["state"] == "awaiting_authorization" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let cancelled = service.cancel_operation(&id).await.unwrap();
        let cancelled: serde_json::Value = serde_json::from_str(&cancelled).unwrap();
        assert_eq!(cancelled["state"], "cancelled");

        gate.add_permits(1);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn running_operation_cannot_be_cancelled() {
        let dir = temp_state_dir("cancel-running");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        struct SlowBackend {
            inner: Arc<MockBackend>,
            gate: Arc<Semaphore>,
        }
        impl PackageBackend for SlowBackend {
            fn name(&self) -> &str {
                self.inner.name()
            }
            fn capabilities(&self) -> DistributionCapabilities {
                self.inner.capabilities()
            }
            fn selected_packages(&self) -> BackendResult<Vec<String>> {
                self.inner.selected_packages()
            }
            fn search<'a>(&'a self, query: &'a str) -> BackendFuture<'a, String> {
                self.inner.search(query)
            }
            fn generations(&self) -> BackendFuture<'_, String> {
                self.inner.generations()
            }
            fn validate_operation(
                &self,
                kind: OperationKind,
                target: &str,
            ) -> Result<(), OperationError> {
                self.inner.validate_operation(kind, target)
            }
            fn execute_operation<'a>(
                &'a self,
                kind: OperationKind,
                target: &'a str,
                progress: Option<OutputCallback>,
            ) -> BackendFuture<'a, OperationExecution> {
                Box::pin(async move {
                    self.gate.acquire().await.unwrap().forget();
                    self.inner.execute_operation(kind, target, progress).await
                })
            }
            fn lock_path(&self) -> &str {
                self.inner.lock_path()
            }
        }
        let slow = Arc::new(SlowBackend {
            inner: Arc::clone(&backend),
            gate: Arc::clone(&gate),
        });
        let launcher = test_launcher(Arc::clone(&slow) as Arc<dyn PackageBackend>);
        let service = AdminService::with_options_and_launcher(
            slow,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: MAX_HISTORY,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher,
        );

        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-running")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        for _ in 0..100 {
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json(&id).unwrap()).unwrap();
            if value["state"] == "running" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let error = service.cancel_operation(&id).await.unwrap_err();
        assert_eq!(error.code, "operation_running");
        gate.add_permits(1);
        wait_terminal(&service, &id).await;

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn state_file_reconciles_running_without_evidence_as_uncertain() {
        let dir = temp_state_dir("restart");
        let now = now_millis();
        let op = persisted_operation("op-1", "token-1", OperationState::Running, now);
        fs::write(
            dir.join("operations.json"),
            serde_json::to_string(&PersistedAdminState {
                operations: vec![op],
            })
            .unwrap(),
        )
        .unwrap();

        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(&dir, Arc::new(MockAuthorizer::new([])), backend);
        let value: serde_json::Value =
            serde_json::from_str(&service.get_operation_json("op-1").unwrap()).unwrap();

        assert_eq!(value["state"], "interrupted");
        assert_eq!(value["errorCode"], "outcome_uncertain");
        assert!(value["finishedAt"].is_number());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn state_file_reconciles_recorded_success_and_failure() {
        let dir = temp_state_dir("restart-evidence");
        let now = now_millis();
        let mut success =
            persisted_operation("op-success", "token-success", OperationState::Running, now);
        success.outcome_recorded = true;
        success.outcome_success = Some(true);
        success.exit_code = Some(0);
        success.output = String::from("switched");
        let mut failure =
            persisted_operation("op-failure", "token-failure", OperationState::Running, now);
        failure.outcome_recorded = true;
        failure.outcome_success = Some(false);
        failure.exit_code = Some(1);
        failure.error_code = Some(String::from("rebuild_failed"));
        failure.error = Some(String::from("switch failed"));
        fs::write(
            dir.join("operations.json"),
            serde_json::to_string(&PersistedAdminState {
                operations: vec![success, failure],
            })
            .unwrap(),
        )
        .unwrap();

        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([])),
            Arc::clone(&backend),
        );
        let success: serde_json::Value =
            serde_json::from_str(&service.get_operation_json("op-success").unwrap()).unwrap();
        let failure: serde_json::Value =
            serde_json::from_str(&service.get_operation_json("op-failure").unwrap()).unwrap();

        assert_eq!(success["state"], "succeeded");
        assert_eq!(success["output"], "switched");
        assert_eq!(failure["state"], "failed");
        assert_eq!(failure["errorCode"], "rebuild_failed");
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn malformed_state_is_preserved_not_overwritten() {
        let dir = temp_state_dir("malformed");
        let path = dir.join("operations.json");
        fs::write(&path, "{not valid json").unwrap();

        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([])),
            Arc::clone(&backend),
        );
        assert_eq!(service.get_active_operation_json(), "null");

        let entries: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        let preserved: Vec<&PathBuf> = entries
            .iter()
            .filter(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().contains("corrupt"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(preserved.len(), 1);
        assert_eq!(fs::read_to_string(preserved[0]).unwrap(), "{not valid json");
        let fresh: PersistedAdminState =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(fresh.operations.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn persistence_failure_rejects_acceptance_without_spawning() {
        let dir = temp_state_dir("persist-fail");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend.clone(),
        );

        let state_path = dir.join("operations.json");
        let original = fs::read(&state_path).unwrap_or_default();
        // Replace the state path parent with a file by making the path a directory.
        let _ = fs::remove_file(&state_path);
        fs::create_dir(&state_path).unwrap();

        let error = service
            .request_operation(identity(), "install", "hello", "token-persist-fail")
            .await
            .unwrap_err();
        assert_eq!(error.code, "state_write_failed");
        assert!(backend.calls().is_empty());
        assert_eq!(service.get_active_operation_json(), "null");

        let _ = fs::remove_dir(&state_path);
        let _ = fs::write(&state_path, original);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn post_execution_persist_failure_is_uncertain_and_not_retried() {
        struct HoldBackend {
            lock_path: String,
            calls: Mutex<Vec<(OperationKind, String)>>,
            gate: Arc<Semaphore>,
        }

        impl PackageBackend for HoldBackend {
            fn name(&self) -> &str {
                "hold"
            }
            fn capabilities(&self) -> DistributionCapabilities {
                MockBackend::new(PathBuf::from(&self.lock_path)).capabilities()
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
            fn validate_operation(
                &self,
                kind: OperationKind,
                target: &str,
            ) -> Result<(), OperationError> {
                validate_kind_and_shape(kind.as_str(), target).map(|_| ())
            }
            fn execute_operation<'a>(
                &'a self,
                kind: OperationKind,
                target: &'a str,
                _progress: Option<OutputCallback>,
            ) -> BackendFuture<'a, OperationExecution> {
                Box::pin(async move {
                    self.calls.lock().unwrap().push((kind, target.to_string()));
                    self.gate.acquire().await.unwrap().forget();
                    Ok(OperationExecution::success(
                        String::from("done"),
                        false,
                        Some(0),
                    ))
                })
            }
            fn lock_path(&self) -> &str {
                &self.lock_path
            }
        }

        let dir = temp_state_dir("post-exec-fail");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(HoldBackend {
            lock_path: dir.join("lock").to_string_lossy().to_string(),
            calls: Mutex::new(Vec::new()),
            gate: Arc::clone(&gate),
        });
        let launcher = test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>);
        let service = AdminService::with_options_and_launcher(
            backend.clone(),
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: MAX_HISTORY,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher,
        );

        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-post-exec")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        for _ in 0..100 {
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json(&id).unwrap()).unwrap();
            if value["state"] == "running" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let state_path = dir.join("operations.json");
        let _ = fs::remove_file(&state_path);
        fs::create_dir(&state_path).unwrap();

        gate.add_permits(1);
        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["state"], "interrupted");
        assert_eq!(terminal["errorCode"], "outcome_uncertain");
        assert_eq!(backend.calls.lock().unwrap().len(), 1);

        let _ = fs::remove_dir(&state_path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_state_persists_remain_valid_json() {
        let dir = temp_state_dir("concurrent-persist");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new(
                (0..10).map(|_| AuthorizationOutcome::Authorized),
            )),
            backend.clone(),
        );

        let mut ids = Vec::new();
        for index in 0..10 {
            let snapshot = service
                .request_operation(identity(), "rebuild", "", &format!("token-c-{index}"))
                .await
                .unwrap();
            let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
            let id = snapshot["id"].as_str().unwrap().to_string();
            ids.push(id.clone());
            wait_terminal(&service, &id).await;
        }

        let contents = fs::read_to_string(dir.join("operations.json")).unwrap();
        let persisted: PersistedAdminState = serde_json::from_str(&contents).unwrap();
        assert_eq!(persisted.operations.len(), MAX_HISTORY.min(10));
        let unique: std::collections::HashSet<&str> = persisted
            .operations
            .iter()
            .map(|op| op.id.as_str())
            .collect();
        assert_eq!(unique.len(), persisted.operations.len());

        let recent: serde_json::Value =
            serde_json::from_str(&service.get_recent_operations_json(25)).unwrap();
        assert_eq!(recent.as_array().unwrap().len(), persisted.operations.len());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn operation_ids_are_unique_across_rapid_operations() {
        let dir = temp_state_dir("unique-ids");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new(
                (0..20).map(|_| AuthorizationOutcome::Authorized),
            )),
            backend.clone(),
        );
        let mut ids = std::collections::HashSet::new();
        for index in 0..20 {
            let snapshot = service
                .request_operation(identity(), "rebuild", "", &format!("token-u-{index}"))
                .await
                .unwrap();
            let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
            let id = snapshot["id"].as_str().unwrap().to_string();
            wait_terminal(&service, &id).await;
            assert!(ids.insert(id));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn caller_scoping_filters_reads_cancel_and_idempotency() {
        let dir = temp_state_dir("scoping");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(GateAuthorizer {
                gate: Arc::clone(&gate),
                outcome: AuthorizationOutcome::Authorized,
            }),
            backend.clone(),
        );

        let owner = identity_for(1000, "cwebb");
        let other = identity_for(1001, "other");
        let root = identity_for(0, "root");

        let snapshot = service
            .request_operation(owner.clone(), "install", "hello", "token-owner")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        for _ in 0..100 {
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json_for(&id, Some(&owner)).unwrap())
                    .unwrap();
            if value["state"] == "awaiting_authorization" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        assert_eq!(
            service
                .get_operation_json_for(&id, Some(&other))
                .unwrap_err()
                .code,
            "access_denied"
        );
        assert_eq!(service.get_active_operation_json_for(Some(&other)), "null");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &service.get_recent_operations_json_for(10, Some(&other))
            )
            .unwrap(),
            serde_json::json!([])
        );
        assert_eq!(
            service
                .cancel_operation_for(&id, Some(&other))
                .await
                .unwrap_err()
                .code,
            "access_denied"
        );

        assert!(service.get_operation_json_for(&id, Some(&owner)).is_ok());
        assert!(service.get_operation_json_for(&id, Some(&root)).is_ok());
        assert_ne!(service.get_active_operation_json_for(Some(&owner)), "null");
        assert!(
            service
                .get_recent_operations_json_for(10, Some(&owner))
                .contains(&id)
        );

        let cancelled = service
            .cancel_operation_for(&id, Some(&owner))
            .await
            .unwrap();
        let cancelled: serde_json::Value = serde_json::from_str(&cancelled).unwrap();
        assert_eq!(cancelled["state"], "cancelled");
        gate.add_permits(1);
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(backend.calls().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn progress_and_outcome_are_persisted_during_execution() {
        let dir = temp_state_dir("progress");
        let backend = Arc::new(ProgressBackend {
            lock_path: dir.join("lock").to_string_lossy().to_string(),
            calls: Mutex::new(Vec::new()),
        });
        let launcher = test_launcher(Arc::clone(&backend) as Arc<dyn PackageBackend>);
        let service = AdminService::with_options_and_launcher(
            backend,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: MAX_HISTORY,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher,
        );

        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-progress")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        tokio::time::sleep(std::time::Duration::from_millis(650)).await;
        let contents = fs::read_to_string(dir.join("operations.json")).unwrap();
        let persisted: PersistedAdminState = serde_json::from_str(&contents).unwrap();
        let running = persisted
            .operations
            .iter()
            .find(|operation| operation.id == id)
            .expect("operation persisted");
        assert_eq!(running.state, OperationState::Running);
        assert!(running.output.contains("progress-1"));

        let terminal = wait_terminal(&service, &id).await;
        assert_eq!(terminal["state"], "succeeded");

        let _ = fs::remove_dir_all(&dir);
    }

    struct ProgressBackend {
        lock_path: String,
        calls: Mutex<Vec<(OperationKind, String)>>,
    }

    impl PackageBackend for ProgressBackend {
        fn name(&self) -> &str {
            "progress"
        }
        fn capabilities(&self) -> DistributionCapabilities {
            MockBackend::new(PathBuf::from(&self.lock_path)).capabilities()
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
        fn validate_operation(
            &self,
            kind: OperationKind,
            target: &str,
        ) -> Result<(), OperationError> {
            validate_kind_and_shape(kind.as_str(), target).map(|_| ())
        }
        fn execute_operation<'a>(
            &'a self,
            kind: OperationKind,
            target: &'a str,
            progress: Option<OutputCallback>,
        ) -> BackendFuture<'a, OperationExecution> {
            Box::pin(async move {
                self.calls.lock().unwrap().push((kind, target.to_string()));
                if let Some(callback) = &progress {
                    callback("progress-1\n");
                }
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                Ok(OperationExecution::success(
                    String::from("progress-1\ndone\n"),
                    false,
                    Some(0),
                ))
            })
        }
        fn lock_path(&self) -> &str {
            &self.lock_path
        }
    }

    #[tokio::test]
    async fn history_is_bounded_and_output_is_bounded() {
        let dir = temp_state_dir("history");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        backend.set_result(OperationExecution::success(
            "x".repeat(MAX_OUTPUT_BYTES * 2),
            true,
            Some(0),
        ));
        let dyn_backend = Arc::clone(&backend) as Arc<dyn PackageBackend>;
        let launcher = test_launcher(Arc::clone(&dyn_backend));
        let service = AdminService::with_options_and_launcher(
            dyn_backend,
            Arc::new(MockAuthorizer::new(
                (0..5).map(|_| AuthorizationOutcome::Authorized),
            )),
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: 3,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher,
        );

        for index in 0..5 {
            let snapshot = service
                .request_operation(identity(), "rebuild", "", &format!("token-{index}"))
                .await
                .unwrap();
            let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
            let id = snapshot["id"].as_str().unwrap().to_string();
            let terminal = wait_terminal(&service, &id).await;
            assert!(terminal["output"].as_str().unwrap().len() <= MAX_OUTPUT_BYTES);
        }

        let recent: serde_json::Value =
            serde_json::from_str(&service.get_recent_operations_json(10)).unwrap();
        assert_eq!(recent.as_array().unwrap().len(), 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn failed_backend_operation_maps_error_and_exit_code() {
        let dir = temp_state_dir("backend-fail");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        backend.set_result(OperationExecution::failure(
            "nix_eval_failed",
            "bad configuration",
            String::from("error output"),
            false,
            Some(1),
        ));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend,
        );
        let snapshot = service
            .request_operation(identity(), "install", "hello", "token-fail")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();
        let terminal = wait_terminal(&service, &id).await;

        assert_eq!(terminal["state"], "failed");
        assert_eq!(terminal["errorCode"], "nix_eval_failed");
        assert_eq!(terminal["exitCode"], 1);
        assert_eq!(terminal["output"], "error output");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn uncertain_backend_outcome_is_not_reported_as_success_or_failure() {
        let dir = temp_state_dir("uncertain");
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        backend.set_result(OperationExecution::uncertain(
            "execution_timeout",
            "switch timed out; outcome unknown",
            String::from("partial"),
            false,
            false,
            None,
        ));
        let service = service(
            &dir,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            backend,
        );
        let snapshot = service
            .request_operation(identity(), "rebuild", "", "token-uncertain")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();
        let terminal = wait_terminal(&service, &id).await;

        assert_eq!(terminal["state"], "interrupted");
        assert_eq!(terminal["errorCode"], "execution_timeout");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn active_operation_query_returns_running_snapshot() {
        let dir = temp_state_dir("active");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(MockBackend::new(dir.join("lock")));
        let service = service(
            &dir,
            Arc::new(GateAuthorizer {
                gate: Arc::clone(&gate),
                outcome: AuthorizationOutcome::Authorized,
            }),
            backend,
        );

        assert_eq!(service.get_active_operation_json(), "null");
        let snapshot = service
            .request_operation(identity(), "install", "hello", "token-active")
            .await
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();

        for _ in 0..100 {
            let active: serde_json::Value =
                serde_json::from_str(&service.get_active_operation_json()).unwrap();
            if active["id"] == id && active["state"] == "awaiting_authorization" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let active: serde_json::Value =
            serde_json::from_str(&service.get_active_operation_json()).unwrap();
        assert_eq!(active["id"], id);

        gate.add_permits(1);
        wait_terminal(&service, &id).await;
        assert_eq!(service.get_active_operation_json(), "null");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lookup_username_returns_none_for_unknown_uid() {
        assert!(crate::authorization::lookup_username(u32::MAX).is_none());
    }

    #[test]
    fn request_counter_is_distinct_within_process() {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let first = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let second = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        assert_ne!(first, second);
    }
    struct ControlledBackend {
        lock_path: String,
        calls: Mutex<Vec<(OperationKind, String)>>,
        result: Mutex<OperationExecution>,
        gate: Arc<Semaphore>,
        panics_after_gate: AtomicBool,
        recover_calls: AtomicUsize,
    }

    impl ControlledBackend {
        fn new(dir: &Path, gate: Arc<Semaphore>) -> Self {
            Self {
                lock_path: dir.join("lock").to_string_lossy().to_string(),
                calls: Mutex::new(Vec::new()),
                result: Mutex::new(OperationExecution::success(
                    String::from("controlled-ok"),
                    false,
                    Some(0),
                )),
                gate,
                panics_after_gate: AtomicBool::new(false),
                recover_calls: AtomicUsize::new(0),
            }
        }

        fn set_result(&self, result: OperationExecution) {
            *self.result.lock().unwrap() = result;
        }

        fn set_panic_after_gate(&self, panic: bool) {
            self.panics_after_gate
                .store(panic, std::sync::atomic::Ordering::SeqCst);
        }

        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }

        fn recover_call_count(&self) -> usize {
            self.recover_calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl PackageBackend for ControlledBackend {
        fn name(&self) -> &str {
            "controlled"
        }

        fn capabilities(&self) -> DistributionCapabilities {
            MockBackend::new(PathBuf::from(&self.lock_path)).capabilities()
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

        fn recover(&self) -> BackendResult<()> {
            self.recover_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }

        fn validate_operation(
            &self,
            kind: OperationKind,
            target: &str,
        ) -> Result<(), OperationError> {
            validate_kind_and_shape(kind.as_str(), target).map(|_| ())
        }

        fn execute_operation<'a>(
            &'a self,
            kind: OperationKind,
            target: &'a str,
            _progress: Option<OutputCallback>,
        ) -> BackendFuture<'a, OperationExecution> {
            Box::pin(async move {
                self.calls.lock().unwrap().push((kind, target.to_string()));
                self.gate.acquire().await.unwrap().forget();
                if self
                    .panics_after_gate
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    panic!("simulated transaction worker crash");
                }
                Ok(self.result.lock().unwrap().clone())
            })
        }

        fn lock_path(&self) -> &str {
            &self.lock_path
        }
    }

    fn controlled_service(
        dir: &Path,
        backend: Arc<ControlledBackend>,
        launcher: Arc<ThreadLauncher>,
    ) -> AdminService {
        let dyn_backend = Arc::clone(&backend) as Arc<dyn PackageBackend>;
        AdminService::with_options_and_launcher(
            dyn_backend,
            Arc::new(MockAuthorizer::new([AuthorizationOutcome::Authorized])),
            Arc::new(crate::authorization::MockIdentityResolver::new(
                1000, "cwebb",
            )),
            AdminServiceOptions {
                state_path: Some(dir.join("operations.json")),
                max_history: MAX_HISTORY,
                action_id: ADMIN_ACTION_ID.to_string(),
            },
            launcher as Arc<dyn TransactionLauncher>,
        )
    }

    fn start_and_wait_worker_running(
        runtime: &tokio::runtime::Runtime,
        service: &AdminService,
        backend: &ControlledBackend,
        dir: &Path,
        token: &str,
    ) -> String {
        let snapshot = runtime
            .block_on(service.request_operation(identity(), "rebuild", "", token))
            .unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
        let id = snapshot["id"].as_str().unwrap().to_string();
        let journal_file = crate::transaction::journal_path(&dir.join("transactions"), &id);
        for _ in 0..600 {
            runtime.block_on(async {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            });
            let journal = crate::transaction::read_journal(&journal_file)
                .ok()
                .flatten();
            let worker_running = journal
                .map(|journal| {
                    journal.state == crate::transaction::TransactionJournalState::Running
                        && journal.worker_pid.is_some()
                })
                .unwrap_or(false);
            if worker_running && backend.call_count() >= 1 {
                return id;
            }
        }
        panic!("transaction worker did not reach running state");
    }

    fn wait_service_terminal(service: &AdminService, id: &str) -> serde_json::Value {
        for _ in 0..400 {
            service.maintenance();
            let value: serde_json::Value =
                serde_json::from_str(&service.get_operation_json(id).unwrap()).unwrap();
            if value["state"]
                .as_str()
                .map(|state| matches!(state, "succeeded" | "failed" | "cancelled" | "interrupted"))
                == Some(true)
            {
                return value;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("operation did not reach terminal state");
    }

    #[test]
    fn admin_termination_during_active_transaction_preserves_exclusivity_and_reconciles() {
        let dir = temp_state_dir("admin-termination-active");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
        let launcher = Arc::new(ThreadLauncher::new(
            Arc::clone(&backend) as Arc<dyn PackageBackend>
        ));
        let runtime1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service1 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let id =
            start_and_wait_worker_running(&runtime1, &service1, &backend, &dir, "terminate-token");
        runtime1.shutdown_timeout(std::time::Duration::from_millis(100));
        drop(service1);

        let runtime2 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service2 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let while_active: serde_json::Value =
            serde_json::from_str(&service2.get_operation_json(&id).unwrap()).unwrap();
        assert_eq!(while_active["state"], "running");
        let active_value: serde_json::Value =
            serde_json::from_str(&service2.get_active_operation_json()).unwrap();
        assert_eq!(active_value["id"], id);
        assert_eq!(active_value["state"], "running");

        let busy = runtime2
            .block_on(service2.request_operation(identity(), "install", "hello", "overlap-token"))
            .unwrap_err();
        assert_eq!(busy.code, "busy");
        assert_eq!(backend.call_count(), 1);

        gate.add_permits(1);
        launcher.join_all();
        let terminal = wait_service_terminal(&service2, &id);
        assert_eq!(terminal["state"], "succeeded");
        assert_eq!(terminal["output"], "controlled-ok");
        assert_eq!(backend.call_count(), 1);
        assert_eq!(service2.get_active_operation_json(), "null");
        assert!(!crate::transaction::journal_path(&dir.join("transactions"), &id).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_completion_before_admin_restart_reconciles_success() {
        let dir = temp_state_dir("worker-complete-before-restart");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
        let launcher = Arc::new(ThreadLauncher::new(
            Arc::clone(&backend) as Arc<dyn PackageBackend>
        ));
        let runtime1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service1 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let id = start_and_wait_worker_running(
            &runtime1,
            &service1,
            &backend,
            &dir,
            "before-restart-token",
        );
        runtime1.shutdown_timeout(std::time::Duration::from_millis(100));
        drop(service1);

        gate.add_permits(1);
        launcher.join_all();
        let journal = crate::transaction::read_journal(&crate::transaction::journal_path(
            &dir.join("transactions"),
            &id,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            journal.state,
            crate::transaction::TransactionJournalState::Completed
        );

        let service2 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let terminal: serde_json::Value =
            serde_json::from_str(&service2.get_operation_json(&id).unwrap()).unwrap();
        assert_eq!(terminal["state"], "succeeded");
        assert_eq!(terminal["output"], "controlled-ok");
        assert_eq!(backend.call_count(), 1);
        assert!(!crate::transaction::journal_path(&dir.join("transactions"), &id).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_completion_after_admin_restart_reconciles_success() {
        let dir = temp_state_dir("worker-complete-after-restart");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
        let launcher = Arc::new(ThreadLauncher::new(
            Arc::clone(&backend) as Arc<dyn PackageBackend>
        ));
        let runtime1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service1 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let id = start_and_wait_worker_running(
            &runtime1,
            &service1,
            &backend,
            &dir,
            "after-restart-token",
        );
        runtime1.shutdown_timeout(std::time::Duration::from_millis(100));
        drop(service1);

        let service2 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let active: serde_json::Value =
            serde_json::from_str(&service2.get_operation_json(&id).unwrap()).unwrap();
        assert_eq!(active["state"], "running");
        gate.add_permits(1);
        launcher.join_all();
        let terminal = wait_service_terminal(&service2, &id);
        assert_eq!(terminal["state"], "succeeded");
        assert_eq!(terminal["output"], "controlled-ok");
        assert_eq!(backend.call_count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn durable_failure_and_uncertain_outcomes_reconcile_after_restart() {
        let scenarios = [
            (
                "failure",
                OperationExecution::failure(
                    "backend_failed",
                    "controlled failure",
                    String::from("failed output"),
                    false,
                    Some(7),
                ),
                "failed",
                "backend_failed",
            ),
            (
                "uncertain",
                OperationExecution::uncertain(
                    "execution_timeout",
                    "controlled uncertain timeout",
                    String::from("partial output"),
                    false,
                    false,
                    None,
                ),
                "interrupted",
                "execution_timeout",
            ),
        ];
        for (name, result, expected_state, expected_code) in scenarios {
            let dir = temp_state_dir(&format!("durable-{name}"));
            let gate = Arc::new(Semaphore::new(0));
            let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
            backend.set_result(result);
            let launcher = Arc::new(ThreadLauncher::new(
                Arc::clone(&backend) as Arc<dyn PackageBackend>
            ));
            let runtime1 = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let service1 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
            let id = start_and_wait_worker_running(
                &runtime1,
                &service1,
                &backend,
                &dir,
                &format!("{name}-token"),
            );
            runtime1.shutdown_timeout(std::time::Duration::from_millis(100));
            drop(service1);

            let service2 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
            gate.add_permits(1);
            launcher.join_all();
            let terminal = wait_service_terminal(&service2, &id);
            assert_eq!(terminal["state"], expected_state, "scenario {name}");
            assert_eq!(terminal["errorCode"], expected_code, "scenario {name}");
            assert_eq!(
                terminal["outcomeUncertain"],
                expected_state == "interrupted",
                "scenario {name}"
            );
            assert_eq!(backend.call_count(), 1);
            assert!(!crate::transaction::journal_path(&dir.join("transactions"), &id).exists());
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn recovery_after_worker_termination_marks_uncertain_without_retry() {
        let dir = temp_state_dir("worker-terminated");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
        backend.set_panic_after_gate(true);
        let launcher = Arc::new(ThreadLauncher::new(
            Arc::clone(&backend) as Arc<dyn PackageBackend>
        ));
        let runtime1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service1 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let id = start_and_wait_worker_running(
            &runtime1,
            &service1,
            &backend,
            &dir,
            "worker-crash-token",
        );
        runtime1.shutdown_timeout(std::time::Duration::from_millis(100));
        drop(service1);

        gate.add_permits(1);
        launcher.join_all();
        let journal_path = crate::transaction::journal_path(&dir.join("transactions"), &id);
        let journal = crate::transaction::read_journal(&journal_path)
            .unwrap()
            .expect("journal should remain after worker crash");
        assert_eq!(
            journal.state,
            crate::transaction::TransactionJournalState::Running
        );
        assert!(journal.finished_at.is_none());

        let service2 = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        let terminal = wait_service_terminal(&service2, &id);
        assert_eq!(terminal["state"], "interrupted");
        assert_eq!(terminal["errorCode"], "outcome_uncertain");
        assert_eq!(terminal["outcomeUncertain"], true);
        assert_eq!(backend.call_count(), 1);
        assert!(!journal_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_recovery_does_not_block_on_transaction_lock() {
        let dir = temp_state_dir("startup-no-deadlock");
        let gate = Arc::new(Semaphore::new(0));
        let backend = Arc::new(ControlledBackend::new(&dir, Arc::clone(&gate)));
        let launcher = Arc::new(ThreadLauncher::new(
            Arc::clone(&backend) as Arc<dyn PackageBackend>
        ));
        let now = now_millis();
        let op = persisted_operation("op-locked", "locked-token", OperationState::Running, now);
        fs::write(
            dir.join("operations.json"),
            serde_json::to_string(&PersistedAdminState {
                operations: vec![op],
            })
            .unwrap(),
        )
        .unwrap();
        let transactions = dir.join("transactions");
        crate::transaction::ensure_transaction_dir(&transactions).unwrap();
        let journal = TransactionJournal {
            version: 1,
            operation_id: String::from("op-locked"),
            kind: OperationKind::Rebuild,
            target: String::new(),
            state: TransactionJournalState::Running,
            worker_pid: Some(4242),
            worker_unit: None,
            created_at: now,
            updated_at: now,
            started_at: Some(now),
            finished_at: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            outcome: None,
        };
        crate::transaction::write_journal(
            &crate::transaction::journal_path(&transactions, "op-locked"),
            &journal,
        )
        .unwrap();

        let held_lock =
            crate::transaction::try_acquire_transaction_lock(backend.lock_path()).unwrap();
        let started = std::time::Instant::now();
        let service = controlled_service(&dir, Arc::clone(&backend), Arc::clone(&launcher));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "service construction blocked on the transaction lock"
        );
        let value: serde_json::Value =
            serde_json::from_str(&service.get_operation_json("op-locked").unwrap()).unwrap();
        assert_eq!(value["state"], "running");

        let maintenance_started = std::time::Instant::now();
        service.maintenance();
        assert!(
            maintenance_started.elapsed() < std::time::Duration::from_secs(1),
            "maintenance blocked on the transaction lock"
        );
        assert_eq!(backend.recover_call_count(), 0);
        let value: serde_json::Value =
            serde_json::from_str(&service.get_operation_json("op-locked").unwrap()).unwrap();
        assert_eq!(value["state"], "running");

        drop(held_lock);
        service.maintenance();
        let terminal = wait_service_terminal(&service, "op-locked");
        assert_eq!(terminal["state"], "interrupted");
        assert_eq!(terminal["errorCode"], "outcome_uncertain");
        assert!(backend.recover_call_count() >= 1);
        assert_eq!(backend.call_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
