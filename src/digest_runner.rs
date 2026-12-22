//! Runner de ferramentas com sandbox fail-closed, argv fixo, env mínimo, timeout e kill de grupo.

#![allow(
    clippy::excessive_nesting,
    clippy::redundant_pub_crate,
    clippy::absolute_paths,
    clippy::too_many_lines,
    clippy::large_futures,
    clippy::fn_params_excessive_bools,
    clippy::large_stack_frames,
    clippy::large_stack_arrays,
    clippy::collapsible_if,
    clippy::single_match,
    clippy::redundant_closure,
    clippy::manual_let_else,
    dead_code,
    reason = "runner e workspace são superfície interna usada pelos adaptadores de feature; futures carregam o sandbox de propósito"
)]

use std::path::{Path, PathBuf};
use std::process::Stdio;

use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::contract::Sha256;
use crate::digest_config::{DigestConfig, NetworkPolicy, SandboxConfig, ToolConfig};
use crate::digest_error::DigestError;
use crate::digest_workspace::Workspace;

const MAX_TOOL_STDOUT: usize = 65_536;
const MAX_TOOL_STDERR: usize = 16_384;
const MAX_ARGS: usize = 64;
const MAX_ARG_BYTES: usize = 512;

/// Saída sanitizada de ferramenta; stderr nunca é exposto.
#[derive(Debug)]
pub(crate) struct ToolOutput {
    pub(crate) stdout: Vec<u8>,
    pub(crate) truncated: bool,
}

/// Executor de ferramentas externas sobre a configuração explícita do worker.
pub(crate) struct ToolRunner<'a> {
    config: &'a DigestConfig,
}

impl<'a> ToolRunner<'a> {
    /// Monta o executor sem I/O.
    pub(crate) const fn new(config: &'a DigestConfig) -> Self {
        Self { config }
    }

    /// Executa o papel configurado em sandbox; valida wrapper, hash e versão antes.
    pub(crate) async fn run(
        &self,
        workspace: &Workspace,
        role: &str,
        args: &[&str],
    ) -> Result<ToolOutput, DigestError> {
        commons_auy::auy_trace_result!(internal, "storage", "storage.digest.runner.run", {
            self.run_inner(workspace, role, args).await
        })
    }

    async fn run_inner(
        &self,
        workspace: &Workspace,
        role: &str,
        args: &[&str],
    ) -> Result<ToolOutput, DigestError> {
        validate_args(args)?;
        let tool = self.config.tool(role).ok_or(DigestError::ConfigInvalid)?;
        verify_wrapper(self.config.sandbox()).await?;
        verify_tool(tool).await?;
        self.verify_version(workspace, tool).await?;
        self.run_sandboxed(workspace, tool.program(), args, tool.timeout())
            .await
    }

    async fn verify_version(
        &self,
        workspace: &Workspace,
        tool: &ToolConfig,
    ) -> Result<(), DigestError> {
        commons_auy::auy_trace_result!(
            internal,
            "storage",
            "storage.digest.runner.verify_version",
            { self.verify_version_inner(workspace, tool).await }
        )
    }

    async fn verify_version_inner(
        &self,
        workspace: &Workspace,
        tool: &ToolConfig,
    ) -> Result<(), DigestError> {
        let output = match self
            .run_sandboxed(
                workspace,
                tool.program(),
                &[tool.version_arg()],
                tool.timeout(),
            )
            .await
        {
            Ok(output) => output,
            Err(DigestError::ToolTimeout) => return Err(DigestError::ToolTimeout),
            Err(DigestError::ToolFailed) => return Err(DigestError::ToolVersionMismatch),
            Err(error) => return Err(error),
        };
        let text = String::from_utf8_lossy(&output.stdout);
        if text.contains(tool.version()) {
            Ok(())
        } else {
            Err(DigestError::ToolVersionMismatch)
        }
    }

    async fn run_sandboxed(
        &self,
        workspace: &Workspace,
        program: &Path,
        args: &[&str],
        timeout: std::time::Duration,
    ) -> Result<ToolOutput, DigestError> {
        commons_auy::auy_trace_result!(internal, "storage", "storage.digest.runner.sandbox", {
            self.run_sandboxed_inner(workspace, program, args, timeout)
                .await
        })
    }

    async fn run_sandboxed_inner(
        &self,
        workspace: &Workspace,
        program: &Path,
        args: &[&str],
        timeout: std::time::Duration,
    ) -> Result<ToolOutput, DigestError> {
        let sandbox = self.config.sandbox();
        let mut command = Command::new(sandbox.wrapper());
        build_wrapper_args(&mut command, sandbox, workspace, program, args)?;
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("HOME", workspace.path());
        command.env("TMPDIR", workspace.path());
        command.env("XDG_CONFIG_HOME", workspace.path().join("config"));
        command.env("XDG_CACHE_HOME", workspace.path().join("cache"));
        command.env("LANG", "C.UTF-8");
        command.env("LC_ALL", "C.UTF-8");
        command.env("TZ", "UTC");
        command.env("SOURCE_DATE_EPOCH", "0");
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        command.kill_on_drop(true);
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|_| DigestError::SandboxUnavailable)?;
        let Some(stdout) = child.stdout.take() else {
            kill_child(&mut child).await;
            return Err(DigestError::ToolFailed);
        };
        let Some(stderr) = child.stderr.take() else {
            kill_child(&mut child).await;
            return Err(DigestError::ToolFailed);
        };
        let stdout_task = tokio::spawn(read_capped(stdout, MAX_TOOL_STDOUT));
        let stderr_task = tokio::spawn(read_capped(stderr, MAX_TOOL_STDERR));
        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(Ok(status)) => status,
            Ok(Err(_)) => {
                abort_task(&stdout_task);
                abort_task(&stderr_task);
                kill_child(&mut child).await;
                return Err(DigestError::ToolFailed);
            }
            Err(_) => {
                kill_group(&child);
                kill_child(&mut child).await;
                abort_task(&stdout_task);
                abort_task(&stderr_task);
                return Err(DigestError::ToolTimeout);
            }
        };
        let Ok(Ok((bytes, truncated))) = stdout_task.await else {
            abort_task(&stderr_task);
            return Err(DigestError::ToolFailed);
        };
        let stdout = ToolOutput {
            stdout: bytes,
            truncated,
        };
        let stderr_ok = matches!(stderr_task.await, Ok(Ok(_)));
        if !stderr_ok || !status.success() {
            return Err(DigestError::ToolFailed);
        }
        Ok(stdout)
    }
}

fn abort_task<T>(task: &tokio::task::JoinHandle<T>) {
    task.abort();
}

async fn kill_child(child: &mut tokio::process::Child) {
    if child.try_wait().ok().flatten().is_none() {
        if child.kill().await.is_err() {
            // Processo já saiu ou wrapper encerrou; nada a propagar no timeout/erro.
        }
    }
}

fn kill_group(child: &tokio::process::Child) {
    let Some(pid) = child.id() else {
        return;
    };
    let Ok(raw) = i32::try_from(pid) else {
        return;
    };
    let Some(pid) = rustix::process::Pid::from_raw(raw) else {
        return;
    };
    if rustix::process::kill_process_group(pid, rustix::process::Signal::KILL).is_err() {
        // Grupo já pode ter terminado; o kill do filho direto continua como fallback.
    }
}

async fn read_capped<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> Result<(Vec<u8>, bool), std::io::Error> {
    let mut output = Vec::new();
    let mut truncated = false;
    let mut buffer = [0_u8; 4096];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let Some(chunk) = buffer.get(..read) else {
            break;
        };
        let remaining = limit.saturating_sub(output.len());
        if remaining > 0 {
            let take = chunk.len().min(remaining);
            if let Some(part) = chunk.get(..take) {
                output.extend_from_slice(part);
            }
        }
        if chunk.len() > remaining {
            truncated = true;
        }
    }
    Ok((output, truncated))
}

fn validate_args(args: &[&str]) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.runner.validate_args",
        { validate_args_inner(args) }
    )
}

fn validate_args_inner(args: &[&str]) -> Result<(), DigestError> {
    if args.len() > MAX_ARGS {
        return Err(DigestError::ConfigInvalid);
    }
    for arg in args {
        if arg.len() > MAX_ARG_BYTES || arg.chars().any(char::is_control) || arg.contains('\0') {
            return Err(DigestError::ConfigInvalid);
        }
    }
    Ok(())
}

fn build_wrapper_args(
    command: &mut Command,
    sandbox: &SandboxConfig,
    workspace: &Workspace,
    program: &Path,
    args: &[&str],
) -> Result<(), DigestError> {
    match sandbox.network() {
        NetworkPolicy::Deny => {
            command.arg("--unshare-all");
        }
        NetworkPolicy::Allow => {
            command
                .arg("--unshare-user")
                .arg("--unshare-pid")
                .arg("--unshare-uts")
                .arg("--unshare-ipc");
        }
    }
    command
        .arg("--die-with-parent")
        .arg("--new-session")
        .arg("--cap-drop")
        .arg("ALL");
    for path in system_read_only_binds() {
        if path.exists() {
            push_bind(command, "--ro-bind", &path);
        }
    }
    command.arg("--dev").arg("/dev");
    command.arg("--proc").arg("/proc");
    command.arg("--tmpfs").arg("/tmp");
    for path in sandbox.extra_ro_binds() {
        if !path.exists() {
            return Err(DigestError::SandboxUnavailable);
        }
        push_bind(command, "--ro-bind", path);
    }
    push_bind(command, "--bind", workspace.path());
    command.arg("--chdir");
    command.arg(workspace.path());
    command.arg("--");
    command.arg(program);
    for arg in args {
        command.arg(arg);
    }
    Ok(())
}

fn system_read_only_binds() -> Vec<PathBuf> {
    [
        "/usr",
        "/bin",
        "/lib",
        "/lib64",
        "/etc/alternatives",
        "/etc/fonts",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/localtime",
        "/etc/nsswitch.conf",
        "/etc/passwd",
        "/etc/group",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

fn push_bind(command: &mut Command, flag: &str, path: &Path) {
    command.arg(flag);
    command.arg(path.as_os_str());
    command.arg(path.as_os_str());
}

async fn verify_wrapper(sandbox: &SandboxConfig) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.runner.verify_wrapper",
        { verify_wrapper_inner(sandbox).await }
    )
}

async fn verify_wrapper_inner(sandbox: &SandboxConfig) -> Result<(), DigestError> {
    let digest = hash_binary(sandbox.wrapper(), true).await?;
    if &digest == sandbox.wrapper_sha256() {
        Ok(())
    } else {
        Err(DigestError::SandboxUnavailable)
    }
}

async fn verify_tool(tool: &ToolConfig) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.runner.verify_tool", {
        verify_tool_inner(tool).await
    })
}

async fn verify_tool_inner(tool: &ToolConfig) -> Result<(), DigestError> {
    let digest = hash_binary(tool.program(), false).await?;
    if &digest == tool.sha256() {
        Ok(())
    } else {
        Err(DigestError::ToolVersionMismatch)
    }
}

async fn hash_binary(path: &Path, wrapper: bool) -> Result<Sha256, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.runner.hash_binary", {
        hash_binary_inner(path, wrapper).await
    })
}

async fn hash_binary_inner(path: &Path, wrapper: bool) -> Result<Sha256, DigestError> {
    let mut file = tokio::fs::File::open(path).await.map_err(|_| {
        if wrapper {
            DigestError::SandboxUnavailable
        } else {
            DigestError::ToolVersionMismatch
        }
    })?;
    let mut hasher = Sha256Hasher::new();
    let mut buffer = vec![0_u8; 65_536];
    loop {
        let read = file.read(&mut buffer).await.map_err(|_| {
            if wrapper {
                DigestError::SandboxUnavailable
            } else {
                DigestError::ToolVersionMismatch
            }
        })?;
        if read == 0 {
            break;
        }
        let Some(chunk) = buffer.get(..read) else {
            break;
        };
        hasher.update(chunk);
    }
    let value: [u8; 32] = hasher.finalize().into();
    Ok(Sha256::from_bytes(value))
}
