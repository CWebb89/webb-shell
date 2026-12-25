use crate::operations::{
    MAX_OUTPUT_BYTES, StreamingSanitizer, append_bounded_output, sanitize_text,
};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const MAX_QUERY_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const READER_JOIN_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandPlan {
    pub fn new(
        program: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }
}

pub type OutputCallback = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct OperationCommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub spawn_error: Option<String>,
    pub output: String,
    pub output_truncated: bool,
    pub output_incomplete: bool,
}

struct QueryOutput {
    used: StdMutex<usize>,
    limit: usize,
    overflow: AtomicBool,
}

fn spawn_query_reader<R>(
    mut reader: R,
    output: Arc<QueryOutput>,
) -> JoinHandle<Result<Vec<u8>, String>>
where
    R: AsyncReadExt + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut collected = Vec::new();
        let mut chunk = [0u8; 8192];

        loop {
            match reader.read(&mut chunk).await {
                Ok(0) => break,
                Ok(count) => {
                    let bytes = &chunk[..count];
                    let mut used = output.used.lock().unwrap();
                    if *used + bytes.len() > output.limit {
                        output.overflow.store(true, Ordering::SeqCst);
                    } else {
                        *used += bytes.len();
                        collected.extend_from_slice(bytes);
                    }
                    // Keep draining so the child cannot block on a full pipe.
                }
                Err(error) => return Err(error.to_string()),
            }
        }

        Ok(collected)
    })
}

async fn join_reader<T>(mut task: JoinHandle<Result<T, String>>) -> Result<Result<T, String>, ()> {
    match timeout(READER_JOIN_WAIT, &mut task).await {
        Ok(result) => result.map_err(|_| ()),
        Err(_) => {
            task.abort();
            let _ = timeout(Duration::from_millis(100), task).await;
            Err(())
        }
    }
}

async fn terminate_group_then_kill(
    child: &mut tokio::process::Child,
    pid: u32,
    grace: Duration,
) -> (Option<std::process::ExitStatus>, Option<String>) {
    signal_group(pid, libc::SIGTERM);

    match timeout(grace, child.wait()).await {
        Ok(Ok(status)) => (Some(status), None),
        Ok(Err(error)) => (None, Some(error.to_string())),
        Err(_) => {
            signal_group(pid, libc::SIGKILL);
            match timeout(Duration::from_secs(5), child.wait()).await {
                Ok(Ok(status)) => (Some(status), None),
                Ok(Err(error)) => (None, Some(error.to_string())),
                Err(_) => (
                    None,
                    Some(String::from("timed out waiting for child after SIGKILL")),
                ),
            }
        }
    }
}

pub async fn run_command(
    program: &str,
    arguments: &[&str],
    limit: Duration,
) -> Result<String, String> {
    let mut command = Command::new(program);

    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|error| format!("Failed to execute {program}: {error}"))?;
    let pid = child.id().unwrap_or(0);
    let query_output = Arc::new(QueryOutput {
        used: StdMutex::new(0),
        limit: MAX_QUERY_OUTPUT_BYTES,
        overflow: AtomicBool::new(false),
    });

    let stdout_task = child
        .stdout
        .take()
        .map(|reader| spawn_query_reader(reader, Arc::clone(&query_output)));
    let stderr_task = child
        .stderr
        .take()
        .map(|reader| spawn_query_reader(reader, Arc::clone(&query_output)));

    let status = match timeout(limit, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            abort_reader(stdout_task);
            abort_reader(stderr_task);
            return Err(format!("Failed to execute {program}: {error}"));
        }
        Err(_) => {
            let _ = terminate_group_then_kill(&mut child, pid, Duration::from_secs(2)).await;
            abort_reader(stdout_task);
            abort_reader(stderr_task);
            return Err(format!(
                "{program} timed out after {} seconds",
                limit.as_secs_f64()
            ));
        }
    };

    let stdout = match stdout_task {
        Some(task) => join_reader(task)
            .await
            .map_err(|_| String::from("output reader did not finish"))??,
        None => Vec::new(),
    };
    let stderr = match stderr_task {
        Some(task) => join_reader(task)
            .await
            .map_err(|_| String::from("output reader did not finish"))??,
        None => Vec::new(),
    };

    if query_output.overflow.load(Ordering::SeqCst) {
        return Err(format!("{program} output exceeded the configured limit"));
    }

    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);

        return Err(format!(
            "{program} exited with {}: {}",
            status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8(stdout).map_err(|error| error.to_string())?;

    Ok(stdout.trim().to_string())
}

fn abort_reader<T>(task: Option<JoinHandle<Result<T, String>>>) {
    if let Some(task) = task {
        task.abort();
    }
}

pub async fn run_operation_command(
    plan: &CommandPlan,
    limit: Duration,
    on_output: Option<OutputCallback>,
    terminate_grace: Duration,
) -> OperationCommandResult {
    run_operation_command_inner(
        plan,
        Some(limit),
        on_output,
        terminate_grace,
        MAX_OUTPUT_BYTES,
    )
    .await
}

pub async fn run_mutation_command(
    plan: &CommandPlan,
    on_output: Option<OutputCallback>,
    terminate_grace: Duration,
) -> OperationCommandResult {
    run_operation_command_inner(plan, None, on_output, terminate_grace, MAX_OUTPUT_BYTES).await
}

pub async fn run_query_plan(plan: &CommandPlan, limit: Duration) -> OperationCommandResult {
    run_operation_command_inner(
        plan,
        Some(limit),
        None,
        Duration::from_secs(5),
        MAX_QUERY_OUTPUT_BYTES,
    )
    .await
}

async fn run_operation_command_inner(
    plan: &CommandPlan,
    limit: Option<Duration>,
    on_output: Option<OutputCallback>,
    terminate_grace: Duration,
    output_limit: usize,
) -> OperationCommandResult {
    let mut command = Command::new(&plan.program);

    command
        .args(&plan.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    command.process_group(0);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return OperationCommandResult {
                success: false,
                exit_code: None,
                timed_out: false,
                spawn_error: Some(format!("Failed to execute {}: {error}", plan.program)),
                output: String::new(),
                output_truncated: false,
                output_incomplete: false,
            };
        }
    };

    let pid = child.id().unwrap_or(0);
    let output = Arc::new(Mutex::new(OperationOutput {
        text: String::new(),
        truncated: false,
    }));

    let stdout_task = child
        .stdout
        .take()
        .map(|reader| spawn_reader(reader, Arc::clone(&output), on_output.clone(), output_limit));
    let stderr_task = child
        .stderr
        .take()
        .map(|reader| spawn_reader(reader, Arc::clone(&output), on_output.clone(), output_limit));

    let mut timed_out = false;
    let mut wait_error: Option<String> = None;

    let status = match limit {
        Some(limit) => match timeout(limit, child.wait()).await {
            Ok(Ok(status)) => Some(status),
            Ok(Err(error)) => {
                wait_error = Some(format!("Failed to wait for {}: {error}", plan.program));
                None
            }
            Err(_) => {
                timed_out = true;
                let (status, error) =
                    terminate_group_then_kill(&mut child, pid, terminate_grace).await;
                if let Some(error) = error {
                    wait_error = Some(format!(
                        "Failed to wait for {} after timeout: {error}",
                        plan.program
                    ));
                }
                status
            }
        },
        None => match child.wait().await {
            Ok(status) => Some(status),
            Err(error) => {
                wait_error = Some(format!("Failed to wait for {}: {error}", plan.program));
                None
            }
        },
    };

    let mut output_incomplete = false;

    if let Some(task) = stdout_task
        && join_reader(task).await.is_err()
    {
        output_incomplete = true;
    }

    if let Some(task) = stderr_task
        && join_reader(task).await.is_err()
    {
        output_incomplete = true;
    }

    let state = output.lock().await;
    let mut output_text = state.text.clone();
    let output_truncated = state.truncated;
    drop(state);

    if output_truncated {
        if !output_text.is_empty() && !output_text.ends_with('\n') {
            output_text.push('\n');
        }
        output_text.push_str("[output truncated]");
    }

    if output_incomplete {
        output_text.push_str("\n[output incomplete: reader did not finish]\n");
    }

    let exit_code = status.as_ref().and_then(|s| s.code());
    let success = !timed_out && wait_error.is_none() && exit_code == Some(0);

    OperationCommandResult {
        success,
        exit_code,
        timed_out,
        spawn_error: wait_error,
        output: output_text,
        output_truncated,
        output_incomplete,
    }
}

struct OperationOutput {
    text: String,
    truncated: bool,
}

fn spawn_reader<R>(
    mut reader: R,
    output: Arc<Mutex<OperationOutput>>,
    on_output: Option<OutputCallback>,
    output_limit: usize,
) -> JoinHandle<Result<(), String>>
where
    R: AsyncReadExt + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut chunk = [0u8; 4096];
        let mut sanitizer = StreamingSanitizer::new();

        loop {
            match reader.read(&mut chunk).await {
                Ok(0) => break,
                Ok(count) => {
                    let clean = sanitizer.push(&chunk[..count]);
                    emit_output(&output, &on_output, &clean, output_limit).await;
                }
                Err(error) => return Err(error.to_string()),
            }
        }

        let tail = sanitizer.finish();
        emit_output(&output, &on_output, &tail, output_limit).await;

        Ok(())
    })
}

async fn emit_output(
    output: &Arc<Mutex<OperationOutput>>,
    on_output: &Option<OutputCallback>,
    chunk: &str,
    output_limit: usize,
) {
    if chunk.is_empty() {
        return;
    }

    {
        let mut state = output.lock().await;
        let OperationOutput { text, truncated } = &mut *state;
        append_bounded_output(text, truncated, chunk, output_limit);
    }

    if let Some(callback) = on_output {
        callback(chunk);
    }
}

fn signal_group(pid: u32, signal: i32) {
    if pid == 0 {
        return;
    }

    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}

pub async fn run_captured(plan: &CommandPlan, limit: Duration) -> OperationCommandResult {
    run_operation_command(plan, limit, None, Duration::from_secs(5)).await
}

pub fn sanitized_command_summary(plan: &CommandPlan) -> String {
    let mut summary = plan.program.clone();

    for arg in &plan.args {
        summary.push(' ');
        summary.push_str(&sanitize_text(arg));
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn command_returns_stdout() {
        let result = run_command("printf", &["hello"], Duration::from_secs(5))
            .await
            .unwrap();

        assert_eq!(result, "hello");
    }

    #[tokio::test]
    async fn command_handles_missing_executable() {
        let result = run_command(
            "/nonexistent/webb-test-command",
            &[],
            Duration::from_secs(5),
        )
        .await;

        assert!(result.is_err());

        assert!(result.unwrap_err().contains("Failed to execute"));
    }

    #[tokio::test]
    async fn command_handles_nonzero_exit() {
        let result = run_command("false", &[], Duration::from_secs(5)).await;

        assert!(result.is_err());

        assert!(result.unwrap_err().contains("exited with"));
    }

    #[tokio::test]
    async fn command_handles_timeout() {
        let result = run_command("sleep", &["5"], Duration::from_millis(100)).await;

        assert!(result.is_err());

        assert!(result.unwrap_err().contains("timed out"));
    }

    #[tokio::test]
    async fn command_enforces_output_limit_while_collecting() {
        let script = format!(
            "head -c {} /dev/zero | tr '\\0' a",
            MAX_QUERY_OUTPUT_BYTES + 1024
        );
        let result = run_command("sh", &["-c", &script], Duration::from_secs(10)).await;

        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .contains("exceeded the configured limit")
        );
    }

    #[tokio::test]
    async fn command_timeout_cleans_descendant_processes() {
        let script = "sleep 30 & wait";
        let result = run_command("sh", &["-c", script], Duration::from_millis(100)).await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("timed out"));
    }

    #[test]
    fn builds_structured_command_plan() {
        let plan = CommandPlan::new(
            "nixos-rebuild",
            ["switch", "--flake", "/etc/nixos#nixos-desktop"],
        );

        assert_eq!(plan.program, "nixos-rebuild");
        assert_eq!(
            plan.args,
            vec!["switch", "--flake", "/etc/nixos#nixos-desktop"]
        );
        assert_eq!(
            sanitized_command_summary(&plan),
            "nixos-rebuild switch --flake /etc/nixos#nixos-desktop"
        );
    }

    #[tokio::test]
    async fn operation_command_captures_output_and_exit() {
        let plan = CommandPlan::new("sh", ["-c", "printf out; printf err >&2; exit 3"]);
        let result =
            run_operation_command(&plan, Duration::from_secs(5), None, Duration::from_secs(1))
                .await;

        assert!(!result.success);
        assert_eq!(result.exit_code, Some(3));
        assert!(result.output.contains("out"));
        assert!(result.output.contains("err"));
        assert!(!result.timed_out);
        assert!(!result.output_incomplete);
    }

    #[tokio::test]
    async fn operation_command_bounds_output() {
        let script = format!("head -c {} /dev/zero | tr '\\0' a", MAX_OUTPUT_BYTES + 4096);
        let plan = CommandPlan::new("sh", ["-c", &script]);
        let result =
            run_operation_command(&plan, Duration::from_secs(5), None, Duration::from_secs(1))
                .await;

        assert!(result.success);
        assert!(result.output_truncated);
        assert!(result.output.len() <= MAX_OUTPUT_BYTES + 64);
        assert!(result.output.contains("[output truncated]"));
    }

    #[tokio::test]
    async fn operation_command_streams_split_utf8_and_ansi_to_callback() {
        // POSIX shell octal escapes produce the same UTF-8/ANSI bytes without
        // depending on Node.js being present in the Nix build sandbox.
        let script = "printf '\\033[31m'; sleep 0.02; printf 'h\\303'; sleep 0.02; printf '\\251llo\\033[0m\\n'";
        let plan = CommandPlan::new("sh", ["-c", script]);
        let collected = Arc::new(StdMutex::new(String::new()));
        let sink = Arc::clone(&collected);
        let callback: OutputCallback = Arc::new(move |chunk: &str| {
            sink.lock().unwrap().push_str(chunk);
        });
        let result = run_operation_command(
            &plan,
            Duration::from_secs(5),
            Some(callback),
            Duration::from_secs(1),
        )
        .await;

        assert!(result.success);
        let streamed = collected.lock().unwrap().clone();
        assert_eq!(streamed, "héllo\n");
        assert!(result.output.contains("héllo"));
    }

    #[tokio::test]
    async fn operation_command_reports_timeout() {
        let plan = CommandPlan::new("sleep", ["5"]);
        let result = run_operation_command(
            &plan,
            Duration::from_millis(100),
            None,
            Duration::from_millis(100),
        )
        .await;

        assert!(!result.success);
        assert!(result.timed_out);
    }

    #[tokio::test]
    async fn operation_command_reports_spawn_failure() {
        let plan = CommandPlan::new("/nonexistent/webb-operation", Vec::<String>::new());
        let result =
            run_operation_command(&plan, Duration::from_secs(1), None, Duration::from_secs(1))
                .await;

        assert!(!result.success);
        assert!(result.spawn_error.is_some());
    }

    #[tokio::test]
    async fn mutation_command_does_not_have_timeout_kill_semantics() {
        let plan = CommandPlan::new("sh", ["-c", "sleep 0.2; printf done"]);
        let result = run_mutation_command(&plan, None, Duration::from_secs(1)).await;

        assert!(result.success);
        assert_eq!(result.output, "done");
        assert!(!result.timed_out);
    }

    #[tokio::test]
    async fn operation_command_marks_incomplete_when_descendant_keeps_pipe_open() {
        let plan = CommandPlan::new("sh", ["-c", "(sleep 5) & printf started"]);
        let result =
            run_operation_command(&plan, Duration::from_secs(2), None, Duration::from_secs(1))
                .await;

        assert!(result.success);
        assert!(result.output_incomplete);
    }
}
