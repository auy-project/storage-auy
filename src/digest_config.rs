//! Configuração explícita de digestão: limites, sandbox, ferramentas e worker.
//!
//! Nenhum tipo aqui tem `Default`, `from_env` ou fallback silencioso. Binário, hash, versão,
//! workspace, política de rede e prazos vêm do composition root.

#![allow(
    clippy::struct_field_names,
    clippy::missing_fields_in_debug,
    clippy::excessive_nesting,
    reason = "campos espelham a entrada explícita e o Debug redige paths por contrato"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::contract::Sha256;
use crate::digest_error::DigestError;

/// Prazo máximo absoluto de uma ferramenta em segundos.
pub const MAX_DIGEST_TIMEOUT_SECS: u64 = 3_600;
/// Profundidade máxima de aninhamento de arquivo processado.
pub const MAX_DIGEST_DEPTH: u8 = 8;

/// Entrada explícita de limites da digestão.
#[derive(Clone, Debug)]
pub struct DigestLimitsInput {
    /// Tamanho máximo da origem lida do storage.
    pub max_input_bytes: u64,
    /// Tamanho máximo de cada derivado.
    pub max_output_bytes: u64,
    /// Soma máxima de todos os derivados de um job.
    pub max_total_output_bytes: u64,
    /// Quantidade máxima de derivados por job.
    pub max_outputs: u32,
    /// Tamanho máximo do workspace temporário.
    pub max_workspace_bytes: u64,
    /// Profundidade máxima de entrada aninhada, até [`MAX_DIGEST_DEPTH`].
    pub max_depth: u8,
    /// Teto global de prazo por ferramenta, de 1 a [`MAX_DIGEST_TIMEOUT_SECS`].
    pub max_timeout: Duration,
}

/// Limites validados; sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestLimits {
    max_input_bytes: u64,
    max_output_bytes: u64,
    max_total_output_bytes: u64,
    max_outputs: u32,
    max_workspace_bytes: u64,
    max_depth: u8,
    max_timeout: Duration,
}

impl DigestLimits {
    /// Valida todos os tetos.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para zero, relação invertida ou teto acima do
    /// canônico.
    pub fn new(input: DigestLimitsInput) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.limits.new", {
            let valid = input.max_input_bytes > 0
                && input.max_output_bytes > 0
                && input.max_total_output_bytes >= input.max_output_bytes
                && input.max_outputs > 0
                && input.max_workspace_bytes >= input.max_output_bytes
                && (1..=MAX_DIGEST_DEPTH).contains(&input.max_depth)
                && valid_timeout(input.max_timeout);
            if !valid {
                return Err(DigestError::ConfigInvalid);
            }
            Ok(Self {
                max_input_bytes: input.max_input_bytes,
                max_output_bytes: input.max_output_bytes,
                max_total_output_bytes: input.max_total_output_bytes,
                max_outputs: input.max_outputs,
                max_workspace_bytes: input.max_workspace_bytes,
                max_depth: input.max_depth,
                max_timeout: input.max_timeout,
            })
        })
    }

    /// Tamanho máximo da origem.
    #[must_use]
    pub const fn max_input_bytes(&self) -> u64 {
        self.max_input_bytes
    }

    /// Tamanho máximo de cada derivado.
    #[must_use]
    pub const fn max_output_bytes(&self) -> u64 {
        self.max_output_bytes
    }

    /// Soma máxima dos derivados.
    #[must_use]
    pub const fn max_total_output_bytes(&self) -> u64 {
        self.max_total_output_bytes
    }

    /// Quantidade máxima de derivados.
    #[must_use]
    pub const fn max_outputs(&self) -> u32 {
        self.max_outputs
    }

    /// Tamanho máximo do workspace.
    #[must_use]
    pub const fn max_workspace_bytes(&self) -> u64 {
        self.max_workspace_bytes
    }

    /// Profundidade máxima de aninhamento.
    #[must_use]
    pub const fn max_depth(&self) -> u8 {
        self.max_depth
    }

    /// Teto global de prazo.
    #[must_use]
    pub const fn max_timeout(&self) -> Duration {
        self.max_timeout
    }
}

fn valid_timeout(timeout: Duration) -> bool {
    !timeout.is_zero() && timeout <= Duration::from_secs(MAX_DIGEST_TIMEOUT_SECS)
}

/// Política de rede do sandbox; `Deny` é o único valor usado por receitas de mídia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkPolicy {
    /// Sem namespace de rede (`--unshare-net` no bubblewrap).
    Deny,
    /// Rede explícita; só provider configurado pelo root pode usar.
    Allow,
}

/// Entrada explícita do sandbox.
#[derive(Clone, Debug)]
pub struct SandboxConfigInput {
    /// Wrapper absoluto (bubblewrap/nsjail/equivalente).
    pub wrapper: PathBuf,
    /// SHA-256 esperado do binário do wrapper.
    pub wrapper_sha256: Sha256,
    /// Raiz absoluta dos workspaces temporários por job.
    pub workspace_root: PathBuf,
    /// Política de rede explícita.
    pub network: NetworkPolicy,
    /// Diretórios adicionais montados somente-leitura (ex.: pasta de ferramenta falsa em teste).
    pub extra_ro_binds: Vec<PathBuf>,
}

/// Configuração validada do sandbox; `Debug` oculta caminhos.
#[derive(Clone)]
pub struct SandboxConfig {
    wrapper: PathBuf,
    wrapper_sha256: Sha256,
    workspace_root: PathBuf,
    network: NetworkPolicy,
    extra_ro_binds: Vec<PathBuf>,
}

impl SandboxConfig {
    /// Valida caminhos absolutos e binds adicionais.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para caminho relativo, vazio ou com controle.
    pub fn new(input: SandboxConfigInput) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.sandbox.new", {
            if !absolute_safe(&input.wrapper)
                || !absolute_safe(&input.workspace_root)
                || input.extra_ro_binds.iter().any(|path| !absolute_safe(path))
            {
                return Err(DigestError::ConfigInvalid);
            }
            Ok(Self {
                wrapper: input.wrapper,
                wrapper_sha256: input.wrapper_sha256,
                workspace_root: input.workspace_root,
                network: input.network,
                extra_ro_binds: input.extra_ro_binds,
            })
        })
    }

    /// Wrapper absoluto.
    #[must_use]
    pub fn wrapper(&self) -> &Path {
        &self.wrapper
    }

    /// Hash esperado do wrapper.
    #[must_use]
    pub const fn wrapper_sha256(&self) -> &Sha256 {
        &self.wrapper_sha256
    }

    /// Raiz dos workspaces.
    #[must_use]
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Política de rede.
    #[must_use]
    pub const fn network(&self) -> NetworkPolicy {
        self.network
    }

    /// Binds somente-leitura adicionais.
    #[must_use]
    pub fn extra_ro_binds(&self) -> &[PathBuf] {
        &self.extra_ro_binds
    }
}

impl fmt::Debug for SandboxConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SandboxConfig")
            .field("wrapper", &"<redacted-path>")
            .field("workspace_root", &"<redacted-path>")
            .field("network", &self.network)
            .field("extra_ro_binds", &self.extra_ro_binds.len())
            .finish()
    }
}

/// Entrada explícita de uma ferramenta externa.
#[derive(Clone, Debug)]
pub struct ToolConfigInput {
    /// Papel estável (`ffmpeg`, `ffprobe`, `gs`, `transcribe`, …).
    pub role: Box<str>,
    /// Binário absoluto.
    pub program: PathBuf,
    /// Versão exata esperada no output de `version_arg`.
    pub version: Box<str>,
    /// SHA-256 esperado do binário.
    pub sha256: Sha256,
    /// Prazo por execução.
    pub timeout: Duration,
    /// Argumento único fixo de versão (ex.: `-version`).
    pub version_arg: Box<str>,
}

/// Ferramenta externa validada; `Debug` oculta caminho.
#[derive(Clone)]
pub struct ToolConfig {
    role: Box<str>,
    program: PathBuf,
    version: Box<str>,
    sha256: Sha256,
    timeout: Duration,
    version_arg: Box<str>,
}

impl ToolConfig {
    /// Valida papel, caminho, versão, prazo e argumento de versão.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para campo vazio, relativo ou fora do formato.
    pub fn new(input: ToolConfigInput) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.tool.new", {
            if !valid_role(&input.role)
                || !absolute_safe(&input.program)
                || input.version.is_empty()
                || input.version.len() > 128
                || input.version.chars().any(char::is_control)
                || !valid_timeout(input.timeout)
                || !valid_version_arg(&input.version_arg)
            {
                return Err(DigestError::ConfigInvalid);
            }
            Ok(Self {
                role: input.role,
                program: input.program,
                version: input.version,
                sha256: input.sha256,
                timeout: input.timeout,
                version_arg: input.version_arg,
            })
        })
    }

    /// Papel da ferramenta.
    #[must_use]
    pub fn role(&self) -> &str {
        &self.role
    }

    /// Binário absoluto.
    #[must_use]
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Versão esperada.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Hash esperado.
    #[must_use]
    pub const fn sha256(&self) -> &Sha256 {
        &self.sha256
    }

    /// Prazo por execução.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Argumento fixo de versão.
    #[must_use]
    pub fn version_arg(&self) -> &str {
        &self.version_arg
    }
}

impl fmt::Debug for ToolConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ToolConfig")
            .field("role", &self.role)
            .field("program", &"<redacted-path>")
            .field("version", &self.version)
            .field("timeout", &self.timeout)
            .finish()
    }
}

fn valid_role(role: &str) -> bool {
    !role.is_empty()
        && role.len() <= 64
        && role.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}

fn valid_version_arg(arg: &str) -> bool {
    !arg.is_empty()
        && arg.len() <= 64
        && arg.starts_with('-')
        && !arg.chars().any(char::is_control)
        && !arg.chars().any(char::is_whitespace)
}

fn absolute_safe(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    path.as_os_str()
        .to_str()
        .is_some_and(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// Configuração completa do worker; sem `Default`.
#[derive(Clone)]
pub struct DigestConfig {
    limits: DigestLimits,
    sandbox: SandboxConfig,
    tools: BTreeMap<Box<str>, ToolConfig>,
}

impl DigestConfig {
    /// Valida limites, sandbox, ferramentas únicas e prazos dentro do teto global.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para papel duplicado ou prazo acima do teto.
    pub fn new(
        limits: DigestLimits,
        sandbox: SandboxConfig,
        tools: Vec<ToolConfig>,
    ) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.config.new", {
            let mut by_role = BTreeMap::new();
            for tool in tools {
                if tool.timeout > limits.max_timeout() {
                    return Err(DigestError::ConfigInvalid);
                }
                if by_role.contains_key(tool.role()) {
                    return Err(DigestError::ConfigInvalid);
                }
                let role = tool.role().into();
                by_role.insert(role, tool);
            }
            Ok(Self {
                limits,
                sandbox,
                tools: by_role,
            })
        })
    }

    /// Limites do worker.
    #[must_use]
    pub const fn limits(&self) -> &DigestLimits {
        &self.limits
    }

    /// Configuração do sandbox.
    #[must_use]
    pub const fn sandbox(&self) -> &SandboxConfig {
        &self.sandbox
    }

    /// Ferramenta pelo papel.
    #[must_use]
    pub fn tool(&self, role: &str) -> Option<&ToolConfig> {
        self.tools.get(role)
    }

    /// Lista determinística de papéis configurados.
    #[must_use]
    pub fn tool_roles(&self) -> Vec<&str> {
        self.tools.keys().map(Box::as_ref).collect()
    }
}

impl fmt::Debug for DigestConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DigestConfig")
            .field("limits", &self.limits)
            .field("sandbox", &self.sandbox)
            .field("tool_roles", &self.tool_roles())
            .finish()
    }
}
