//! Execução de ferramentas de vídeo: probe, encode AV1/H.264, poster e hash.
//!
//! Todos os argumentos são fixos ou derivados de campos validados da receita; a entrada é
//! sempre o nome relativo `input.bin` e as saídas usam nomes fixos internos do workspace.

use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::fs::File;
use tokio::io::AsyncReadExt;

use super::{VideoProfile, VideoRecipe};
use crate::contract::{MediaType, Sha256};
use crate::digest_error::DigestError;
use crate::digest_presentation::{BuiltOutput, PlanVariant};
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

/// Nome fixo do poster no workspace.
pub(super) const POSTER_FILE: &str = "poster.jpg";
/// Variante estável do poster.
pub(super) const POSTER_VARIANT: &str = "poster";
/// Nome fixo do sidecar de legendas no workspace.
pub(super) const CAPTIONS_FILE: &str = "captions.vtt";
/// Variante estável das legendas.
pub(super) const CAPTIONS_VARIANT: &str = "captions";

const FFPROBE_ARGS: &[&str] = &[
    "-v",
    "error",
    "-select_streams",
    "v:0",
    "-show_entries",
    "format=duration:stream=codec_name,width,height,avg_frame_rate",
    "-of",
    "default=noprint_wrappers=1",
    "input.bin",
];

const AV1_ENCODER: &str = "libsvtav1";
const H264_ENCODER: &str = "libx264";
const OPUS_ENCODER: &str = "libopus";
const AAC_ENCODER: &str = "aac";

/// Dados observados do probe mínimo de vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SourceProbe {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) duration_ms: u64,
    pub(super) fps_num: u64,
    pub(super) fps_den: u64,
}

/// Descrição fixa de uma variante de vídeo; nomes nunca vêm da origem.
pub(super) struct VideoOutputSpec {
    pub(super) variant: &'static str,
    pub(super) extension: &'static str,
    pub(super) file_name: &'static str,
    pub(super) media_type: &'static str,
    pub(super) ffmpeg_format: &'static str,
}

/// Mapeia o perfil declarado para variante, extensão, arquivo e tipo de mídia canônicos.
pub(super) fn video_output_spec(profile: VideoProfile) -> VideoOutputSpec {
    match profile {
        VideoProfile::WebmAv1Opus => VideoOutputSpec {
            variant: "webm-av1-opus",
            extension: "webm",
            file_name: "video_av1.webm",
            media_type: "video/webm",
            ffmpeg_format: "webm",
        },
        VideoProfile::Mp4H264Aac => VideoOutputSpec {
            variant: "mp4-h264-aac",
            extension: "mp4",
            file_name: "video_h264.mp4",
            media_type: "video/mp4",
            ffmpeg_format: "mp4",
        },
    }
}

/// Executa `ffprobe` no sandbox e devolve dimensões, duração e taxa de quadros.
pub(super) async fn probe_source(
    worker: &DigestWorker,
    workspace: &Workspace,
) -> Result<SourceProbe, DigestError> {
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
    parse_probe(&output.stdout)
}

fn parse_probe(bytes: &[u8]) -> Result<SourceProbe, DigestError> {
    let text = std::str::from_utf8(bytes).map_err(|_| DigestError::InputInvalid)?;
    let mut codec: Option<&str> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut duration_ms: Option<u64> = None;
    let mut frame_rate: Option<(u64, u64)> = None;
    for line in text.lines() {
        let Some((key, raw_value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = raw_value.trim();
        match key.trim() {
            "codec_name" => codec = Some(value),
            "width" => width = Some(parse_u32(value)?),
            "height" => height = Some(parse_u32(value)?),
            "duration" => duration_ms = Some(parse_decimal_millis(value)?),
            "avg_frame_rate" => frame_rate = Some(parse_frame_rate(value)?),
            _ => {}
        }
    }
    let codec = codec.ok_or(DigestError::InputInvalid)?;
    if !codec_allowed(codec) {
        return Err(DigestError::InputInvalid);
    }
    let width = width.ok_or(DigestError::InputInvalid)?;
    let height = height.ok_or(DigestError::InputInvalid)?;
    if width < 2 || height < 2 {
        return Err(DigestError::InputInvalid);
    }
    let duration_ms = duration_ms.ok_or(DigestError::InputInvalid)?;
    if duration_ms == 0 {
        return Err(DigestError::InputInvalid);
    }
    let (fps_num, fps_den) = frame_rate.ok_or(DigestError::InputInvalid)?;
    Ok(SourceProbe {
        width,
        height,
        duration_ms,
        fps_num,
        fps_den,
    })
}

fn parse_u32(raw: &str) -> Result<u32, DigestError> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::InputInvalid);
    }
    raw.parse::<u32>().map_err(|_| DigestError::InputInvalid)
}

fn parse_frame_rate(raw: &str) -> Result<(u64, u64), DigestError> {
    let (num_raw, den_raw) = raw.split_once('/').ok_or(DigestError::InputInvalid)?;
    let num = parse_u64(num_raw)?;
    let den = parse_u64(den_raw)?;
    if num == 0 || den == 0 {
        return Err(DigestError::InputInvalid);
    }
    Ok((num, den))
}

fn parse_u64(raw: &str) -> Result<u64, DigestError> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::InputInvalid);
    }
    raw.parse::<u64>().map_err(|_| DigestError::InputInvalid)
}

fn parse_decimal_millis(raw: &str) -> Result<u64, DigestError> {
    if raw.is_empty() || raw.starts_with('-') || raw.starts_with('+') {
        return Err(DigestError::InputInvalid);
    }
    let (whole_text, frac_text) = raw
        .split_once('.')
        .map_or((raw, None), |(whole, fraction)| (whole, Some(fraction)));
    if whole_text.is_empty() || !whole_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DigestError::InputInvalid);
    }
    if let Some(fraction) = frac_text
        && (fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err(DigestError::InputInvalid);
    }
    let whole = whole_text
        .parse::<u64>()
        .map_err(|_| DigestError::InputInvalid)?;
    let mut millis = 0_u64;
    let mut digits = 0_u32;
    let mut round_up = false;
    for byte in frac_text.unwrap_or("").bytes() {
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
    let mut total = whole
        .checked_mul(1_000)
        .and_then(|value| value.checked_add(millis))
        .ok_or(DigestError::InputInvalid)?;
    if round_up {
        total = total.checked_add(1).ok_or(DigestError::InputInvalid)?;
    }
    Ok(total)
}

fn codec_allowed(codec: &str) -> bool {
    matches!(
        codec,
        "h264"
            | "hevc"
            | "vp8"
            | "vp9"
            | "av1"
            | "mpeg4"
            | "mpeg2video"
            | "theora"
            | "prores"
            | "mjpeg"
            | "ffv1"
            | "vc1"
            | "wmv3"
    )
}

/// Estima o total de quadros a partir de duração e `avg_frame_rate` (arredonda para cima).
pub(super) fn frames_estimate(probe: &SourceProbe) -> Result<u64, DigestError> {
    let numerator = u128::from(probe.fps_num)
        .checked_mul(u128::from(probe.duration_ms))
        .ok_or(DigestError::LimitExceeded)?;
    let denominator = u128::from(probe.fps_den)
        .checked_mul(1_000)
        .ok_or(DigestError::LimitExceeded)?;
    if denominator == 0 {
        return Err(DigestError::InputInvalid);
    }
    let rounded_den = denominator
        .checked_sub(1)
        .ok_or(DigestError::LimitExceeded)?;
    let ceiling = numerator
        .checked_add(rounded_den)
        .ok_or(DigestError::LimitExceeded)?
        .checked_div(denominator)
        .ok_or(DigestError::LimitExceeded)?;
    u64::try_from(ceiling).map_err(|_| DigestError::LimitExceeded)
}

/// Calcula dimensões de saída contidas nos tetos, sem upscale e com lados pares (`yuv420p`).
pub(super) fn target_dimensions(
    probe: &SourceProbe,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32), DigestError> {
    let source_width = u64::from(probe.width);
    let source_height = u64::from(probe.height);
    let cap_width = u64::from(max_width);
    let cap_height = u64::from(max_height);
    if source_width < 2 || source_height < 2 || cap_width < 2 || cap_height < 2 {
        return Err(DigestError::InputInvalid);
    }
    let (width, height) = if source_width <= cap_width && source_height <= cap_height {
        (source_width, source_height)
    } else {
        let height_at_cap_width = source_height
            .checked_mul(cap_width)
            .ok_or(DigestError::LimitExceeded)?
            .checked_div(source_width)
            .ok_or(DigestError::LimitExceeded)?;
        if height_at_cap_width <= cap_height {
            (cap_width, height_at_cap_width)
        } else {
            let width_at_cap_height = source_width
                .checked_mul(cap_height)
                .ok_or(DigestError::LimitExceeded)?
                .checked_div(source_height)
                .ok_or(DigestError::LimitExceeded)?;
            (width_at_cap_height, cap_height)
        }
    };
    let width = even_floor(width).min(source_width).min(cap_width);
    let height = even_floor(height).min(source_height).min(cap_height);
    if width < 2 || height < 2 {
        return Err(DigestError::InputInvalid);
    }
    Ok((
        u32::try_from(width).map_err(|_| DigestError::LimitExceeded)?,
        u32::try_from(height).map_err(|_| DigestError::LimitExceeded)?,
    ))
}

fn even_floor(value: u64) -> u64 {
    value
        .checked_div(2)
        .and_then(|half| half.checked_mul(2))
        .map_or(2, |even| even.max(2))
}

/// Recodifica `input.bin` para o perfil declarado com argumentos fixos (sem GPU).
pub(super) async fn encode_video(
    worker: &DigestWorker,
    recipe: &VideoRecipe,
    workspace: &Workspace,
    profile: VideoProfile,
    target: (u32, u32),
) -> Result<(), DigestError> {
    if worker.config().tool("ffmpeg").is_none() {
        return Err(DigestError::UnsupportedInput);
    }
    let spec = video_output_spec(profile);
    let scale = format!("scale={}:{}:flags=lanczos", target.0, target.1);
    let crf = recipe.crf().to_string();
    let audio_bitrate = format!("{}k", recipe.audio_bitrate_kbps());
    let metadata = if recipe.strip_metadata() { "-1" } else { "0" };
    let (video_encoder, audio_encoder) = match profile {
        VideoProfile::WebmAv1Opus => (AV1_ENCODER, OPUS_ENCODER),
        VideoProfile::Mp4H264Aac => (H264_ENCODER, AAC_ENCODER),
    };
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        "input.bin".into(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0?".into(),
        "-map_metadata".into(),
        metadata.into(),
        "-vf".into(),
        scale,
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:v".into(),
        video_encoder.into(),
        "-crf".into(),
        crf,
    ];
    if profile == VideoProfile::WebmAv1Opus {
        args.push("-preset".into());
        args.push("12".into());
    }
    args.extend([
        "-c:a".into(),
        audio_encoder.into(),
        "-b:a".into(),
        audio_bitrate,
    ]);
    if profile == VideoProfile::Mp4H264Aac {
        args.push("-movflags".into());
        args.push("+faststart".into());
    }
    args.push("-f".into());
    args.push(spec.ffmpeg_format.into());
    args.push(spec.file_name.into());
    run_ffmpeg(worker, workspace, &args).await
}

/// Gera `poster.jpg` a partir do primeiro quadro, sempre removendo metadados.
pub(super) async fn encode_poster(
    worker: &DigestWorker,
    workspace: &Workspace,
    target: (u32, u32),
) -> Result<(), DigestError> {
    if worker.config().tool("ffmpeg").is_none() {
        return Err(DigestError::UnsupportedInput);
    }
    let scale = format!("scale={}:{}:flags=lanczos", target.0, target.1);
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-i".into(),
        "input.bin".into(),
        "-map".into(),
        "0:v:0".into(),
        "-map_metadata".into(),
        "-1".into(),
        "-vf".into(),
        scale,
        "-frames:v".into(),
        "1".into(),
        "-q:v".into(),
        "4".into(),
        "-f".into(),
        "image2".into(),
        "-update".into(),
        "1".into(),
        POSTER_FILE.into(),
    ];
    run_ffmpeg(worker, workspace, &args).await
}

async fn run_ffmpeg(
    worker: &DigestWorker,
    workspace: &Workspace,
    args: &[String],
) -> Result<(), DigestError> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    worker.run_tool(workspace, "ffmpeg", &refs).await?;
    Ok(())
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
