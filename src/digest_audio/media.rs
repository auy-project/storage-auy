//! Execução de ferramentas de mídia: probe de duração, encode `Opus` e hash de saída.
//!
//! Todos os argumentos são fixos ou derivados de campos validados da receita; a entrada é
//! sempre o nome relativo `input.bin` e as saídas usam nomes fixos internos do workspace.

use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::fs::File;
use tokio::io::AsyncReadExt;

use crate::contract::{MediaType, Sha256};
use crate::digest_error::DigestError;
use crate::digest_presentation::{AudioContainer, BuiltOutput, PlanVariant};
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

/// Argumentos fixos do `ffprobe`; a entrada é sempre o nome relativo `input.bin`.
const FFPROBE_ARGS: &[&str] = &[
    "-v",
    "error",
    "-show_entries",
    "format=duration",
    "-of",
    "default=noprint_wrappers=1:nokey=1",
    "input.bin",
];

/// Descrição fixa de uma variante de áudio; nomes nunca vêm da origem.
pub(super) struct AudioOutputSpec {
    pub(super) variant: &'static str,
    pub(super) extension: &'static str,
    pub(super) file_name: &'static str,
    pub(super) media_type: &'static str,
    pub(super) ffmpeg_format: &'static str,
}

/// Mapeia o container declarado para a variante, extensão e tipo de mídia canônicos.
pub(super) fn audio_output_spec(container: AudioContainer) -> AudioOutputSpec {
    match container {
        AudioContainer::OggOpus => AudioOutputSpec {
            variant: "ogg-opus",
            extension: "opus",
            file_name: "audio_ogg_opus.opus",
            media_type: "audio/ogg",
            ffmpeg_format: "ogg",
        },
        AudioContainer::WebmOpus => AudioOutputSpec {
            variant: "webm-opus",
            extension: "webm",
            file_name: "audio_webm_opus.webm",
            media_type: "audio/webm",
            ffmpeg_format: "webm",
        },
    }
}

/// Executa `ffprobe` no sandbox e devolve a duração em milissegundos.
pub(super) async fn probe_duration(
    worker: &DigestWorker,
    workspace: &Workspace,
) -> Result<u64, DigestError> {
    if worker.config().tool("ffprobe").is_none() {
        return Err(DigestError::UnsupportedInput);
    }
    let output = worker
        .run_tool(workspace, "ffprobe", FFPROBE_ARGS)
        .await
        .map_err(|error| match error {
            DigestError::ToolFailed => DigestError::InputInvalid,
            other => other,
        })?;
    if output.truncated {
        return Err(DigestError::InputInvalid);
    }
    parse_duration_ms(&output.stdout)
}

fn parse_duration_ms(bytes: &[u8]) -> Result<u64, DigestError> {
    let text = std::str::from_utf8(bytes).map_err(|_| DigestError::InputInvalid)?;
    let trimmed = text.trim();
    let (whole_text, frac_text) = match trimmed.split_once('.') {
        Some((whole, frac)) => (whole, Some(frac)),
        None => (trimmed, None),
    };
    if !whole_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::InputInvalid);
    }
    let whole = whole_text
        .parse::<u64>()
        .map_err(|_| DigestError::InputInvalid)?;
    let (millis, round_up) = match frac_text {
        Some(frac) => parse_fraction_ms(frac)?,
        None => (0, false),
    };
    let mut total = whole
        .checked_mul(1_000)
        .and_then(|value| value.checked_add(millis))
        .ok_or(DigestError::InputInvalid)?;
    if round_up {
        total = total.checked_add(1).ok_or(DigestError::InputInvalid)?;
    }
    Ok(total)
}

fn parse_fraction_ms(frac: &str) -> Result<(u64, bool), DigestError> {
    if frac.is_empty() || !frac.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::InputInvalid);
    }
    let mut millis = 0_u64;
    let mut digits = 0_u32;
    let mut round_up = false;
    for byte in frac.bytes() {
        let digit = u64::from(byte.checked_sub(b'0').ok_or(DigestError::InputInvalid)?);
        if digits < 3 {
            millis = millis
                .checked_mul(10)
                .and_then(|value| value.checked_add(digit))
                .ok_or(DigestError::InputInvalid)?;
            digits = digits.saturating_add(1);
        } else if digit != 0 {
            round_up = true;
        }
    }
    while digits < 3 {
        millis = millis.checked_mul(10).ok_or(DigestError::InputInvalid)?;
        digits = digits.saturating_add(1);
    }
    Ok((millis, round_up))
}

/// Recodifica `input.bin` para o container da variante com argumentos fixos.
pub(super) async fn encode_container(
    worker: &DigestWorker,
    recipe: &super::AudioRecipe,
    workspace: &Workspace,
    spec: &AudioOutputSpec,
) -> Result<(), DigestError> {
    if worker.config().tool("ffmpeg").is_none() {
        return Err(DigestError::UnsupportedInput);
    }
    let vbr = if recipe.vbr { "on" } else { "off" };
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        "input.bin".into(),
        "-vn".into(),
        "-map_metadata".into(),
        metadata_policy_arg(recipe.metadata_policy).into(),
        "-c:a".into(),
        "libopus".into(),
        "-ar".into(),
        recipe.sample_rate.to_string(),
        "-ac".into(),
        recipe.channels.to_string(),
        "-b:a".into(),
        format!("{kbps}k", kbps = recipe.bitrate_kbps),
        "-vbr".into(),
        vbr.into(),
        "-f".into(),
        spec.ffmpeg_format.into(),
        spec.file_name.into(),
    ];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    worker.run_tool(workspace, "ffmpeg", &refs).await?;
    Ok(())
}

fn metadata_policy_arg(policy: super::AudioMetadataPolicy) -> &'static str {
    match policy {
        super::AudioMetadataPolicy::Strip => "-1",
        super::AudioMetadataPolicy::Preserve => "0",
    }
}

/// Calcula tamanho e SHA-256 do arquivo de saída sem confiar no stdout da ferramenta.
pub(super) async fn hash_output(
    workspace: &Workspace,
    file_name: &str,
) -> Result<(u64, Sha256), DigestError> {
    let mut file = File::from_std(workspace.open_output(file_name)?);
    let mut hasher = Sha256Hasher::new();
    let mut buffer = vec![0_u8; 65_536];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer).await.map_err(DigestError::io)?;
        if read == 0 {
            break;
        }
        let Some(chunk) = buffer.get(..read) else {
            break;
        };
        let len = u64::try_from(chunk.len()).map_err(|_| DigestError::LimitExceeded)?;
        total = total.checked_add(len).ok_or(DigestError::LimitExceeded)?;
        hasher.update(chunk);
    }
    let digest: [u8; 32] = hasher.finalize().into();
    Ok((total, Sha256::from_bytes(digest)))
}

/// Monta o descritor de saída publicado pelo worker com tipo de mídia validado.
pub(super) fn built_output(
    variant: &str,
    extension: &str,
    file_name: &str,
    media_type: &str,
) -> Result<BuiltOutput, DigestError> {
    let media_type = MediaType::try_new(media_type).map_err(|_| DigestError::ConfigInvalid)?;
    Ok(BuiltOutput {
        variant: variant.into(),
        extension: extension.into(),
        file_name: file_name.into(),
        media_type,
    })
}

/// Monta uma variante planejada com tipo de mídia validado.
pub(super) fn plan_variant(
    variant: &str,
    extension: &str,
    media_type: &str,
) -> Result<PlanVariant, DigestError> {
    let media_type = MediaType::try_new(media_type).map_err(|_| DigestError::ConfigInvalid)?;
    Ok(PlanVariant {
        variant: variant.into(),
        extension: extension.into(),
        media_type,
    })
}
