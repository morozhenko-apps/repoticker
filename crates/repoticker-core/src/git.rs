//! Local Git operations. An enrolled root is the only discovery boundary.
//! All execution uses argv (never a shell); errors are isolated per repository.

use crate::{classify_sync, RepositoryState, SyncDecision};
use std::{
    collections::BTreeSet,
    env, fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct GitError(pub String);

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GitError {}

pub const FETCH_CANCELLED: &str = "Git fetch cancelled";
pub const PUSH_OUTCOME_UNKNOWN: &str =
    "Git push timed out: remote outcome unknown; inspect the remote before retrying";
const LOCAL_GIT_TIMEOUT: Duration = Duration::from_secs(20);
const REMOTE_PROBE_TIMEOUT: Duration = Duration::from_secs(45);
const FETCH_GIT_TIMEOUT: Duration = Duration::from_secs(120);
const PUSH_GIT_TIMEOUT: Duration = Duration::from_secs(120);
const PROCESS_REAP_GRACE: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(15);

// GUI-owned console helpers must not allocate a visible console on Windows.
// This does not suppress Git stderr or exit status, which remain observable.
#[cfg(windows)]
fn configure_background_child(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn configure_background_child(_command: &mut Command) {}

#[cfg(windows)]
const GIT_DLL_INIT_FAILURE: &str =
    "Git for Windows failed to initialize (0xC0000142); verify 'git --version' in a terminal";

fn check_git_process_startup(output: &Output) -> Result<(), GitError> {
    #[cfg(windows)]
    if output.status.code() == Some(0xC000_0142_u32 as i32) {
        return Err(GitError(GIT_DLL_INIT_FAILURE.into()));
    }
    let _ = output;
    Ok(())
}

fn is_git_process_startup_failure(error: &GitError) -> bool {
    #[cfg(windows)]
    {
        error.0 == GIT_DLL_INIT_FAILURE
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

// Git documents these as repository-local environment variables (`git rev-parse
// --local-env-vars`). An explicit enrolled path, not the caller's repository
// context (for example a Git hook), must determine the checkout and metadata.
// Keep normal user/system Git configuration and authentication environment.
const REPOSITORY_LOCAL_GIT_ENV: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
];

fn git_command(repo: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    for key in REPOSITORY_LOCAL_GIT_ENV {
        command.env_remove(key);
    }
    configure_background_child(&mut command);
    command
}

#[derive(Default)]
struct FetchChildren {
    cancelled: bool,
    running: BTreeSet<u32>,
    // Only processes successfully targeted by this specific Cancel.
    // A batch-wide cancellation is not evidence that every Fetch failed.
    targeted: BTreeSet<u32>,
}

/// One explicit Fetch operation owns this cancellation authority.
/// It never targets other processes or a running Safe pull.
#[derive(Default)]
pub struct FetchCancellation {
    children: Mutex<FetchChildren>,
}

impl FetchCancellation {
    pub fn is_cancelled(&self) -> bool {
        self.children
            .lock()
            .map(|state| state.cancelled)
            .unwrap_or(true)
    }

    /// Cancel all owned Fetch groups. A termination failure can be retried
    /// while its PID is still registered; previously signalled PIDs are never
    /// targeted again, and new registrations stay blocked after the first call.
    pub fn cancel(&self) -> Result<bool, GitError> {
        self.cancel_with(terminate_fetch_group)
    }

    fn cancel_with(
        &self,
        mut terminate: impl FnMut(u32) -> Result<(), GitError>,
    ) -> Result<bool, GitError> {
        let mut state = self
            .children
            .lock()
            .map_err(|_| GitError("Fetch cancellation state unavailable".into()))?;
        let already_cancelled = state.cancelled;
        state.cancelled = true;
        let pending: Vec<u32> = state.running.difference(&state.targeted).copied().collect();
        if already_cancelled && pending.is_empty() {
            return Ok(false);
        }
        let mut first_error = None;
        for pid in pending {
            match terminate(pid) {
                Ok(()) => {
                    state.targeted.insert(pid);
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(true)
    }

    fn register(&self, pid: u32) -> Result<bool, GitError> {
        let mut state = self
            .children
            .lock()
            .map_err(|_| GitError("Fetch cancellation state unavailable".into()))?;
        if state.cancelled {
            return Ok(false);
        }
        state.running.insert(pid);
        Ok(true)
    }

    fn unregister(&self, pid: u32) -> Result<bool, GitError> {
        let mut state = self
            .children
            .lock()
            .map_err(|_| GitError("Fetch cancellation state unavailable".into()))?;
        state.running.remove(&pid);
        Ok(state.targeted.remove(&pid))
    }
}

#[cfg(unix)]
fn terminate_fetch_group(pid: u32) -> Result<(), GitError> {
    let group = i32::try_from(pid).map_err(|_| GitError("Invalid Git process ID".into()))?;
    // SAFETY: the process was started in its own group with this exact PID.
    // Negative PID targets the owned group, never RepoTicker's process group.
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    if unsafe { kill(-group, SIGKILL) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(GitError(format!("Cannot cancel Git fetch: {error}")));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn terminate_fetch_group(pid: u32) -> Result<(), GitError> {
    // taskkill /T terminates descendants of the exact owned PID. The
    // supervisor itself also has a deadline: never hang indefinitely
    // while trying to stop a hung SSH process.
    let mut terminator = Command::new("taskkill.exe");
    configure_background_child(&mut terminator);
    let mut child = terminator
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| GitError(format!("Cannot start Git process-tree termination: {err}")))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(GitError("Cannot stop owned Git process tree".into())),
            Ok(None) => {}
            Err(err) => return Err(GitError(format!("Cannot await taskkill: {err}"))),
        }
        if start.elapsed() >= PROCESS_REAP_GRACE {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GitError(
                "Owned Git process-tree termination exceeded deadline".into(),
            ));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

#[cfg(not(any(unix, windows)))]
fn terminate_fetch_group(_pid: u32) -> Result<(), GitError> {
    Err(GitError(
        "Fetch cancellation is unsupported on this platform".into(),
    ))
}

// Preserve a successfully completed Fetch and all concrete subprocess errors,
// including uncertain remote outcome/failed cleanup, if Cancel races with
// completion of this or another repository.
fn classify_fetch_completion(
    result: Result<Output, GitError>,
    targeted: bool,
) -> Result<Output, GitError> {
    match result {
        Ok(output) if targeted && fetch_was_interrupted(&output.status) => {
            Err(GitError(FETCH_CANCELLED.into()))
        }
        other => other,
    }
}

#[cfg(unix)]
fn fetch_was_interrupted(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal().is_some()
}

#[cfg(windows)]
fn fetch_was_interrupted(status: &std::process::ExitStatus) -> bool {
    // Windows taskkill termination usually appears as nonzero process exit.
    !status.success()
}

#[cfg(not(any(unix, windows)))]
fn fetch_was_interrupted(_status: &std::process::ExitStatus) -> bool {
    false
}

/// A cancelled/unregistered child must be both terminated and reaped.
/// An incomplete cleanup may leave a running helper or partially changed
/// remote-tracking refs; it must not be reported as harmless cancellation.
fn unregistered_fetch_cleanup_error(
    original: GitError,
    terminated: Result<(), GitError>,
    reaped: Result<Output, GitError>,
) -> GitError {
    if terminated.is_ok() && reaped.is_ok() {
        return original;
    }
    let mut details = Vec::new();
    if let Err(error) = terminated {
        details.push(format!("termination failed: {error}"));
    }
    if let Err(error) = reaped {
        details.push(format!("reap failed: {error}"));
    }
    GitError(format!(
        "{}; owned Fetch child cleanup incomplete ({}); outcome unknown",
        original.0,
        details.join("; ")
    ))
}

fn run_cancellable_command(
    command: &mut Command,
    cancel: &FetchCancellation,
    after_spawn: impl FnOnce(),
    after_register: impl FnOnce(),
) -> Result<Output, GitError> {
    run_cancellable_command_with_timeout(
        command,
        cancel,
        after_spawn,
        after_register,
        FETCH_GIT_TIMEOUT,
    )
}

fn run_cancellable_command_with_timeout(
    command: &mut Command,
    cancel: &FetchCancellation,
    after_spawn: impl FnOnce(),
    after_register: impl FnOnce(),
    timeout: Duration,
) -> Result<Output, GitError> {
    if cancel.is_cancelled() {
        return Err(GitError(FETCH_CANCELLED.into()));
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|err| GitError(format!("Failed to launch git: {err}")))?;
    let pid = child.id();
    after_spawn();
    match cancel.register(pid) {
        Ok(true) => {}
        Ok(false) => {
            let terminated = terminate_fetch_group(pid);
            let reaped = wait_owned_child(
                child,
                PROCESS_REAP_GRACE,
                "Cancelled Fetch child could not be reaped",
            );
            return Err(unregistered_fetch_cleanup_error(
                GitError(FETCH_CANCELLED.into()),
                terminated,
                reaped,
            ));
        }
        Err(error) => {
            let terminated = terminate_fetch_group(pid);
            let reaped = wait_owned_child(
                child,
                PROCESS_REAP_GRACE,
                "Failed Fetch registration cleanup timed out",
            );
            return Err(unregistered_fetch_cleanup_error(error, terminated, reaped));
        }
    }
    after_register();
    let result = wait_owned_child(
        child,
        timeout,
        "Git fetch timed out; remote-tracking refs may be partially updated",
    );
    let targeted = cancel.unregister(pid);
    match (result, targeted) {
        // Never hide a real Git timeout, failed process-tree cleanup or
        // unknown remote outcome behind the batch cancellation flag.
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(output), Ok(was_targeted)) => classify_fetch_completion(Ok(output), was_targeted),
    }
}

#[derive(Debug, Clone)]
pub struct RepoSnapshot {
    pub path: PathBuf,
    pub name: String,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub dirty: bool,
    pub ahead: u64,
    pub behind: u64,
    pub decision: SyncDecision,
    /// Validated GitHub origin identity; no credential or arbitrary URL.
    pub github_repo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationOutcome {
    Fetched,
    Updated(u64),
    Pushed(u64),
    AlreadyCurrent,
    Skipped(SyncDecision),
}

fn drain_git_pipe<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = reader.read_to_end(&mut bytes).map(|_| bytes);
        let _ = sender.send(result);
    });
    receiver
}

/// Receive one captured pipe. Git may have already exited while a helper
/// still holds the inherited descriptor. The parent-child watchdog cannot
/// catch that case, so terminate the same owned process group on timeout.
fn receive_owned_pipe(
    receiver: mpsc::Receiver<io::Result<Vec<u8>>>,
    pid: u32,
    timeout_message: &str,
    name: &str,
) -> Result<Vec<u8>, GitError> {
    match receiver.recv_timeout(PROCESS_REAP_GRACE) {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(err)) => Err(GitError(format!("Cannot read Git {name}: {err}"))),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(GitError(format!(
            "{timeout_message}; Git {name} drain disconnected; outcome unknown"
        ))),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let cleanup = terminate_fetch_group(pid);
            // Confirm closure of the inherited pipe when termination succeeds.
            // If a helper escaped its group, the second wait is still finite
            // and the result remains an explicit error, never success.
            let detail = match cleanup {
                Ok(()) => match receiver.recv_timeout(PROCESS_REAP_GRACE) {
                    Ok(Ok(_)) => "owned helper termination requested; pipe EOF observed".to_owned(),
                    Ok(Err(_)) => {
                        "owned helper termination requested; pipe drain failed".to_owned()
                    }
                    Err(_) => "owned helper cleanup could not be confirmed".to_owned(),
                },
                Err(err) => format!("owned helper termination failed: {err}"),
            };
            Err(GitError(format!(
                "{timeout_message}; Git {name} held open by a descendant; {detail}; outcome unknown"
            )))
        }
    }
}

// The caller retains ownership of the Child handle. Both pipes are drained
// concurrently to avoid Git blocking when output exceeds the pipe capacity.
fn wait_owned_child(
    mut child: Child,
    timeout: Duration,
    timeout_message: &str,
) -> Result<Output, GitError> {
    let pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| GitError("Git stdout pipe unavailable".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| GitError("Git stderr pipe unavailable".into()))?;
    let stdout_rx = drain_git_pipe(stdout);
    let stderr_rx = drain_git_pipe(stderr);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(err) => return Err(GitError(format!("Cannot wait for Git: {err}"))),
        }
        if started.elapsed() >= timeout {
            // Only this child was launched in its private Unix process
            // group or by its tracked exact Windows child PID.
            let termination = terminate_fetch_group(pid);
            let reap_start = Instant::now();
            let mut reaped = false;
            while reap_start.elapsed() < PROCESS_REAP_GRACE {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        reaped = true;
                        break;
                    }
                    Ok(None) => thread::sleep(POLL_INTERVAL),
                    Err(err) => {
                        return Err(GitError(format!(
                            "{timeout_message}; cannot reap owned child: {err}"
                        )));
                    }
                }
            }
            if let Err(err) = termination {
                return Err(GitError(format!(
                    "{timeout_message}; process-tree termination failed: {err}"
                )));
            }
            if !reaped {
                return Err(GitError(format!(
                    "{timeout_message}; owned child did not exit after termination"
                )));
            }
            return Err(GitError(timeout_message.into()));
        }
        thread::sleep(POLL_INTERVAL);
    };

    // Git has exited, but a helper can still hold an inherited pipe.
    // A post-exit timeout must also stop the owned group, not merely
    // return an error while leaving a long-lived helper behind.
    let stdout = receive_owned_pipe(stdout_rx, pid, timeout_message, "stdout")?;
    let stderr = receive_owned_pipe(stderr_rx, pid, timeout_message, "stderr")?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn run_bounded_command(
    command: &mut Command,
    timeout: Duration,
    timeout_message: &str,
) -> Result<Output, GitError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|err| GitError(format!("Failed to launch git: {err}")))?;
    wait_owned_child(child, timeout, timeout_message)
}

fn invoke(repo: &Path, args: &[&str]) -> Result<Output, GitError> {
    let mut command = git_command(repo, args);
    let output = match args.first().copied() {
        // Local worktree/index mutations are never force-killed.
        Some("merge") => command
            .stdin(Stdio::null())
            .output()
            .map_err(|err| GitError(format!("Failed to launch git: {err}"))),
        Some("push") => run_bounded_command(&mut command, PUSH_GIT_TIMEOUT, PUSH_OUTCOME_UNKNOWN),
        Some("ls-remote") => run_bounded_command(
            &mut command,
            REMOTE_PROBE_TIMEOUT,
            "Git remote probe timed out; no push attempted",
        ),
        Some("fetch") => run_bounded_command(
            &mut command,
            FETCH_GIT_TIMEOUT,
            "Git fetch timed out; remote-tracking refs may be partially updated",
        ),
        _ => run_bounded_command(
            &mut command,
            LOCAL_GIT_TIMEOUT,
            "Local Git command timed out",
        ),
    }?;
    check_git_process_startup(&output)?;
    Ok(output)
}
fn stderr(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    let text = text.trim();
    text.chars().take(500).collect()
}

fn required(repo: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = invoke(repo, args)?;
    if !output.status.success() {
        return Err(GitError(format!(
            "git {}: {}",
            args.join(" "),
            stderr(&output)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn optional(repo: &Path, args: &[&str]) -> Result<Option<String>, GitError> {
    let output = invoke(repo, args)?;
    if output.status.success() {
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    } else {
        Ok(None)
    }
}

fn looks_like_checkout(path: &Path, allow_worktree: bool) -> bool {
    let dotgit = path.join(".git");
    dotgit.is_dir() || (allow_worktree && dotgit.is_file())
}

fn verified_checkout(path: &Path) -> Result<bool, GitError> {
    let top = match optional(path, &["rev-parse", "--show-toplevel"])? {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => return Ok(false),
    };
    let canonical_top =
        fs::canonicalize(top).map_err(|err| GitError(format!("Cannot resolve git root: {err}")))?;
    let canonical_path = fs::canonicalize(path)
        .map_err(|err| GitError(format!("Cannot resolve repository: {err}")))?;
    Ok(canonical_top == canonical_path)
}

fn ignored_child(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    name.starts_with('.')
        || name.ends_with(".worktrees")
        || matches!(
            name,
            "node_modules" | "target" | "build" | "dist" | "snapshots"
        )
}

/// Search an explicitly enrolled root and its immediate children only.
/// Linked worktrees and submodules (.git files) are excluded from automatic
/// child discovery; a healthy linked worktree can be enrolled explicitly.
/// Normalize a bounded, exact set of immediate-child folder names.
pub fn validate_ignored_child_names(names: Vec<String>) -> Result<Vec<String>, GitError> {
    if names.len() > 100 {
        return Err(GitError("Too many ignored folder names (max 100)".into()));
    }
    let mut normalized = BTreeSet::new();
    for name in names {
        let name = name.trim();
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.len() > 255
            || name
                .chars()
                .any(|c| c == '/' || c == '\\' || c.is_control())
        {
            return Err(GitError(
                "Ignored folder names must be single directory names (max 255 bytes)".into(),
            ));
        }
        normalized.insert(name.to_owned());
    }
    Ok(normalized.into_iter().collect())
}

/// Discover an enrolled root and its direct children only.
/// Custom exclusions apply only to automatically discovered children.
pub fn discover_with_ignored(
    root: &Path,
    ignored_child_names: &[String],
) -> Result<Vec<PathBuf>, GitError> {
    let root = fs::canonicalize(root)
        .map_err(|err| GitError(format!("Invalid root {}: {err}", root.display())))?;
    if !root.is_dir() {
        return Err(GitError(format!(
            "Root is not a directory: {}",
            root.display()
        )));
    }
    if looks_like_checkout(&root, true) {
        return if verified_checkout(&root)? {
            Ok(vec![root])
        } else {
            Err(GitError("Explicit repository root is invalid".into()))
        };
    }

    let mut repositories = BTreeSet::new();
    let entries = fs::read_dir(&root)
        .map_err(|err| GitError(format!("Cannot enumerate {}: {err}", root.display())))?;
    for entry in entries {
        let entry = entry.map_err(|err| GitError(format!("Directory entry error: {err}")))?;
        let path = entry.path();
        // Do not follow directory symlinks or enter hidden/snapshot/worktree roots.
        if !entry
            .file_type()
            .map_err(|err| GitError(err.to_string()))?
            .is_dir()
            || ignored_child(&path)
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| ignored_child_names.iter().any(|ignored| name == ignored))
            || !looks_like_checkout(&path, false)
        {
            continue;
        }
        // Broken .git metadata is isolated; a failing Windows Git loader
        // is a global tool failure, not evidence that each repo is invalid.
        match verified_checkout(&path) {
            Ok(true) => {
                repositories
                    .insert(fs::canonicalize(&path).map_err(|err| GitError(err.to_string()))?);
            }
            Err(error) if is_git_process_startup_failure(&error) => return Err(error),
            _ => {}
        }
    }
    Ok(repositories.into_iter().collect())
}

/// Compatibility entrypoint: no configurable names are ignored.
pub fn discover(root: &Path) -> Result<Vec<PathBuf>, GitError> {
    discover_with_ignored(root, &[])
}

pub fn discover_all_with_ignored(
    roots: &[PathBuf],
    ignored_child_names: &[String],
) -> (Vec<PathBuf>, Vec<String>) {
    let mut repositories = BTreeSet::new();
    let mut errors = Vec::new();
    for root in roots {
        match discover_with_ignored(root, ignored_child_names) {
            Ok(paths) => repositories.extend(paths),
            Err(err) => errors.push(err.to_string()),
        }
    }
    (repositories.into_iter().collect(), errors)
}

/// Compatibility entrypoint with no user-configured exclusions.
pub fn discover_all(roots: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    discover_all_with_ignored(roots, &[])
}

/// Reject checkouts that are not currently discovered under enrolled roots.
pub fn resolve_enrolled_checkout_with_ignored(
    roots: &[PathBuf],
    requested: &str,
    ignored_child_names: &[String],
) -> Result<PathBuf, GitError> {
    let selected = normalize_root(requested)?;
    let (repositories, _) = discover_all_with_ignored(roots, ignored_child_names);
    if repositories.binary_search(&selected).is_ok() {
        Ok(selected)
    } else {
        Err(GitError(
            "Repository is not enrolled or no longer valid".into(),
        ))
    }
}

/// Compatibility resolver for callers without configured ignore names.
pub fn resolve_enrolled_checkout(roots: &[PathBuf], requested: &str) -> Result<PathBuf, GitError> {
    resolve_enrolled_checkout_with_ignored(roots, requested, &[])
}

pub fn normalize_root(path: &str) -> Result<PathBuf, GitError> {
    let input = path.trim();
    if input.is_empty() {
        return Err(GitError("Root path is empty".into()));
    }
    let expanded = if input == "~" || input.starts_with("~/") || input.starts_with("~\\") {
        let home = env::var_os("HOME")
            .or_else(|| env::var_os("USERPROFILE"))
            .ok_or_else(|| GitError("Cannot resolve home directory".into()))?;
        if input == "~" {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(&input[2..])
        }
    } else {
        PathBuf::from(input)
    };
    if !expanded.is_absolute() {
        return Err(GitError("Enter an absolute path or ~/...".into()));
    }
    let normalized = fs::canonicalize(&expanded)
        .map_err(|err| GitError(format!("Cannot open {}: {err}", expanded.display())))?;
    if !normalized.is_dir() {
        return Err(GitError("Root must be a directory".into()));
    }
    Ok(normalized)
}

/// Inspect independent enrolled checkouts with bounded concurrency.
/// Completion order may differ; return results in original discovery order.
pub fn inspect_all(repositories: Vec<PathBuf>) -> Vec<(PathBuf, Result<RepoSnapshot, GitError>)> {
    let tasks: Vec<_> = repositories.into_iter().enumerate().collect();
    let mut inspected = crate::bounded::bounded_map(
        tasks,
        4,
        |(index, path)| {
            let result = inspect(&path);
            (index, path, result)
        },
        |_, _, _| {},
        |_, _, _| {},
    );
    inspected.sort_by_key(|(index, _, _)| *index);
    inspected
        .into_iter()
        .map(|(_, path, result)| (path, result))
        .collect()
}

/// Returns authoritative local refs/status. Does NOT contact any remote.
pub fn inspect(repo: &Path) -> Result<RepoSnapshot, GitError> {
    if !verified_checkout(repo)? {
        return Err(GitError(format!(
            "Not a valid checkout: {}",
            repo.display()
        )));
    }
    let branch = optional(repo, &["symbolic-ref", "-q", "--short", "HEAD"])?;
    let dirty = !required(
        repo,
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
    )?
    .is_empty();
    let upstream = if branch.is_some() {
        optional(
            repo,
            &[
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{upstream}",
            ],
        )?
    } else {
        None
    };
    let (ahead, behind) = if upstream.is_some() {
        let raw = required(
            repo,
            &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
        )?;
        let mut tokens = raw.split_whitespace();
        let ahead = tokens.next().and_then(|v| v.parse::<u64>().ok());
        let behind = tokens.next().and_then(|v| v.parse::<u64>().ok());
        match (ahead, behind, tokens.next()) {
            (Some(ahead), Some(behind), None) => (ahead, behind),
            _ => return Err(GitError("Unexpected git ahead/behind format".into())),
        }
    } else {
        (0, 0)
    };
    // An absent branch is not eligible even if the remote is configured.
    let decision = classify_sync(RepositoryState {
        has_upstream: branch.is_some() && upstream.is_some(),
        worktree_clean: !dirty,
        git_operation_in_progress: git_operation_in_progress(repo)?,
        ahead,
        behind,
    });
    // Optional, bounded local Git config read. An unsupported or missing origin
    // cannot invalidate otherwise valid local repository status.
    let github_repo = optional(repo, &["remote", "get-url", "origin"])
        .ok()
        .flatten()
        .and_then(|remote| github_remote_to_browser_url(&remote))
        .and_then(|url| url.strip_prefix("https://github.com/").map(str::to_owned));
    let name = repo
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| repo.display().to_string());
    Ok(RepoSnapshot {
        path: repo.to_path_buf(),
        name,
        branch,
        upstream,
        dirty,
        ahead,
        behind,
        decision,
        github_repo,
    })
}

fn git_operation_in_progress(repo: &Path) -> Result<bool, GitError> {
    // Git resolves the per-worktree admin directory even for linked
    // worktrees. These markers are local to that directory.
    let git_dir = PathBuf::from(required(repo, &["rev-parse", "--absolute-git-dir"])?);
    if !git_dir.is_absolute() {
        return Err(GitError("Unexpected relative Git admin directory".into()));
    }
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
        "BISECT_LOG",
        "BISECT_HEAD",
    ] {
        // The entry itself is evidence, even when a symlink target is
        // missing. Only a definite absence can permit synchronization.
        match fs::symlink_metadata(git_dir.join(marker)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(GitError("Cannot inspect Git operation markers".into())),
        }
    }
    Ok(false)
}

/// Translate supported GitHub origin remotes into a canonical browser URL.
/// Never pass arbitrary remote URLs, query strings, credentials or local paths
/// to the external browser.
pub fn github_remote_to_browser_url(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let path = remote
        .strip_prefix("https://github.com/")
        .or_else(|| remote.strip_prefix("git@github.com:"))
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))?;
    let mut segments = path.split('/');
    let owner = segments.next()?;
    let raw_repo = segments.next()?;
    if segments.next().is_some() {
        return None;
    }
    let name = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
    let safe = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    };
    if !safe(owner) || !safe(name) {
        return None;
    }
    Some(format!("https://github.com/{owner}/{name}"))
}

/// Resolve origin only for an enrolled, verified Git checkout on user action.
/// No network access or background Git scan is performed here.
pub fn github_origin_url(repo: &Path) -> Result<String, GitError> {
    if !verified_checkout(repo)? {
        return Err(GitError("Repository is no longer valid".into()));
    }
    let remote = required(repo, &["remote", "get-url", "origin"])?;
    github_remote_to_browser_url(&remote)
        .ok_or_else(|| GitError("Origin is not a supported GitHub repository".into()))
}

/// No worktree files are modified. Fetch all configured remotes.
pub fn fetch(repo: &Path) -> Result<OperationOutcome, GitError> {
    if !verified_checkout(repo)? {
        return Err(GitError("Repository is no longer valid".into()));
    }
    required(repo, &["fetch", "--all", "--prune", "--quiet"])?;
    Ok(OperationOutcome::Fetched)
}

/// Fetch with explicit cooperative cancellation and owned child-process
/// termination. No forced Git worktree mutation is performed on cancellation.
/// The Git remote-tracking refs may have been partially updated.
pub fn fetch_with_cancel(
    repo: &Path,
    cancel: &FetchCancellation,
) -> Result<OperationOutcome, GitError> {
    if cancel.is_cancelled() {
        return Err(GitError(FETCH_CANCELLED.into()));
    }
    if !verified_checkout(repo)? {
        return Err(GitError("Repository is no longer valid".into()));
    }
    if cancel.is_cancelled() {
        return Err(GitError(FETCH_CANCELLED.into()));
    }
    let args = ["fetch", "--all", "--prune", "--quiet"];
    let mut command = git_command(repo, &args);
    let output = run_cancellable_command(&mut command, cancel, || {}, || {})?;
    check_git_process_startup(&output)?;
    if !output.status.success() {
        return Err(GitError(format!(
            "git {}: {}",
            args.join(" "),
            stderr(&output)
        )));
    }
    Ok(OperationOutcome::Fetched)
}

/// Resolve an immutable commit argument instead of passing a moving
/// upstream expression to the final Git mutation.
fn commit_oid(repo: &Path, revision: &str) -> Result<String, GitError> {
    let oid = required(repo, &["rev-parse", "--verify", revision])?;
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(GitError("Invalid Git commit object ID".into()));
    }
    Ok(oid)
}

/// Revalidate the currently checked-out branch as well as the pinned
/// source/target commits. An external client may switch branches between
/// earlier inspections; an immutable target OID alone would not prevent
/// merge from advancing that other branch.
fn pull_source_unchanged(
    repo: &Path,
    original: &RepoSnapshot,
    expected_head: &str,
    expected_upstream_tip: &str,
) -> Result<bool, GitError> {
    let current = inspect(repo)?;
    Ok(current.branch == original.branch
        && current.upstream == original.upstream
        && current.decision == original.decision
        && !current.dirty
        && commit_oid(repo, "HEAD^{commit}")? == expected_head
        && commit_oid(repo, "@{upstream}^{commit}")? == expected_upstream_tip)
}

/// A private seam for deterministic inter-process change tests. Checkpoints
/// do not modify Git state in production; they are invoked as no-op closures.
fn safe_pull_with_checkpoints(
    repo: &Path,
    after_first_check: impl FnOnce(),
    before_merge: impl FnOnce(),
) -> Result<OperationOutcome, GitError> {
    let state = inspect(repo)?;
    match state.decision {
        SyncDecision::FastForward { commits } => {
            let expected_head = commit_oid(repo, "HEAD^{commit}")?;
            let expected_upstream_tip = commit_oid(repo, "@{upstream}^{commit}")?;
            after_first_check();

            // Verify the selected checkout and both pinned ref tips even
            // when ahead/behind counts remain numerically identical.
            if !pull_source_unchanged(repo, &state, &expected_head, &expected_upstream_tip)? {
                return Err(GitError(
                    "Repository changed during sync; retry manually".into(),
                ));
            }

            before_merge();
            // Close the final controllable gap before Git's ff-only merge:
            // it would otherwise advance a different checked-out branch.
            if !pull_source_unchanged(repo, &state, &expected_head, &expected_upstream_tip)? {
                return Err(GitError(
                    "Repository changed during sync; retry manually".into(),
                ));
            }

            // Git resolves only this already-validated commit, not whatever
            // @{upstream} may point to after our final inspection.
            let mut args = vec!["merge", "--ff-only"];
            args.extend(["--no-overwrite-ignore", "--quiet", &expected_upstream_tip]);
            required(repo, &args)?;
            Ok(OperationOutcome::Updated(commits))
        }
        SyncDecision::UpToDate => Ok(OperationOutcome::AlreadyCurrent),
        other => Ok(OperationOutcome::Skipped(other)),
    }
}

/// Fixed source and target for one explicitly requested outbound operation.
struct SafePushPin {
    branch: String,
    remote: String,
    branch_ref: String,
    url: String,
    head: String,
    upstream_tip: String,
}

fn safe_push_source_unchanged(
    repo: &Path,
    original: &RepoSnapshot,
    pin: &SafePushPin,
) -> Result<bool, GitError> {
    let current = inspect(repo)?;
    Ok(current.decision == SyncDecision::LocalAhead
        && current.branch == original.branch
        && current.upstream == original.upstream
        && commit_oid(repo, "HEAD^{commit}")? == pin.head
        && commit_oid(repo, "@{upstream}^{commit}")? == pin.upstream_tip
        && required(
            repo,
            &["config", "--get", &format!("branch.{}.remote", pin.branch)],
        )? == pin.remote
        && required(
            repo,
            &["config", "--get", &format!("branch.{}.merge", pin.branch)],
        )? == pin.branch_ref
        && required(repo, &["remote", "get-url", "--all", &pin.remote])? == pin.url
        && required(repo, &["remote", "get-url", "--push", "--all", &pin.remote])? == pin.url)
}

/// Never accept a different or ambiguous remote ref as evidence.
fn parse_single_remote_branch(raw: &str, branch_ref: &str) -> Result<String, GitError> {
    let mut lines = raw.lines();
    let Some(line) = lines.next() else {
        return Err(GitError("Remote upstream branch is missing".into()));
    };
    if lines.next().is_some() {
        return Err(GitError("Ambiguous remote upstream branch response".into()));
    }
    let Some((oid, found_ref)) = line.split_once('\t') else {
        return Err(GitError("Malformed remote upstream response".into()));
    };
    if found_ref != branch_ref
        || !matches!(oid.len(), 40 | 64)
        || !oid.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(GitError("Invalid remote upstream branch identity".into()));
    }
    Ok(oid.to_owned())
}

/// Prove strict ancestry over actual commit objects, independently of
/// local replacement refs and legacy grafts. The override is local to this
/// read-only process; ordinary Git configuration and hooks remain intact.
fn verify_strict_push_ancestry(repo: &Path, upstream: &str, head: &str) -> Result<(), GitError> {
    if head == upstream {
        return Err(GitError("Safe push requires strictly ahead history".into()));
    }
    let mut command = git_command(
        repo,
        &[
            "--no-replace-objects",
            "merge-base",
            "--is-ancestor",
            upstream,
            head,
        ],
    );
    #[cfg(windows)]
    command.env("GIT_GRAFT_FILE", "NUL");
    #[cfg(not(windows))]
    command.env("GIT_GRAFT_FILE", "/dev/null");
    let output = run_bounded_command(
        &mut command,
        LOCAL_GIT_TIMEOUT,
        "Git ancestry check timed out",
    )?;
    check_git_process_startup(&output)?;
    if !output.status.success() {
        return Err(GitError(
            "Safe push requires verified fast-forward ancestry".into(),
        ));
    }
    Ok(())
}

/// Git can report an already-current destination before enforcing a stale
/// lease. That is a successful no-op, not evidence that this operation pushed.
fn safe_push_result(
    raw: &str,
    pin: &SafePushPin,
    ahead: u64,
) -> Result<OperationOutcome, GitError> {
    let expected = format!("{}:{}", pin.head, pin.branch_ref);
    let mut rows = raw.lines().filter(|line| line.contains('\t'));
    let row = rows
        .next()
        .ok_or_else(|| GitError("Safe push result is unavailable".into()))?;
    let mut fields = row.splitn(3, '\t');
    let flag = fields.next();
    if rows.next().is_some()
        || fields.next() != Some(expected.as_str())
        || fields.next().is_none_or(str::is_empty)
    {
        return Err(GitError("Safe push result is inconsistent".into()));
    }
    match flag {
        Some(" ") => Ok(OperationOutcome::Pushed(ahead)),
        Some("=") => Ok(OperationOutcome::AlreadyCurrent),
        _ => Err(GitError(
            "Safe push did not report a fast-forward or current branch".into(),
        )),
    }
}

/// Push only a strictly-ahead, clean, fully checked branch to its same-named
/// configured upstream. The exact lease constrains the old branch tip; the
/// independent immutable ancestry proof forbids any history replacement.
pub fn safe_push(repo: &Path) -> Result<OperationOutcome, GitError> {
    safe_push_with_checkpoint(repo, || {})
}

/// Test seam for an external Git client changing state during ls-remote.
/// Production does not inject any action at this checkpoint.
fn safe_push_with_checkpoint(
    repo: &Path,
    after_remote_probe: impl FnOnce(),
) -> Result<OperationOutcome, GitError> {
    let first = inspect(repo)?;
    if first.decision != SyncDecision::LocalAhead {
        return match first.decision {
            SyncDecision::UpToDate => Ok(OperationOutcome::AlreadyCurrent),
            other => Ok(OperationOutcome::Skipped(other)),
        };
    }
    let branch = first
        .branch
        .as_deref()
        .ok_or_else(|| GitError("No local branch".into()))?;
    // A Git branch is a ref component; allow slash hierarchy but never an
    // argument flag, missing/refspec separator or unsafe ref punctuation.
    if branch.starts_with('-')
        || branch.contains(':')
        || branch.contains('^')
        || branch.contains('~')
        || branch.contains('*')
        || branch.contains('?')
        || branch.contains('[')
        || branch.contains('\\')
        || branch.contains(' ')
        || branch.contains("..")
        || branch.contains("@{")
        || branch.ends_with(".lock")
    {
        return Err(GitError("Unsafe branch name for automatic push".into()));
    }
    let config_remote = required(
        repo,
        &["config", "--get", &format!("branch.{branch}.remote")],
    )?;
    if config_remote.is_empty()
        || config_remote == "."
        || !config_remote
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    {
        return Err(GitError("Ambiguous upstream remote for Safe sync".into()));
    }
    let merge_ref = required(
        repo,
        &["config", "--get", &format!("branch.{branch}.merge")],
    )?;
    let branch_ref = format!("refs/heads/{branch}");
    if merge_ref != branch_ref
        || first.upstream.as_deref() != Some(format!("{config_remote}/{branch}").as_str())
    {
        return Err(GitError(
            "Upstream is not the same-named remote branch".into(),
        ));
    }
    let fetch_urls = required(repo, &["remote", "get-url", "--all", &config_remote])?;
    let push_urls = required(
        repo,
        &["remote", "get-url", "--push", "--all", &config_remote],
    )?;
    if fetch_urls.is_empty() || fetch_urls.contains('\n') || fetch_urls != push_urls {
        return Err(GitError(
            "Safe sync requires one matching fetch/push remote URL".into(),
        ));
    }
    let pin = SafePushPin {
        branch: branch.to_owned(),
        remote: config_remote,
        branch_ref,
        url: fetch_urls,
        head: commit_oid(repo, "HEAD^{commit}")?,
        upstream_tip: commit_oid(repo, "@{upstream}^{commit}")?,
    };

    if !safe_push_source_unchanged(repo, &first, &pin)? {
        return Err(GitError("Repository changed during Safe sync".into()));
    }

    // The local inspection may use replacement/graft history. A lease is
    // safe only when the exact immutable object graph separately proves FF.
    verify_strict_push_ancestry(repo, &pin.upstream_tip, &pin.head)?;

    // Read the exact live ref without changing local remote-tracking refs.
    let live = required(
        repo,
        &[
            "ls-remote",
            "--exit-code",
            "--heads",
            &pin.remote,
            &pin.branch_ref,
        ],
    )?;
    let remote_tip = parse_single_remote_branch(&live, &pin.branch_ref)?;
    if remote_tip != pin.upstream_tip {
        return Err(GitError(
            "Remote upstream moved since Fetch; Safe sync did not push".into(),
        ));
    }

    // Another Git process may alter the active branch, upstream or push
    // routing during the network read. The injected callback is a no-op
    // in production and is used only for deterministic race tests.
    after_remote_probe();
    // Recheck local Git refs and remote routing after the network request.
    if !safe_push_source_unchanged(repo, &first, &pin)? {
        return Err(GitError("Repository changed during Safe sync".into()));
    }
    // The remote may still change before push's advertisement or before
    // receive-pack applies it. Constrain the exact destination and old OID;
    // the immutable ancestry proof above means this lease cannot authorize
    // a non-fast-forward. Do not retry or bypass ordinary Git hooks.
    let lease = format!("--force-with-lease={}:{}", pin.branch_ref, pin.upstream_tip);
    let refspec = format!("{}:{}", pin.head, pin.branch_ref);
    let result = required(
        repo,
        &[
            "push",
            "--porcelain",
            "--no-follow-tags",
            &lease,
            &pin.remote,
            &refspec,
        ],
    )?;
    safe_push_result(&result, &pin, first.ahead)
}

/// One user action chooses a safe direction from the current *fetched* refs.
/// It never combines a pull and a push for a divergent branch.
pub fn safe_sync(repo: &Path) -> Result<OperationOutcome, GitError> {
    match inspect(repo)?.decision {
        SyncDecision::FastForward { .. } => safe_pull(repo),
        SyncDecision::LocalAhead => safe_push(repo),
        SyncDecision::UpToDate => Ok(OperationOutcome::AlreadyCurrent),
        other => Ok(OperationOutcome::Skipped(other)),
    }
}

/// Fast-forward using local fetched upstream refs; no implicit network access.
/// Fetch first to refresh remote refs. Recheck eligibility and both ref tips
/// before branch mutation; never merge, rebase, stash or reset automatically.
pub fn safe_pull(repo: &Path) -> Result<OperationOutcome, GitError> {
    safe_pull_with_checkpoints(repo, || {}, || {})
}

#[cfg(all(test, windows))]
mod windows_git_process_tests {
    use super::{
        check_git_process_startup, configure_background_child, git_command,
        is_git_process_startup_failure, GIT_DLL_INIT_FAILURE,
    };
    use std::{
        os::windows::process::ExitStatusExt,
        process::{Command, ExitStatus, Output},
    };

    #[test]
    fn loader_failure_reports_ntstatus_without_leaking_command_or_repo_path() {
        let output = Output {
            status: ExitStatus::from_raw(0xC000_0142),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let error = check_git_process_startup(&output).expect_err("DLL initialization failed");
        assert_eq!(error.0, GIT_DLL_INIT_FAILURE);
        assert!(is_git_process_startup_failure(&error));
    }

    #[test]
    fn ordinary_failure_remains_a_regular_git_exit_status() {
        let output = Output {
            status: ExitStatus::from_raw(1),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        assert!(check_git_process_startup(&output).is_ok());
    }

    #[test]
    fn headless_git_command_executes_without_losing_output() {
        let root = std::env::current_dir().expect("test checkout");
        let output = git_command(&root, &["--version"])
            .output()
            .expect("Git for Windows is available on the Windows CI runner");
        assert!(output.status.success(), "Git startup must succeed on CI");
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("git version "));
    }

    #[test]
    fn headless_child_creation_preserves_exit_status() {
        let mut command = Command::new("cmd.exe");
        configure_background_child(&mut command);
        let output = command
            .args(["/C", "exit", "17"])
            .output()
            .expect("cmd child");
        assert_eq!(output.status.code(), Some(17));
    }
}

#[cfg(test)]
mod concurrent_git_tests {
    use super::{
        safe_pull_with_checkpoints, safe_push_result, safe_push_with_checkpoint,
        verify_strict_push_ancestry, OperationOutcome, SafePushPin,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Checkout {
        root: PathBuf,
        base: String,
        first_tip: String,
        alternate_tip: String,
    }

    impl Drop for Checkout {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git must be installed");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().into()
    }

    impl Checkout {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "repoticker-upstream-race-{}-{}-{:?}",
                std::process::id(),
                nanos,
                std::thread::current().id()
            ));
            fs::create_dir_all(&root).expect("fixture directory");
            git(&root, &["init", "-b", "dev"]);
            git(&root, &["config", "user.name", "RepoTicker tests"]);
            git(
                &root,
                &["config", "user.email", "repoticker@example.invalid"],
            );
            fs::write(root.join("base.txt"), "base\n").expect("base file");
            git(&root, &["add", "base.txt"]);
            git(&root, &["commit", "-m", "base"]);
            let base = git(&root, &["rev-parse", "HEAD"]);

            fs::write(root.join("first.txt"), "first\n").expect("first branch");
            git(&root, &["add", "first.txt"]);
            git(&root, &["commit", "-m", "first"]);
            let first_tip = git(&root, &["rev-parse", "HEAD"]);
            git(&root, &["reset", "--hard", &base]);

            fs::write(root.join("alternate.txt"), "alternate\n").expect("alternate branch");
            git(&root, &["add", "alternate.txt"]);
            git(&root, &["commit", "-m", "alternate"]);
            let alternate_tip = git(&root, &["rev-parse", "HEAD"]);
            git(&root, &["reset", "--hard", &base]);

            git(&root, &["remote", "add", "origin", "."]);
            git(&root, &["remote", "add", "other", "."]);
            git(
                &root,
                &["update-ref", "refs/remotes/origin/dev", &first_tip],
            );
            git(
                &root,
                &["update-ref", "refs/remotes/other/dev", &alternate_tip],
            );
            git(&root, &["branch", "--set-upstream-to", "origin/dev", "dev"]);

            Self {
                root,
                base,
                first_tip,
                alternate_tip,
            }
        }

        fn unchanged(&self) {
            assert_eq!(git(&self.root, &["rev-parse", "HEAD"]), self.base);
            assert!(!self.root.join("first.txt").exists());
            assert!(!self.root.join("alternate.txt").exists());
            assert!(git(&self.root, &["status", "--porcelain"]).is_empty());
        }
    }

    #[test]
    fn local_ci_identity_comes_only_from_a_supported_github_origin() {
        let checkout = Checkout::new();
        assert_eq!(super::inspect(&checkout.root).unwrap().github_repo, None);

        git(
            &checkout.root,
            &[
                "remote",
                "set-url",
                "origin",
                "git@github.com:Team/Repo.git",
            ],
        );
        assert_eq!(
            super::inspect(&checkout.root).unwrap().github_repo,
            Some("Team/Repo".to_owned())
        );

        git(
            &checkout.root,
            &[
                "remote",
                "set-url",
                "origin",
                "https://example.invalid/Team/Repo.git",
            ],
        );
        assert_eq!(super::inspect(&checkout.root).unwrap().github_repo, None);
        // Unsupported CI remotes must not invalidate the legitimate Git snapshot.
        checkout.unchanged();
    }

    #[test]
    fn moving_upstream_to_equally_distant_commit_aborts_without_changes() {
        let checkout = Checkout::new();
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {
                git(
                    &checkout.root,
                    &[
                        "update-ref",
                        "refs/remotes/origin/dev",
                        &checkout.alternate_tip,
                    ],
                );
            },
            || panic!("must not reach merge after changed upstream tip"),
        );
        assert!(result
            .expect_err("changed OID must fail")
            .0
            .contains("changed during sync"));
        checkout.unchanged();
    }

    #[test]
    fn repointing_upstream_to_equally_distant_ref_aborts_without_changes() {
        let checkout = Checkout::new();
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {
                git(
                    &checkout.root,
                    &["branch", "--set-upstream-to", "other/dev", "dev"],
                );
            },
            || panic!("must not merge a different upstream"),
        );
        assert!(result
            .expect_err("changed upstream name must fail")
            .0
            .contains("changed during sync"));
        checkout.unchanged();
    }

    #[test]
    fn moving_upstream_after_second_check_aborts_before_merge() {
        let checkout = Checkout::new();
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {},
            || {
                git(
                    &checkout.root,
                    &[
                        "update-ref",
                        "refs/remotes/origin/dev",
                        &checkout.alternate_tip,
                    ],
                );
            },
        );
        assert!(result
            .expect_err("upstream moved during final checkpoint")
            .0
            .contains("changed during sync"));
        checkout.unchanged();
    }

    #[test]
    fn switching_active_branch_after_second_check_cannot_advance_wrong_branch() {
        let checkout = Checkout::new();
        git(&checkout.root, &["branch", "other-branch"]);
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {},
            || {
                git(&checkout.root, &["switch", "other-branch"]);
            },
        );
        assert!(result
            .expect_err("external checkout switch must abort Safe pull")
            .0
            .contains("changed during sync"));
        assert_eq!(
            git(&checkout.root, &["branch", "--show-current"]),
            "other-branch"
        );
        assert_eq!(git(&checkout.root, &["rev-parse", "dev"]), checkout.base);
        assert_eq!(
            git(&checkout.root, &["rev-parse", "other-branch"]),
            checkout.base
        );
        checkout.unchanged();
    }

    #[test]
    fn external_commit_after_second_check_is_not_overwritten_or_merged() {
        let checkout = Checkout::new();
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {},
            || {
                git(
                    &checkout.root,
                    &["commit", "--allow-empty", "-m", "external commit"],
                );
            },
        );
        assert!(result
            .expect_err("HEAD changed at last checkpoint")
            .0
            .contains("changed during sync"));
        assert_ne!(git(&checkout.root, &["rev-parse", "HEAD"]), checkout.base);
        assert!(!checkout.root.join("first.txt").exists());
        assert!(!checkout.root.join("alternate.txt").exists());
        assert!(git(&checkout.root, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn remapping_selected_upstream_after_second_check_aborts() {
        let checkout = Checkout::new();
        let result = safe_pull_with_checkpoints(
            &checkout.root,
            || {},
            || {
                git(
                    &checkout.root,
                    &["branch", "--set-upstream-to", "other/dev", "dev"],
                );
            },
        );
        assert!(result
            .expect_err("upstream configuration changed at last checkpoint")
            .0
            .contains("changed during sync"));
        checkout.unchanged();
    }

    fn ahead_with_bare_remote() -> (Checkout, PathBuf, String) {
        let checkout = Checkout::new();
        // Keep the disposable bare repository within .git so it is
        // cleaned with the fixture and does not dirty the worktree.
        let remote = checkout.root.join(".git").join("remote.git");
        let remote_path = remote.to_str().expect("UTF-8 fixture").to_owned();
        git(&checkout.root, &["init", "--bare", &remote_path]);
        let refspec = format!("{}:refs/heads/dev", checkout.first_tip);
        git(&checkout.root, &["push", &remote_path, &refspec]);
        git(
            &checkout.root,
            &["remote", "set-url", "origin", &remote_path],
        );
        git(&checkout.root, &["merge", "--ff-only", &checkout.first_tip]);
        git(
            &checkout.root,
            &["commit", "--allow-empty", "-m", "local strictly ahead"],
        );
        let head = git(&checkout.root, &["rev-parse", "HEAD"]);
        (checkout, remote, head)
    }

    fn import_fixture_commit(checkout: &Checkout, remote: &Path, oid: &str) {
        git(remote, &["fetch", checkout.root.to_str().unwrap(), oid]);
    }

    #[test]
    fn safe_push_remote_deleted_after_probe_does_not_recreate_it() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&remote, &["update-ref", "-d", "refs/heads/dev"]);
        });
        assert!(result.is_err());
        let output = Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(["show-ref", "--verify", "--quiet", "refs/heads/dev"])
            .status()
            .unwrap();
        assert!(!output.success());
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
        assert!(git(&checkout.root, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn safe_push_remote_rewound_after_probe_does_not_advance_it() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&remote, &["update-ref", "refs/heads/dev", &checkout.base]);
        });
        assert!(result.is_err());
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.base
        );
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
        assert!(git(&checkout.root, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn safe_push_remote_advanced_to_intermediate_ancestor_after_probe_does_not_push() {
        let (checkout, remote, intermediate) = ahead_with_bare_remote();
        git(
            &checkout.root,
            &["commit", "--allow-empty", "-m", "second ahead"],
        );
        let ahead_head = git(&checkout.root, &["rev-parse", "HEAD"]);
        import_fixture_commit(&checkout, &remote, &intermediate);
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&remote, &["update-ref", "refs/heads/dev", &intermediate]);
        });
        assert!(result.is_err());
        assert_eq!(git(&remote, &["rev-parse", "refs/heads/dev"]), intermediate);
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
    }

    #[test]
    fn safe_push_remote_diverged_after_probe_does_not_rewrite_it() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        import_fixture_commit(&checkout, &remote, &checkout.alternate_tip);
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(
                &remote,
                &["update-ref", "refs/heads/dev", &checkout.alternate_tip],
            );
        });
        assert!(result.is_err());
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.alternate_tip
        );
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
    }

    #[test]
    fn safe_push_remote_already_at_head_after_probe_reports_current_without_claiming_push() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        import_fixture_commit(&checkout, &remote, &ahead_head);
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&remote, &["update-ref", "refs/heads/dev", &ahead_head]);
        });
        assert_eq!(result.unwrap(), OperationOutcome::AlreadyCurrent);
        assert_eq!(git(&remote, &["rev-parse", "refs/heads/dev"]), ahead_head);
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
    }

    #[test]
    fn safe_push_immutable_ancestry_rejects_replaced_and_grafted_history() {
        let checkout = Checkout::new();
        assert!(
            verify_strict_push_ancestry(&checkout.root, &checkout.base, &checkout.first_tip)
                .is_ok()
        );
        assert!(verify_strict_push_ancestry(
            &checkout.root,
            &checkout.first_tip,
            &checkout.first_tip
        )
        .is_err());
        assert!(verify_strict_push_ancestry(
            &checkout.root,
            &checkout.first_tip,
            &checkout.alternate_tip
        )
        .is_err());
        git(
            &checkout.root,
            &[
                "replace",
                "--graft",
                &checkout.alternate_tip,
                &checkout.first_tip,
            ],
        );
        git(
            &checkout.root,
            &[
                "merge-base",
                "--is-ancestor",
                &checkout.first_tip,
                &checkout.alternate_tip,
            ],
        );
        assert!(verify_strict_push_ancestry(
            &checkout.root,
            &checkout.first_tip,
            &checkout.alternate_tip
        )
        .is_err());
        git(&checkout.root, &["replace", "-d", &checkout.alternate_tip]);
        fs::write(
            checkout.root.join(".git/info/grafts"),
            format!("{} {}\n", checkout.alternate_tip, checkout.first_tip),
        )
        .unwrap();
        git(
            &checkout.root,
            &[
                "merge-base",
                "--is-ancestor",
                &checkout.first_tip,
                &checkout.alternate_tip,
            ],
        );
        assert!(verify_strict_push_ancestry(
            &checkout.root,
            &checkout.first_tip,
            &checkout.alternate_tip
        )
        .is_err());
    }

    #[test]
    fn safe_push_refuses_actual_non_fast_forward_even_when_local_history_fakes_ahead() {
        let checkout = Checkout::new();
        let remote = checkout.root.join(".git/remote.git");
        let remote_path = remote.to_str().unwrap();
        git(&checkout.root, &["init", "--bare", remote_path]);
        git(
            &checkout.root,
            &[
                "push",
                remote_path,
                &format!("{}:refs/heads/dev", checkout.first_tip),
            ],
        );
        git(
            &checkout.root,
            &["remote", "set-url", "origin", remote_path],
        );
        git(
            &checkout.root,
            &["reset", "--hard", &checkout.alternate_tip],
        );
        git(
            &checkout.root,
            &[
                "replace",
                "--graft",
                &checkout.alternate_tip,
                &checkout.first_tip,
            ],
        );
        assert_eq!(
            super::inspect(&checkout.root).unwrap().decision,
            super::SyncDecision::LocalAhead
        );
        let result = safe_push_with_checkpoint(&checkout.root, || {
            panic!("must reject before remote probe callback")
        });
        assert!(result
            .expect_err("actual non-fast-forward must be refused")
            .0
            .contains("verified fast-forward ancestry"));
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.first_tip
        );
        assert_eq!(
            git(&checkout.root, &["rev-parse", "HEAD"]),
            checkout.alternate_tip
        );
    }

    #[test]
    fn safe_push_result_rejects_unexpected_or_ambiguous_proof() {
        let pin = SafePushPin {
            branch: "dev".into(),
            remote: "origin".into(),
            branch_ref: "refs/heads/dev".into(),
            url: "synthetic".into(),
            head: "a".repeat(40),
            upstream_tip: "b".repeat(40),
        };
        let refspec = format!("{}:{}", pin.head, pin.branch_ref);
        assert_eq!(
            safe_push_result(
                &format!("To synthetic\n \t{refspec}\told..new\nDone"),
                &pin,
                2
            )
            .unwrap(),
            OperationOutcome::Pushed(2)
        );
        assert_eq!(
            safe_push_result(
                &format!("To synthetic\n=\t{refspec}\t[up to date]\nDone"),
                &pin,
                2
            )
            .unwrap(),
            OperationOutcome::AlreadyCurrent
        );
        for malformed in [
            "To synthetic\nDone".into(),
            format!(" \t{refspec}"),
            format!(" \t{refspec}\t"),
            format!(" \t{refspec}\told..new\n=\t{refspec}\t[up to date]"),
            format!(" \t{}:refs/heads/other\told..new", pin.head),
            format!(" \t{}:refs/heads/dev\told..new", pin.upstream_tip),
            format!("+\t{refspec}\tforced"),
            format!("*\t{refspec}\tnew branch"),
            format!("!\t{refspec}\trejected"),
            format!("-\t{refspec}\tdeleted"),
        ] {
            assert!(safe_push_result(&malformed, &pin, 2).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn safe_push_preserves_pre_push_hook_rejection_and_success() {
        use std::os::unix::fs::PermissionsExt;
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let hook = checkout.root.join(".git/hooks/pre-push");
        let marker = checkout.root.join(".git/hook-called");
        fs::write(
            &hook,
            "#!/bin/sh\nprintf 'called\\n' >> .git/hook-called\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(safe_push_with_checkpoint(&checkout.root, || {}).is_err());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "called\n");
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.first_tip
        );
        fs::write(
            &hook,
            "#!/bin/sh\nprintf 'called\\n' >> .git/hook-called\nexit 0\n",
        )
        .unwrap();
        assert_eq!(
            safe_push_with_checkpoint(&checkout.root, || {}).unwrap(),
            OperationOutcome::Pushed(1)
        );
        assert_eq!(fs::read_to_string(&marker).unwrap(), "called\ncalled\n");
        assert_eq!(git(&remote, &["rev-parse", "refs/heads/dev"]), ahead_head);
        assert!(git(&checkout.root, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn switching_branch_while_remote_tip_is_checked_blocks_safe_push() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&checkout.root, &["switch", "-c", "external-branch"]);
        });
        assert!(result
            .expect_err("remote-probe race must fail closed")
            .0
            .contains("Repository changed during Safe sync"));
        assert_eq!(
            git(&checkout.root, &["branch", "--show-current"]),
            "external-branch"
        );
        assert_eq!(git(&checkout.root, &["rev-parse", "dev"]), ahead_head);
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.first_tip
        );
    }

    #[test]
    fn repointing_upstream_while_remote_tip_is_checked_blocks_safe_push() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(
                &checkout.root,
                &[
                    "update-ref",
                    "refs/remotes/origin/dev",
                    &checkout.alternate_tip,
                ],
            );
        });
        assert!(result
            .expect_err("upstream OID race must be rejected")
            .0
            .contains("Repository changed during Safe sync"));
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.first_tip
        );
    }

    #[test]
    fn changing_push_remote_during_remote_probe_blocks_safe_push() {
        let (checkout, remote, ahead_head) = ahead_with_bare_remote();
        let other = checkout.root.join(".git").join("other-remote.git");
        let other_path = other.to_str().expect("UTF-8 fixture");
        git(&checkout.root, &["init", "--bare", other_path]);
        let result = safe_push_with_checkpoint(&checkout.root, || {
            git(&checkout.root, &["remote", "set-url", "origin", other_path]);
        });
        assert!(result
            .expect_err("changed remote URL must refuse push")
            .0
            .contains("Repository changed during Safe sync"));
        assert_eq!(git(&checkout.root, &["rev-parse", "HEAD"]), ahead_head);
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/dev"]),
            checkout.first_tip
        );
        let output = Command::new("git")
            .arg("-C")
            .arg(&other)
            .args(["show-ref", "--verify", "--quiet", "refs/heads/dev"])
            .status()
            .expect("git installed");
        assert!(!output.success(), "alternate remote must remain untouched");
    }
}

#[cfg(all(test, unix))]
mod fetch_cancellation_tests {
    use super::{
        classify_fetch_completion, run_cancellable_command, unregistered_fetch_cleanup_error,
        FetchCancellation, GitError, FETCH_CANCELLED,
    };
    use std::{
        process::Command,
        sync::{mpsc, Arc},
        thread,
        time::Duration,
    };

    #[test]
    fn failed_termination_can_be_retried_without_resignalling_other_children() {
        let token = FetchCancellation::default();
        assert!(token.register(41).unwrap());
        assert!(token.register(42).unwrap());
        let mut first = Vec::new();
        let error = token
            .cancel_with(|pid| {
                first.push(pid);
                if pid == 41 {
                    Err(GitError("fixture termination failed".into()))
                } else {
                    Ok(())
                }
            })
            .expect_err("one owned process group failed to terminate");
        assert_eq!(error.0, "fixture termination failed");
        assert_eq!(first, vec![41, 42]);
        assert!(token.is_cancelled());
        assert!(!token.register(43).unwrap(), "new children remain blocked");
        {
            let state = token.children.lock().unwrap();
            assert_eq!(state.targeted.iter().copied().collect::<Vec<_>>(), vec![42]);
        }
        let mut retry = Vec::new();
        assert!(token
            .cancel_with(|pid| {
                retry.push(pid);
                Ok(())
            })
            .expect("retry failed child only"));
        assert_eq!(retry, vec![41]);
        assert!(!token
            .cancel_with(|_| panic!("no already-targeted PID may be re-signalled"))
            .unwrap());
        assert!(token.unregister(41).unwrap());
        assert!(token.unregister(42).unwrap());
        let state = token.children.lock().unwrap();
        assert!(state.running.is_empty());
        assert!(state.targeted.is_empty());
    }

    #[test]
    fn failed_target_unregistered_before_retry_is_not_signalled_again() {
        let token = FetchCancellation::default();
        assert!(token.register(55).unwrap());
        assert!(token
            .cancel_with(|_| Err(GitError("fixture termination failed".into())))
            .is_err());
        assert!(!token.unregister(55).unwrap());
        assert!(!token
            .cancel_with(|_| panic!("stale PID must never be signalled"))
            .unwrap());
        assert!(token.is_cancelled());
    }

    #[test]
    fn spawn_registration_cleanup_never_hides_unknown_outcomes() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let completed = || Output {
            status: ExitStatus::from_raw(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let original = || GitError(FETCH_CANCELLED.into());
        assert_eq!(
            unregistered_fetch_cleanup_error(original(), Ok(()), Ok(completed())).0,
            FETCH_CANCELLED
        );
        let failed_reap = unregistered_fetch_cleanup_error(
            original(),
            Ok(()),
            Err(GitError("owned child still running".into())),
        );
        assert!(failed_reap
            .0
            .contains("reap failed: owned child still running"));
        assert!(failed_reap.0.contains("outcome unknown"));
        assert_ne!(failed_reap.0, FETCH_CANCELLED);

        let failed_termination = unregistered_fetch_cleanup_error(
            original(),
            Err(GitError("cannot signal owned group".into())),
            Ok(completed()),
        );
        assert!(failed_termination
            .0
            .contains("termination failed: cannot signal owned group"));
        assert!(failed_termination.0.contains("outcome unknown"));

        let both = unregistered_fetch_cleanup_error(
            GitError("Fetch registration state unavailable".into()),
            Err(GitError("signal denied".into())),
            Err(GitError("reap deadline".into())),
        );
        assert!(both.0.contains("Fetch registration state unavailable"));
        assert!(both.0.contains("signal denied"));
        assert!(both.0.contains("reap deadline"));
    }

    #[test]
    fn completed_fetch_result_is_not_overwritten_by_late_or_sibling_cancel() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let completed = || Output {
            status: ExitStatus::from_raw(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        assert!(classify_fetch_completion(Ok(completed()), true).is_ok());
        assert!(classify_fetch_completion(Ok(completed()), false).is_ok());

        let signalled = Output {
            status: ExitStatus::from_raw(9),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let result = classify_fetch_completion(Ok(signalled), true)
            .expect_err("targeted terminated child must be cancelled");
        assert_eq!(result.0, FETCH_CANCELLED);

        let ordinary_failure = Output {
            status: ExitStatus::from_raw(7 << 8),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        assert!(classify_fetch_completion(Ok(ordinary_failure), true).is_ok());

        let actual_error =
            GitError("Git fetch timed out; remote-tracking refs may be partially updated".into());
        let result = classify_fetch_completion(Err(actual_error), true)
            .expect_err("real timeout must not be masked");
        assert!(result.0.contains("remote-tracking refs"));
        assert_ne!(result.0, FETCH_CANCELLED);
    }

    #[test]
    fn given_concurrent_cancel_requests_each_owned_group_is_targeted_once() {
        use std::sync::{Barrier, Mutex};

        let token = Arc::new(FetchCancellation::default());
        let starting = Arc::new(Barrier::new(3));
        let signals = Arc::new(Mutex::new(Vec::new()));
        for pid in [41, 42] {
            assert!(token.register(pid).unwrap());
        }
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let (token, starting, signals) = (
                    Arc::clone(&token),
                    Arc::clone(&starting),
                    Arc::clone(&signals),
                );
                thread::spawn(move || {
                    starting.wait();
                    token.cancel_with(|pid| {
                        signals.lock().unwrap().push(pid);
                        Ok(())
                    })
                })
            })
            .collect();

        starting.wait();
        let outcomes: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap().unwrap())
            .collect();

        assert_eq!(outcomes.iter().filter(|&&changed| changed).count(), 1);
        assert_eq!(*signals.lock().unwrap(), vec![41, 42]);
        assert!(token.is_cancelled());
        assert!(!token.register(43).unwrap());
        for pid in [41, 42] {
            assert!(token.unregister(pid).unwrap());
        }
        assert!(!token.unregister(43).unwrap());
    }

    #[test]
    fn given_two_fetch_operations_cancelling_one_never_targets_the_other() {
        let first = FetchCancellation::default();
        let second = FetchCancellation::default();
        assert!(first.register(41).unwrap());
        assert!(second.register(42).unwrap());
        let mut signalled = Vec::new();

        assert!(first
            .cancel_with(|pid| {
                signalled.push(pid);
                Ok(())
            })
            .unwrap());

        assert_eq!(signalled, vec![41]);
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        assert!(!first.register(43).unwrap());
        assert!(second.register(43).unwrap());
        assert!(first.unregister(41).unwrap());
        assert!(!second.unregister(42).unwrap());
        assert!(second
            .cancel_with(|pid| {
                signalled.push(pid);
                Ok(())
            })
            .unwrap());
        assert_eq!(signalled, vec![41, 43]);
        assert!(second.unregister(43).unwrap());
    }

    #[test]
    fn given_untargeted_signal_or_normal_exit_preserve_exact_child_outcome() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        for (raw, targeted, cancelled) in [
            (0, false, false),
            (0, true, false),
            (7 << 8, false, false),
            (7 << 8, true, false),
            (9, false, false),
            (9, true, true),
            (15, false, false),
            (15, true, true),
        ] {
            let status = ExitStatus::from_raw(raw);
            let output = Output {
                status,
                stdout: b"synthetic stdout".to_vec(),
                stderr: b"synthetic stderr".to_vec(),
            };

            let outcome = classify_fetch_completion(Ok(output), targeted);

            if cancelled {
                assert_eq!(outcome.unwrap_err().0, FETCH_CANCELLED);
            } else {
                let output = outcome.unwrap();
                assert_eq!(output.status, status);
                assert_eq!(output.stdout, b"synthetic stdout");
                assert_eq!(output.stderr, b"synthetic stderr");
            }
        }
    }

    #[test]
    fn cancelling_two_owned_fetch_children_yields_two_distinct_cancelled_results() {
        let cancellation = Arc::new(FetchCancellation::default());
        let (tx, rx) = mpsc::channel();
        let mut workers = Vec::new();
        for _ in 0..2 {
            let token = Arc::clone(&cancellation);
            let ready = tx.clone();
            workers.push(thread::spawn(move || {
                let mut command = Command::new("sh");
                command.args(["-c", "sleep 300 & wait"]);
                run_cancellable_command(
                    &mut command,
                    &token,
                    || {},
                    || {
                        ready.send(()).expect("registration signal");
                    },
                )
            }));
        }
        drop(tx);
        let mut registered = 0;
        for _ in 0..2 {
            if rx.recv_timeout(Duration::from_secs(5)).is_ok() {
                registered += 1;
            }
        }
        // Never strand the test workers if registration unexpectedly fails.
        let cancelled = cancellation.cancel();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().expect("Fetch worker joins"))
            .collect();
        assert_eq!(registered, 2, "both Fetch children must register");
        assert!(cancelled.expect("Cancel two registered children"));
        for outcome in results {
            assert_eq!(outcome.expect_err("interrupted child").0, FETCH_CANCELLED);
        }
        let state = cancellation.children.lock().unwrap();
        assert!(state.running.is_empty());
        assert!(state.targeted.is_empty());
        drop(state);
        assert!(!cancellation.cancel().expect("idempotent Cancel"));
    }

    #[test]
    fn cancelled_before_launch_does_not_start_a_child() {
        let cancellation = FetchCancellation::default();
        assert!(cancellation.cancel().expect("cancel"));
        assert!(!cancellation.cancel().expect("idempotent cancel"));
        let mut command = Command::new("sleep");
        command.arg("300");
        let error = run_cancellable_command(
            &mut command,
            &cancellation,
            || panic!("cancelled child must not spawn"),
            || panic!("cancelled child must not register"),
        )
        .expect_err("cancelled");
        assert_eq!(error.0, FETCH_CANCELLED);
    }

    #[test]
    fn cancelling_after_registration_terminates_the_process_group() {
        let cancellation = Arc::new(FetchCancellation::default());
        let (tx, rx) = mpsc::channel();
        let running = Arc::clone(&cancellation);
        let waiter = thread::spawn(move || {
            // Test-only shell deliberately spawns a descendant to verify
            // owned process-group termination; production invokes Git by argv.
            let mut command = Command::new("sh");
            command.args(["-c", "sleep 300 & wait"]);
            run_cancellable_command(
                &mut command,
                &running,
                || {},
                || {
                    tx.send(()).expect("started message");
                },
            )
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("child registered without a sleep");
        assert!(cancellation.cancel().expect("cancel active process"));
        let error = waiter
            .join()
            .expect("thread completed")
            .expect_err("cancelled");
        assert_eq!(error.0, FETCH_CANCELLED);
    }

    #[test]
    fn cancel_between_spawn_and_registration_prevents_a_leaked_child() {
        let cancellation = FetchCancellation::default();
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 300 & wait"]);
        let error = run_cancellable_command(
            &mut command,
            &cancellation,
            || {
                cancellation.cancel().expect("cancel before registration");
            },
            || panic!("cancelled process must never register"),
        )
        .expect_err("cancelled");
        assert_eq!(error.0, FETCH_CANCELLED);
    }
}

#[cfg(test)]
mod remote_branch_parser_tests {
    use super::parse_single_remote_branch;

    #[test]
    fn accepts_one_exact_ref_and_oid() {
        let oid = "a".repeat(40);
        let raw = format!("{oid}\trefs/heads/dev\n");
        assert_eq!(
            parse_single_remote_branch(&raw, "refs/heads/dev").unwrap(),
            oid
        );
        let sha256 = "c".repeat(64);
        assert_eq!(
            parse_single_remote_branch(
                &format!("{sha256}\trefs/heads/feature/subbranch\n"),
                "refs/heads/feature/subbranch",
            )
            .unwrap(),
            sha256
        );
    }

    #[test]
    fn refuses_absent_ambiguous_or_malformed_remote_branch() {
        let oid = "b".repeat(40);
        for raw in [
            String::new(),
            format!("{oid} refs/heads/dev"),
            format!("{oid}\trefs/heads/other"),
            format!("{oid}\trefs/heads/dev\n{oid}\trefs/heads/dev\n"),
            format!("{}\trefs/heads/dev", "g".repeat(40)),
            format!("{}\trefs/heads/dev", "c".repeat(39)),
        ] {
            assert!(
                parse_single_remote_branch(&raw, "refs/heads/dev").is_err(),
                "unexpectedly accepted {raw:?}"
            );
        }
    }
}

#[cfg(all(test, unix))]
mod owned_git_process_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn timeout_terminates_only_its_owned_child_group() {
        let mut unrelated = Command::new("sleep").arg("5").spawn().unwrap();
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 300 & wait"]);
        let start = Instant::now();
        let error = run_bounded_command(
            &mut command,
            Duration::from_millis(150),
            "test Git subprocess timeout",
        )
        .expect_err("owned process must time out");
        assert!(error.0.contains("test Git subprocess timeout"), "{error}");
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "timeout must be bounded"
        );
        assert!(
            unrelated.try_wait().unwrap().is_none(),
            "unrelated process must survive"
        );
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }

    #[test]
    fn large_captured_output_does_not_block_waiting_on_child_pipes() {
        let mut command = Command::new("sh");
        command.args(["-c", "head -c 200000 /dev/zero; printf marker >&2"]);
        let output = run_bounded_command(
            &mut command,
            Duration::from_secs(5),
            "large output unexpectedly timed out",
        )
        .expect("pipes must be drained concurrently");
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 200000);
        assert_eq!(output.stderr, b"marker");
    }

    #[test]
    fn fetch_deadline_does_not_claim_user_cancellation() {
        let cancellation = FetchCancellation::default();
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 300 & wait"]);
        let error = run_cancellable_command_with_timeout(
            &mut command,
            &cancellation,
            || {},
            || {},
            Duration::from_millis(150),
        )
        .expect_err("hung Fetch must return");
        assert!(error.0.contains("Git fetch timed out"), "{error}");
        assert!(!cancellation.is_cancelled());
        assert_ne!(error.0, FETCH_CANCELLED);
    }

    #[test]
    fn outbound_timeout_reports_remote_outcome_unknown() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 300 & wait"]);
        let error = run_bounded_command(
            &mut command,
            Duration::from_millis(150),
            PUSH_OUTCOME_UNKNOWN,
        )
        .expect_err("hung remote write must report uncertainty");
        assert!(error.0.contains("outcome unknown"));
        assert!(error.0.contains("before retrying"));
        assert_ne!(error.0, FETCH_CANCELLED);
    }

    #[test]
    fn completed_drain_errors_are_distinct_from_inherited_pipe_timeouts() {
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Err(io::Error::other("fixture read failure")))
            .unwrap();
        let error = receive_owned_pipe(receiver, 0, "Git process timeout", "stdout")
            .expect_err("drain I/O failure");
        assert!(error
            .0
            .contains("Cannot read Git stdout: fixture read failure"));
        assert!(!error.0.contains("held open"));

        let (sender, receiver) = mpsc::channel::<io::Result<Vec<u8>>>();
        drop(sender);
        let error = receive_owned_pipe(receiver, 0, "Git process timeout", "stderr")
            .expect_err("drain disconnected");
        assert!(error.0.contains("Git stderr drain disconnected"));
        assert!(!error.0.contains("held open"));
    }

    #[cfg(target_os = "linux")]
    mod inherited_pipe_fixture {
        use super::*;
        use std::{
            ffi::{c_int, c_short, c_ulong, c_void},
            os::{
                fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
                unix::process::CommandExt,
            },
        };

        #[repr(C)]
        struct PollFd {
            fd: c_int,
            events: c_short,
            revents: c_short,
        }

        // Test-only Linux process handles: a numerical PID may be reused,
        // whereas a pidfd always refers to the same original helper.
        unsafe extern "C" {
            fn pidfd_open(pid: c_int, flags: u32) -> c_int;
            fn pidfd_send_signal(
                pidfd: c_int,
                signal: c_int,
                info: *const c_void,
                flags: u32,
            ) -> c_int;
            fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
        }

        fn wait_readable(fd: RawFd, deadline: Instant) -> io::Result<bool> {
            const POLLIN: c_short = 0x001;
            const POLLHUP: c_short = 0x010;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let millis = remaining.as_millis().min(c_int::MAX as u128) as c_int;
                let mut descriptor = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                // SAFETY: poll receives one initialized descriptor for the
                // lifetime of the call; its timeout is bounded.
                let status = unsafe { poll(&mut descriptor, 1, millis) };
                match status {
                    0 => return Ok(false),
                    1 if descriptor.revents & (POLLIN | POLLHUP) != 0 => return Ok(true),
                    1 => return Err(io::Error::other("unexpected poll event")),
                    _ => {
                        let error = io::Error::last_os_error();
                        if error.kind() != io::ErrorKind::Interrupted {
                            return Err(error);
                        }
                        if Instant::now() >= deadline {
                            return Ok(false);
                        }
                    }
                }
            }
        }

        struct Helper(OwnedFd);

        impl Helper {
            fn open(pid: c_int) -> io::Result<Self> {
                // SAFETY: no flags; the returned descriptor, if valid, is
                // uniquely owned here and closes via OwnedFd.
                let raw = unsafe { pidfd_open(pid, 0) };
                if raw < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Self(unsafe { OwnedFd::from_raw_fd(raw) }))
            }

            fn exited(&self, deadline: Instant) -> io::Result<bool> {
                wait_readable(self.0.as_raw_fd(), deadline)
            }
        }

        impl Drop for Helper {
            fn drop(&mut self) {
                // Only clean the original helper if exit was not confirmed.
                // Never send a signal using a potentially recycled PID.
                if !matches!(self.exited(Instant::now()), Ok(true)) {
                    // SAFETY: owned pidfd, no optional siginfo, zero flags.
                    unsafe {
                        pidfd_send_signal(self.0.as_raw_fd(), 9, std::ptr::null(), 0);
                    }
                    let _ = self.exited(Instant::now() + PROCESS_REAP_GRACE);
                }
            }
        }

        fn capture_helper(parent: &mut Child) -> io::Result<Helper> {
            let stdout = parent.stdout.as_mut().expect("fixture stdout");
            if !wait_readable(stdout.as_raw_fd(), Instant::now() + PROCESS_REAP_GRACE)? {
                return Err(io::Error::other("fixture did not announce helper"));
            }
            // The shell writes one small PID line atomically, then blocks
            // on stdin while the long-lived helper holds inherited pipes.
            let mut line = [0; 32];
            let length = stdout.read(&mut line)?;
            let pid = std::str::from_utf8(&line[..length])
                .ok()
                .and_then(|text| text.trim().parse::<c_int>().ok())
                .filter(|pid| *pid > 0)
                .ok_or_else(|| io::Error::other("fixture did not announce a valid helper"))?;
            Helper::open(pid)
        }

        #[test]
        fn helper_holding_pipe_after_parent_exit_is_stopped_without_killing_unrelated_process() {
            let mut command = Command::new("sh");
            command
                .args(["-c", "sleep 300 & printf '%s\n' \"$!\"; read -r release"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            let mut parent = command.spawn().unwrap();
            let helper = match capture_helper(&mut parent) {
                Ok(helper) => helper,
                Err(error) => {
                    // The unreaped parent still identifies our own group.
                    let _ = terminate_fetch_group(parent.id());
                    let _ = parent.wait();
                    panic!("cannot capture fixture helper: {error}");
                }
            };
            let mut unrelated = match Command::new("sleep").arg("30").spawn() {
                Ok(child) => child,
                Err(error) => {
                    let _ = terminate_fetch_group(parent.id());
                    let _ = parent.wait();
                    panic!("cannot launch unrelated fixture: {error}");
                }
            };
            // Release the handshake only after acquiring the original pidfd.
            // wait_owned_child is the real production bounded process path
            // used by run_bounded_command and Fetch.
            drop(parent.stdin.take());
            let result = wait_owned_child(
                parent,
                Duration::from_secs(10),
                "Git output capture could not complete",
            );
            // EOF can be observed while Linux is still completing exit in
            // the kernel. Wait for the original process's terminal event,
            // not an arbitrary sleep or a single /proc state sample.
            let exited = helper.exited(Instant::now() + PROCESS_REAP_GRACE);
            let unrelated_alive = unrelated.try_wait().unwrap().is_none();
            let _ = unrelated.kill();
            let _ = unrelated.wait();

            let error = result.expect_err("inherited pipe must fail closed");
            assert!(
                error.0.contains("stdout held open by a descendant"),
                "{error}"
            );
            assert!(
                exited.unwrap(),
                "original helper did not exit within cleanup grace"
            );
            assert!(
                error
                    .0
                    .contains("owned helper termination requested; pipe EOF observed"),
                "{error}"
            );
            assert!(error.0.contains("outcome unknown"), "{error}");
            assert!(unrelated_alive, "unrelated process must not be killed");
        }
    }

    #[test]
    fn bounded_execution_returns_valid_exit_status_and_stderr() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf output; printf notice >&2; exit 7"]);
        let output = run_bounded_command(
            &mut command,
            Duration::from_secs(3),
            "unexpected local Git timeout",
        )
        .unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert_eq!(output.stdout, b"output");
        assert_eq!(output.stderr, b"notice");
    }
}

#[cfg(test)]
mod checkout_environment_tests {
    use super::*;

    #[test]
    fn git_command_clears_documented_local_environment_without_clearing_authentication() {
        let mut command = git_command(Path::new("."), &["rev-parse", "--local-env-vars"]);
        let reported = command.output().expect("Git local environment inventory");
        assert!(reported.status.success());
        let reported = std::str::from_utf8(&reported.stdout).expect("Git local variable names");
        assert!(!reported.trim().is_empty());
        for name in reported.lines() {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_none()),
                "repository-local Git variable must be cleared: {name}"
            );
        }
        for name in [
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_SSH_COMMAND",
            "SSH_AUTH_SOCK",
            "GIT_ASKPASS",
        ] {
            assert!(!command.get_envs().any(|(key, _)| key == name),
                "ordinary Git configuration or authentication environment must remain inherited: {name}");
        }
    }
}
