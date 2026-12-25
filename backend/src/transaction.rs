use crate::backend::{BackendResult, OperationExecution, PackageBackend};
use crate::operations::{
    MAX_PROGRESS_PERSIST_INTERVAL_MS, OperationKind, append_limited_output, now_millis,
    sanitize_text,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const JOURNAL_VERSION: u32 = 1;
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(50);
pub const WORKER_LOCK_WAIT: Duration = Duration::from_secs(10);
pub const WORKER_HANDOFF_WAIT: Duration = Duration::from_secs(10);

static NEXT_TX_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionJournalState {
    Launching,
    Running,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TransactionOutcome {
    pub success: bool,
    pub uncertain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub output_incomplete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl TransactionOutcome {
    pub fn from_execution(execution: &OperationExecution) -> Self {
        let mut output = String::new();
        let mut truncated = execution.output_truncated;
        append_limited_output(&mut output, &mut truncated, &execution.output);
        Self {
            success: execution.success,
            uncertain: execution.outcome_uncertain,
            exit_code: execution.exit_code,
            output,
            output_truncated: truncated,
            output_incomplete: execution.output_incomplete,
            error_code: execution.error_code.clone(),
            error: execution.error.clone(),
        }
    }

    pub fn failure(code: &str, message: impl Into<String>) -> Self {
        Self {
            success: false,
            uncertain: false,
            exit_code: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            error_code: Some(code.to_string()),
            error: Some(message.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TransactionJournal {
    pub version: u32,
    pub operation_id: String,
    pub kind: OperationKind,
    pub target: String,
    pub state: TransactionJournalState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_unit: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub output_incomplete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TransactionOutcome>,
}

impl TransactionJournal {
    pub fn launching(operation_id: &str, kind: OperationKind, target: &str, now: u64) -> Self {
        Self {
            version: JOURNAL_VERSION,
            operation_id: operation_id.to_string(),
            kind,
            target: target.to_string(),
            state: TransactionJournalState::Launching,
            worker_pid: None,
            worker_unit: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            outcome: None,
        }
    }
}

pub fn transaction_dir_for_state(state_path: &Path) -> Option<PathBuf> {
    state_path
        .parent()
        .map(|parent| parent.join("transactions"))
}

pub fn journal_path(dir: &Path, operation_id: &str) -> PathBuf {
    dir.join(format!("{operation_id}.json"))
}

pub fn ensure_transaction_dir(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "Transaction journal path is not a real directory: {}",
                    dir.display()
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .map_err(|error| error.to_string())?;
            if let Some(parent) = dir.parent() {
                fsync_directory(parent)?;
            }
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

pub fn write_journal(path: &Path, journal: &TransactionJournal) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("Transaction journal has no parent directory"))?;
    ensure_transaction_dir(parent)?;
    let payload = serde_json::to_string_pretty(journal).map_err(|error| error.to_string())?;
    atomic_write_file(path, payload.as_bytes())
}

pub fn read_journal(path: &Path) -> Result<Option<TransactionJournal>, String> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str::<TransactionJournal>(&contents)
            .map(Some)
            .map_err(|error| format!("Malformed transaction journal: {error}")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub fn remove_journal(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    if let Some(parent) = path.parent() {
        fsync_directory(parent)?;
    }
    Ok(())
}

fn fsync_directory(parent: &Path) -> Result<(), String> {
    let directory = File::open(parent).map_err(|error| error.to_string())?;
    directory.sync_all().map_err(|error| error.to_string())
}

fn atomic_write_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("Transaction journal has no parent directory"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| String::from("Transaction journal has no filename"))?;
    let mut attempt = 0u32;
    let (temp_path, mut file) = loop {
        let nonce = format!(
            "{}-{}-{}",
            now_millis(),
            std::process::id(),
            NEXT_TX_TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let temp_path = parent.join(format!(".{file_name}.tmp-{nonce}-{attempt}"));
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

pub struct TransactionLock {
    _file: File,
}

impl TransactionLock {
    fn from_fd(fd: RawFd) -> Self {
        Self {
            _file: unsafe { File::from_raw_fd(fd) },
        }
    }

    fn send_to(&self, stream: &UnixStream) -> Result<(), String> {
        send_fd(stream, self._file.as_raw_fd())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransactionLockError {
    Busy,
    Unavailable(String),
}

pub fn try_acquire_transaction_lock(path: &str) -> Result<TransactionLock, TransactionLockError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644)
        .open(path)
        .map_err(|error| {
            TransactionLockError::Unavailable(format!(
                "Unable to open shared package lock {path}: {error}"
            ))
        })?;
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        return Ok(TransactionLock { _file: file });
    }
    let error = std::io::Error::last_os_error();
    let code = error.raw_os_error();
    if code == Some(libc::EWOULDBLOCK) || code == Some(libc::EAGAIN) {
        return Err(TransactionLockError::Busy);
    }
    Err(TransactionLockError::Unavailable(format!(
        "Unable to acquire shared package lock {path}: {error}"
    )))
}

pub async fn acquire_transaction_lock_waiting(
    path: &str,
    wait: Duration,
) -> Result<TransactionLock, TransactionLockError> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match try_acquire_transaction_lock(path) {
            Ok(lock) => return Ok(lock),
            Err(TransactionLockError::Busy) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(LOCK_RETRY_INTERVAL).await;
            }
            Err(error) => return Err(error),
        }
    }
}

fn send_fd(stream: &UnixStream, fd: RawFd) -> Result<(), String> {
    let payload = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: payload.as_ptr() as *mut libc::c_void,
        iov_len: payload.len(),
    };
    let mut control = [0u8; 64];
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as libc::c_uint) as _;
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        if cmsg.is_null() {
            return Err(String::from(
                "Unable to allocate control message for transaction lock handoff",
            ));
        }
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as libc::c_uint) as _;
        std::ptr::copy_nonoverlapping(
            &fd as *const RawFd as *const u8,
            libc::CMSG_DATA(cmsg),
            std::mem::size_of::<RawFd>(),
        );
        let sent = libc::sendmsg(stream.as_raw_fd(), &msg, 0);
        if sent < 0 {
            return Err(format!(
                "Unable to send transaction lock descriptor: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn recv_fd(stream: &UnixStream) -> Result<RawFd, String> {
    let mut payload = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: payload.as_mut_ptr() as *mut libc::c_void,
        iov_len: payload.len(),
    };
    let mut control = [0u8; 64];
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = control.len() as _;
        let received = libc::recvmsg(stream.as_raw_fd(), &mut msg, 0);
        if received <= 0 {
            let detail = if received < 0 {
                std::io::Error::last_os_error().to_string()
            } else {
                String::from("connection closed")
            };
            return Err(format!(
                "Unable to receive transaction lock descriptor: {detail}"
            ));
        }
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        if cmsg.is_null() {
            return Err(String::from(
                "Transaction lock handoff message did not include a descriptor",
            ));
        }
        if (*cmsg).cmsg_level != libc::SOL_SOCKET || (*cmsg).cmsg_type != libc::SCM_RIGHTS {
            return Err(String::from(
                "Transaction lock handoff message had an unexpected descriptor type",
            ));
        }
        let mut fd: RawFd = -1;
        std::ptr::copy_nonoverlapping(
            libc::CMSG_DATA(cmsg),
            &mut fd as *mut RawFd as *mut u8,
            std::mem::size_of::<RawFd>(),
        );
        if fd < 0 {
            return Err(String::from(
                "Transaction lock handoff message contained an invalid descriptor",
            ));
        }
        Ok(fd)
    }
}

pub fn lock_handoff_path(journal_path: &Path) -> PathBuf {
    journal_path.with_extension("lock.sock")
}

fn short_socket_path(path: &Path) -> Result<(PathBuf, File), String> {
    let parent = path
        .parent()
        .ok_or_else(|| String::from("Lock handoff socket has no parent directory"))?;
    let name = path
        .file_name()
        .ok_or_else(|| String::from("Lock handoff socket has no filename"))?;
    let directory = File::open(parent).map_err(|error| error.to_string())?;
    let short = Path::new("/proc/self/fd")
        .join(directory.as_raw_fd().to_string())
        .join(name);
    Ok((short, directory))
}

pub struct LockHandoffListener {
    listener: UnixListener,
    path: PathBuf,
}

impl LockHandoffListener {
    pub fn bind(journal_path: &Path) -> Result<Self, String> {
        let path = lock_handoff_path(journal_path);
        let parent = path
            .parent()
            .ok_or_else(|| String::from("Lock handoff socket has no parent directory"))?;
        ensure_transaction_dir(parent)?;
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_socket() => {
                fs::remove_file(&path).map_err(|error| error.to_string())?;
            }
            Ok(_) => {
                return Err(format!(
                    "Transaction lock handoff path is not a socket: {}",
                    path.display()
                ));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let (bind_path, _directory) = short_socket_path(&path)?;
        let listener = UnixListener::bind(&bind_path).map_err(|error| error.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
        Ok(Self { listener, path })
    }

    pub async fn handoff(&self, lock: &TransactionLock, timeout: Duration) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut stream = loop {
            match self.listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(String::from(
                            "Timed out waiting for transaction worker to accept lock handoff",
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => {
                    return Err(format!(
                        "Unable to accept transaction worker lock handoff: {error}"
                    ));
                }
            }
        };
        stream
            .set_nonblocking(false)
            .map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| error.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| error.to_string())?;
        lock.send_to(&stream)?;
        let mut ack = [0u8; 1];
        stream.read_exact(&mut ack).map_err(|error| {
            format!("Transaction worker did not acknowledge lock handoff: {error}")
        })?;
        if ack[0] != b'A' {
            return Err(String::from(
                "Transaction worker sent an invalid lock handoff acknowledgement",
            ));
        }
        stream
            .write_all(b"G")
            .map_err(|error| format!("Unable to confirm lock handoff to worker: {error}"))?;
        Ok(())
    }
}

impl Drop for LockHandoffListener {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path)
            && metadata.file_type().is_socket()
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

async fn receive_lock_handoff(path: &Path, timeout: Duration) -> Result<TransactionLock, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let (connect_path, _directory) = short_socket_path(path)?;
    let mut stream = loop {
        match UnixStream::connect(&connect_path) {
            Ok(stream) => break stream,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::WouldBlock
                ) =>
            {
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!(
                        "Timed out connecting to transaction lock handoff socket: {error}"
                    ));
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => {
                return Err(format!(
                    "Unable to connect to transaction lock handoff socket: {error}"
                ));
            }
        }
    };
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| error.to_string())?;
    let fd = recv_fd(&stream)?;
    let lock = TransactionLock::from_fd(fd);
    stream
        .write_all(b"A")
        .map_err(|error| format!("Unable to acknowledge lock handoff: {error}"))?;
    let mut go = [0u8; 1];
    stream
        .read_exact(&mut go)
        .map_err(|error| format!("Lock handoff was not confirmed by administrator: {error}"))?;
    if go[0] != b'G' {
        return Err(String::from(
            "Administrator sent an invalid lock handoff confirmation",
        ));
    }
    Ok(lock)
}

#[derive(Debug, Clone)]
pub struct TransactionLaunchSpec {
    pub operation_id: String,
    pub journal_path: PathBuf,
}

pub type LauncherFuture<'a> = Pin<Box<dyn Future<Output = BackendResult<()>> + Send + 'a>>;

pub trait TransactionLauncher: Send + Sync {
    fn launch<'a>(&'a self, spec: &'a TransactionLaunchSpec) -> LauncherFuture<'a>;
}

pub struct SystemdTransactionLauncher;

impl SystemdTransactionLauncher {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SystemdTransactionLauncher {
    fn default() -> Self {
        Self::new()
    }
}

fn sanitize_unit_component(value: &str) -> String {
    let mut out: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("unknown");
    }
    if out.len() > 80 {
        out.truncate(80);
    }
    out
}

impl TransactionLauncher for SystemdTransactionLauncher {
    fn launch<'a>(&'a self, spec: &'a TransactionLaunchSpec) -> LauncherFuture<'a> {
        Box::pin(async move {
            let worker_program = std::env::current_exe().map_err(|error| {
                format!("Unable to resolve webb-admin executable for worker: {error}")
            })?;
            let unit = format!(
                "webb-transaction-{}",
                sanitize_unit_component(&spec.operation_id)
            );
            let mut command = tokio::process::Command::new("systemd-run");
            command
                .arg("--collect")
                .arg("--no-ask-password")
                .arg("--quiet")
                .arg(format!("--unit={unit}"))
                .arg("--description=Webb-shell package transaction worker");
            if let Ok(path) = std::env::var("PATH")
                && !path.is_empty()
            {
                command.arg(format!("--setenv=PATH={path}"));
            }
            for key in ["WEBB_NIXOS_CONFIG", "WEBB_NIXOS_HOST"] {
                if let Ok(value) = std::env::var(key) {
                    command.arg(format!("--setenv={key}={value}"));
                }
            }
            command
                .arg(&worker_program)
                .arg("--worker")
                .arg(&spec.journal_path);
            let output = tokio::time::timeout(Duration::from_secs(10), command.output())
                .await
                .map_err(|_| {
                    String::from("systemd-run timed out while starting transaction worker")
                })?
                .map_err(|error| format!("Failed to execute systemd-run: {error}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "Failed to start systemd transaction worker (status {}): {}",
                    output.status,
                    sanitize_text(stderr.trim())
                ));
            }
            Ok(())
        })
    }
}

struct WorkerProgress {
    journal: TransactionJournal,
    last_write: u64,
    journal_path: PathBuf,
}

pub async fn run_transaction_worker(
    backend: Arc<dyn PackageBackend>,
    journal_path: PathBuf,
) -> Result<(), String> {
    let initial = read_journal(&journal_path)?
        .ok_or_else(|| format!("Transaction journal missing: {}", journal_path.display()))?;
    if initial.version != JOURNAL_VERSION {
        return Err(format!(
            "Unsupported transaction journal version {}",
            initial.version
        ));
    }
    let operation_id = initial.operation_id.clone();

    let handoff_path = lock_handoff_path(&journal_path);
    let lock = if handoff_path.symlink_metadata().is_ok() {
        receive_lock_handoff(&handoff_path, WORKER_HANDOFF_WAIT).await?
    } else {
        match acquire_transaction_lock_waiting(backend.lock_path(), WORKER_LOCK_WAIT).await {
            Ok(lock) => lock,
            Err(TransactionLockError::Busy) => {
                if let Some(mut journal) = read_journal(&journal_path)?
                    && journal.state == TransactionJournalState::Launching
                {
                    let now = now_millis();
                    journal.state = TransactionJournalState::Completed;
                    journal.updated_at = now;
                    journal.finished_at = Some(now);
                    journal.outcome = Some(TransactionOutcome::failure(
                        "lock_unavailable",
                        "Transaction worker could not acquire the shared package lock",
                    ));
                    let _ = write_journal(&journal_path, &journal);
                }
                return Err(String::from(
                    "Transaction worker could not acquire the shared package lock",
                ));
            }
            Err(TransactionLockError::Unavailable(error)) => return Err(error),
        }
    };

    let mut journal = match read_journal(&journal_path)? {
        Some(journal)
            if journal.operation_id == operation_id
                && matches!(
                    journal.state,
                    TransactionJournalState::Launching | TransactionJournalState::Running
                ) =>
        {
            journal
        }
        Some(_) => {
            drop(lock);
            return Ok(());
        }
        None => {
            drop(lock);
            return Err(String::from(
                "Transaction journal disappeared before worker acquired the lock",
            ));
        }
    };

    if let Err(error) = backend.recover() {
        let now = now_millis();
        journal.state = TransactionJournalState::Completed;
        journal.updated_at = now;
        journal.finished_at = Some(now);
        journal.outcome = Some(TransactionOutcome::failure(
            "recovery_failed",
            format!("Backend recovery failed before execution: {error}"),
        ));
        let write_result = write_journal(&journal_path, &journal);
        drop(lock);
        write_result?;
        return Err(format!("Backend recovery failed before execution: {error}"));
    }

    let now = now_millis();
    journal.state = TransactionJournalState::Running;
    journal.worker_pid = Some(std::process::id());
    journal.started_at = Some(now);
    journal.updated_at = now;
    write_journal(&journal_path, &journal)?;

    let progress = Arc::new(Mutex::new(WorkerProgress {
        journal: journal.clone(),
        last_write: 0,
        journal_path: journal_path.clone(),
    }));
    let progress_callback_state = Arc::clone(&progress);
    let progress_callback: crate::process::OutputCallback = Arc::new(move |chunk: &str| {
        let Ok(mut state) = progress_callback_state.lock() else {
            return;
        };
        let TransactionJournal {
            output,
            output_truncated,
            ..
        } = &mut state.journal;
        append_limited_output(output, output_truncated, chunk);
        let now = now_millis();
        state.journal.updated_at = now;
        if now.saturating_sub(state.last_write) >= MAX_PROGRESS_PERSIST_INTERVAL_MS {
            state.last_write = now;
            if let Err(error) = write_journal(&state.journal_path, &state.journal) {
                eprintln!(
                    "[webb-admin] event=worker_progress_persist_failed id={} error={}",
                    state.journal.operation_id,
                    sanitize_text(&error)
                );
            }
        }
    });

    let kind = journal.kind;
    let target = journal.target.clone();
    let execution = match backend
        .execute_operation(kind, &target, Some(progress_callback))
        .await
    {
        Ok(execution) => execution,
        Err(error) => {
            OperationExecution::failure("backend_error", error, String::new(), false, None)
        }
    };

    let outcome = TransactionOutcome::from_execution(&execution);
    let finished = now_millis();
    let mut final_journal = {
        let state = progress
            .lock()
            .map_err(|_| String::from("transaction progress state poisoned"))?;
        state.journal.clone()
    };
    final_journal.state = TransactionJournalState::Completed;
    final_journal.updated_at = finished;
    final_journal.finished_at = Some(finished);
    final_journal.output = outcome.output.clone();
    final_journal.output_truncated = outcome.output_truncated;
    final_journal.output_incomplete = outcome.output_incomplete;
    final_journal.outcome = Some(outcome);
    let write_result = write_journal(&journal_path, &final_journal);
    eprintln!(
        "[debug-worker-pre-drop] id={} pid={}",
        final_journal.operation_id,
        std::process::id()
    );
    drop(lock);
    eprintln!(
        "[debug-worker-post-drop] id={} pid={}",
        final_journal.operation_id,
        std::process::id()
    );
    write_result?;
    Ok(())
}
