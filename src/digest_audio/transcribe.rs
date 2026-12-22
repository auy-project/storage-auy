//! Transcrição opcional via ferramenta externa explícita, `WebVTT` sanitizado e limites.
//!
//! O crate não abre rede nem guarda credenciais: o provider é um papel de `ToolConfig`
//! configurado pelo composition root, executado no mesmo sandbox fail-closed das ferramentas
//! de mídia. Texto do provider é dado não confiável: é limitado, tem controles removidos e
//! caracteres ativos escapados antes de virar `WebVTT`/`SRT`/texto/`Markdown`.

use commons_auy::auy_trace_result;
use zeroize::Zeroize;

use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::CaptionFormat;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

use self::vtt::{Cue, parse_cues, render};

mod vtt;

/// Limite máximo absoluto de caracteres de transcrição aceitos pela receita.
const MAX_TRANSCRIPT_CHARS: u32 = 8_000;

/// Política de falha do provider de transcrição.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptionPolicy {
    /// Falha o job com [`DigestError::TranscriptionFailed`] se o provider falhar.
    Require,
    /// Registra o aviso `digest.transcription_failed` e entrega o áudio sem transcrição.
    BestEffort,
}

/// Provider concreto de transcrição; sem cliente de rede embutido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptionProvider {
    /// Ferramenta externa configurada em `ToolConfig` com este papel.
    Command {
        /// Papel estável da ferramenta (ex.: `transcribe`).
        role: Box<str>,
    },
}

/// Configuração explícita de transcrição; sem credenciais e sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptionConfig {
    /// Política de falha aplicada pelo adaptador de áudio.
    pub policy: TranscriptionPolicy,
    /// Provider concreto executado no sandbox.
    pub provider: TranscriptionProvider,
    /// Idioma no formato `BCP-47` simplificado (ex.: `pt-BR`).
    pub language: Box<str>,
    /// Rótulo exibível em texto puro; o consumidor escapa no HTML.
    pub label: Box<str>,
    /// Limite de caracteres do texto transcrito, de 1 a 8000.
    pub max_chars: u32,
}

impl TranscriptionConfig {
    /// Valida e constrói a configuração explícita.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para idioma, rótulo, papel ou limite inválidos.
    pub fn new(
        policy: TranscriptionPolicy,
        provider: TranscriptionProvider,
        language: &str,
        label: &str,
        max_chars: u32,
    ) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.transcription.config", {
            let config = Self {
                policy,
                provider,
                language: language.into(),
                label: label.into(),
                max_chars,
            };
            config.validate()?;
            Ok(config)
        })
    }

    pub(super) fn validate(&self) -> Result<(), DigestError> {
        auy_trace_result!(
            internal,
            "storage",
            "storage.digest.transcription.validate",
            {
                let role = match &self.provider {
                    TranscriptionProvider::Command { role } => role,
                };
                let valid = valid_language(&self.language)
                    && valid_label(&self.label)
                    && valid_role(role)
                    && (1..=MAX_TRANSCRIPT_CHARS).contains(&self.max_chars);
                if valid {
                    Ok(())
                } else {
                    Err(DigestError::ConfigInvalid)
                }
            }
        )
    }

    pub(super) fn fingerprint(&self, fp: &mut Fingerprint) {
        fp.write_str(policy_name(self.policy));
        match &self.provider {
            TranscriptionProvider::Command { role } => {
                fp.write_str("command");
                fp.write_str(role);
            }
        }
        fp.write_str(&self.language);
        fp.write_str(&self.label);
        fp.write_u32(self.max_chars);
    }
}

/// Arquivo de transcrição gerado em memória; o chamador grava com nome fixo no workspace.
pub(super) struct TranscriptFile {
    pub(super) format: CaptionFormat,
    pub(super) bytes: Vec<u8>,
}

/// Executa o provider configurado e devolve as representações sanitizadas pedidas.
pub(super) async fn run(
    worker: &DigestWorker,
    config: &TranscriptionConfig,
    formats: &[CaptionFormat],
    duration_ms: u64,
    workspace: &Workspace,
) -> Result<Vec<TranscriptFile>, DigestError> {
    traced_async!(internal, "storage", "storage.digest.transcribe", {
        config.validate()?;
        let role = match &config.provider {
            TranscriptionProvider::Command { role } => role,
        };
        if worker.config().tool(role).is_none() {
            return Err(DigestError::TranscriptionFailed);
        }
        let language: &str = &config.language;
        let args = ["--input", "input.bin", "--language", language];
        let mut output = worker
            .run_tool(workspace, role, &args)
            .await
            .map_err(map_provider_error)?;
        if output.truncated {
            return Err(DigestError::TranscriptionFailed);
        }
        let cues: Vec<Cue> = {
            let raw = std::str::from_utf8(&output.stdout)
                .map_err(|_| DigestError::TranscriptionFailed)?;
            parse_cues(raw, duration_ms, config.max_chars)?
        };
        output.stdout.zeroize();
        let mut files = Vec::with_capacity(formats.len());
        for format in formats {
            files.push(TranscriptFile {
                format: *format,
                bytes: render(*format, &cues).into_bytes(),
            });
        }
        Ok(files)
    })
}

fn map_provider_error(error: DigestError) -> DigestError {
    match error {
        DigestError::ToolFailed
        | DigestError::ToolTimeout
        | DigestError::ToolVersionMismatch
        | DigestError::LimitExceeded
        | DigestError::InputInvalid
        | DigestError::TranscriptionFailed => DigestError::TranscriptionFailed,
        other => other,
    }
}

fn policy_name(policy: TranscriptionPolicy) -> &'static str {
    match policy {
        TranscriptionPolicy::Require => "require",
        TranscriptionPolicy::BestEffort => "best-effort",
    }
}

fn valid_language(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 35 {
        return false;
    }
    let mut segments = raw.split('-');
    let Some(first) = segments.next() else {
        return false;
    };
    if !(2..=3).contains(&first.len()) || !first.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return false;
    }
    for segment in segments {
        if segment.is_empty()
            || segment.len() > 8
            || !segment.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return false;
        }
    }
    true
}

fn valid_label(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && !raw.trim().is_empty()
        && !raw.chars().any(char::is_control)
}

fn valid_role(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}
