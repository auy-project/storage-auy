//! Digestão de áudio em `Ogg/Opus` e `WebM/Opus` com transcrição acessível opcional.
//!
//! A receita é explícita e sem `Default`: containers, taxa, canais, bitrate, modo `VBR`,
//! duração máxima e política de metadados vêm do composition root. `ffmpeg` e `ffprobe`
//! são papéis de `ToolConfig` executados no sandbox fail-closed do worker; nomes originais
//! nunca entram no workspace nem nos argumentos (entrada fixa `input.bin`).

#![allow(
    clippy::redundant_pub_crate,
    reason = "funções do adaptador formam contrato interno com o módulo privado de digestão"
)]

use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_media::hash_output;
use crate::digest_presentation::{
    AudioContainer, AudioSet, AudioVariant, DigestPlan, MetadataHandling, PlanVariant,
    PresentationMetadata, RecipeExecution, ValidationReport,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

use self::media::{
    audio_output_spec, built_output, encode_container, plan_variant, probe_duration,
};

#[cfg(feature = "digest-ai-transcribe")]
use crate::digest_presentation::{
    BuiltOutput, CaptionFormat, DigestWarning, MediaTrack, TrackKind,
};
mod media;
#[cfg(feature = "digest-ai-transcribe")]
mod transcribe;
#[cfg(feature = "digest-ai-transcribe")]
pub use transcribe::{TranscriptionConfig, TranscriptionPolicy, TranscriptionProvider};

/// Duração máxima absoluta aceita pela receita, em milissegundos (24 h).
const MAX_AUDIO_DURATION_MS: u64 = 86_400_000;

/// Política explícita de metadados do áudio recodificado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioMetadataPolicy {
    /// Remove tags, capa e comentários da origem (`-map_metadata -1`).
    Strip,
    /// Preserva metadados da origem (`-map_metadata 0`); o consumidor decide o que expor.
    Preserve,
}

/// Receita de áudio; todos os campos são explícitos e não há `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioRecipe {
    /// Containers de saída selecionados; pelo menos um, sem duplicatas.
    pub containers: Vec<AudioContainer>,
    /// Taxa de amostragem `Opus`: 8000, 12000, 16000, 24000 ou 48000 Hz.
    pub sample_rate: u32,
    /// Canais: 1 (mono) ou 2 (estéreo).
    pub channels: u8,
    /// Bitrate nominal em kbps, de 6 a 510.
    pub bitrate_kbps: u32,
    /// `true` para `VBR`; `false` para `CBR`.
    pub vbr: bool,
    /// Duração máxima aceita da origem em milissegundos.
    pub max_duration_ms: u64,
    /// Política explícita de metadados; sem valor implícito.
    pub metadata_policy: AudioMetadataPolicy,
    /// Transcrição explícita; `None` desliga transcrição (feature `digest-ai-transcribe`).
    #[cfg(feature = "digest-ai-transcribe")]
    pub transcription: Option<TranscriptionConfig>,
    /// Formatos extras de transcrição além do `WebVTT` obrigatório.
    #[cfg(feature = "digest-ai-transcribe")]
    pub transcript_formats: Vec<CaptionFormat>,
}

impl AudioRecipe {
    /// Política que remove todos os metadados da saída.
    pub const METADATA_STRIP: AudioMetadataPolicy = AudioMetadataPolicy::Strip;
    /// Política que preserva os metadados de origem.
    pub const METADATA_PRESERVE: AudioMetadataPolicy = AudioMetadataPolicy::Preserve;

    /// Constrói e valida a receita explícita.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para container vazio/duplicado, taxa,
    /// canais, bitrate ou duração fora do contrato.
    #[allow(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "construtor explícito espelha os campos públicos; o único bool é o modo VBR"
    )]
    pub fn new(
        containers: &[AudioContainer],
        sample_rate: u32,
        channels: u8,
        bitrate_kbps: u32,
        vbr: bool,
        max_duration_ms: u64,
        metadata_policy: AudioMetadataPolicy,
    ) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.audio.recipe", {
            let recipe = Self {
                containers: containers.to_vec(),
                sample_rate,
                channels,
                bitrate_kbps,
                vbr,
                max_duration_ms,
                metadata_policy,
                #[cfg(feature = "digest-ai-transcribe")]
                transcription: None,
                #[cfg(feature = "digest-ai-transcribe")]
                transcript_formats: Vec::new(),
            };
            validate_recipe(&recipe)?;
            Ok(recipe)
        })
    }
}

#[cfg(feature = "digest-ai-transcribe")]
impl AudioRecipe {
    /// Anexa transcrição explícita; sem chamada, a receita não transcreve.
    #[must_use]
    pub fn with_transcription(mut self, config: TranscriptionConfig) -> Self {
        self.transcription = Some(config);
        self
    }

    /// Solicita formatos extras além do `WebVTT` obrigatório.
    #[must_use]
    pub fn with_transcript_formats(mut self, formats: &[CaptionFormat]) -> Self {
        self.transcript_formats = formats.to_vec();
        self
    }
}

#[cfg(feature = "digest-ai-transcribe")]
struct TranscriptOutputSpec {
    variant: &'static str,
    extension: &'static str,
    file_name: &'static str,
    media_type: &'static str,
    format: CaptionFormat,
    kind: TrackKind,
}

fn validate_recipe(recipe: &AudioRecipe) -> Result<(), DigestError> {
    if recipe.containers.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    let mut seen = Vec::with_capacity(recipe.containers.len());
    for container in &recipe.containers {
        if seen.contains(container) {
            return Err(DigestError::ConfigInvalid);
        }
        seen.push(*container);
    }
    if !matches!(
        recipe.sample_rate,
        8_000 | 12_000 | 16_000 | 24_000 | 48_000
    ) || !matches!(recipe.channels, 1 | 2)
        || !(6..=510).contains(&recipe.bitrate_kbps)
        || recipe.max_duration_ms == 0
        || recipe.max_duration_ms > MAX_AUDIO_DURATION_MS
    {
        return Err(DigestError::ConfigInvalid);
    }
    #[cfg(feature = "digest-ai-transcribe")]
    {
        if let Some(config) = &recipe.transcription {
            config.validate()?;
        } else if !recipe.transcript_formats.is_empty() {
            return Err(DigestError::ConfigInvalid);
        }
    }
    Ok(())
}

pub(crate) fn descriptor(recipe: &AudioRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.audio.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &AudioRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.audio.v1");
    fp.write_u32(1);
    fp.write_u32(u32::try_from(recipe.containers.len()).unwrap_or(u32::MAX));
    for container in &recipe.containers {
        fp.write_str(container_name(*container));
    }
    fp.write_u32(recipe.sample_rate);
    fp.write_u32(u32::from(recipe.channels));
    fp.write_u32(recipe.bitrate_kbps);
    fp.write_u32(u32::from(recipe.vbr));
    fp.write_u64(recipe.max_duration_ms);
    fp.write_str(metadata_policy_name(recipe.metadata_policy));
    #[cfg(feature = "digest-ai-transcribe")]
    {
        match &recipe.transcription {
            Some(config) => {
                fp.write_str("transcribe");
                config.fingerprint(&mut fp);
            }
            None => fp.write_str("no-transcription"),
        }
        fp.write_u32(u32::try_from(recipe.transcript_formats.len()).unwrap_or(u32::MAX));
        for format in &recipe.transcript_formats {
            fp.write_str(caption_format_name(*format));
        }
    }
    RecipeDescriptor {
        id: "audio",
        version: 1,
        spec: fp.finish(),
    }
}

pub(crate) fn plan_variants(
    recipe: &AudioRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.audio.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &AudioRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    validate_recipe(recipe)?;
    let mut planned = Vec::new();
    for container in &recipe.containers {
        let spec = audio_output_spec(*container);
        planned.push(plan_variant(spec.variant, spec.extension, spec.media_type)?);
    }
    #[cfg(feature = "digest-ai-transcribe")]
    if recipe.transcription.is_some() {
        for format in transcript_formats(recipe) {
            let spec = transcript_output_spec(format);
            planned.push(plan_variant(spec.variant, spec.extension, spec.media_type)?);
        }
    }
    let count = u32::try_from(planned.len()).unwrap_or(u32::MAX);
    if count > limits.max_outputs() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(planned)
}

pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &AudioRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.audio.execute", {
        execute_inner(worker, recipe, plan, workspace).await
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "orquestração sequencial de probe, encode, transcrição e metadados puros"
)]
async fn execute_inner(
    worker: &DigestWorker,
    recipe: &AudioRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    validate_recipe(recipe)?;
    if plan.recipe_id() != "audio" {
        return Err(DigestError::ConfigInvalid);
    }
    let duration_ms = probe_duration(worker, workspace).await?;
    if duration_ms == 0 {
        return Err(DigestError::InputInvalid);
    }
    if duration_ms > recipe.max_duration_ms {
        return Err(DigestError::LimitExceeded);
    }
    let mut outputs = Vec::new();
    let mut variants = Vec::new();
    for container in &recipe.containers {
        let spec = audio_output_spec(*container);
        encode_container(worker, recipe, workspace, &spec).await?;
        let (bytes, digest) = hash_output(workspace, spec.file_name).await?;
        if bytes == 0 {
            return Err(DigestError::ValidationFailed);
        }
        variants.push(AudioVariant {
            variant: spec.variant.into(),
            container: *container,
            bytes,
            digest,
            sample_rate: recipe.sample_rate,
            channels: recipe.channels,
            bitrate_kbps: recipe.bitrate_kbps,
        });
        outputs.push(built_output(
            spec.variant,
            spec.extension,
            spec.file_name,
            spec.media_type,
        )?);
    }
    #[allow(
        unused_mut,
        reason = "mutado somente com a feature digest-ai-transcribe"
    )]
    let mut warnings = Vec::new();
    #[allow(
        unused_mut,
        reason = "mutado somente com a feature digest-ai-transcribe"
    )]
    let mut tracks = Vec::new();
    #[cfg(feature = "digest-ai-transcribe")]
    {
        let (extra_outputs, extra_tracks, extra_warnings) =
            run_transcription(worker, recipe, duration_ms, workspace).await?;
        outputs.extend(extra_outputs);
        tracks.extend(extra_tracks);
        warnings.extend(extra_warnings);
    }
    Ok(RecipeExecution {
        outputs,
        presentation: PresentationMetadata::Audio(AudioSet {
            duration_ms,
            metadata_handling: match recipe.metadata_policy {
                AudioMetadataPolicy::Strip => MetadataHandling::Stripped,
                AudioMetadataPolicy::Preserve => MetadataHandling::Preserved,
            },
            variants,
            tracks,
        }),
        validation: ValidationReport::unverified(
            "codec e container de áudio sem validador independente configurado",
        ),
        warnings,
    })
}

#[cfg(feature = "digest-ai-transcribe")]
async fn run_transcription(
    worker: &DigestWorker,
    recipe: &AudioRecipe,
    duration_ms: u64,
    workspace: &Workspace,
) -> Result<(Vec<BuiltOutput>, Vec<MediaTrack>, Vec<DigestWarning>), DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.audio.transcribe", {
        run_transcription_inner(worker, recipe, duration_ms, workspace).await
    })
}

#[cfg(feature = "digest-ai-transcribe")]
async fn run_transcription_inner(
    worker: &DigestWorker,
    recipe: &AudioRecipe,
    duration_ms: u64,
    workspace: &Workspace,
) -> Result<(Vec<BuiltOutput>, Vec<MediaTrack>, Vec<DigestWarning>), DigestError> {
    let Some(config) = &recipe.transcription else {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    };
    let formats = transcript_formats(recipe);
    match transcribe::run(worker, config, &formats, duration_ms, workspace).await {
        Ok(files) => {
            let mut outputs = Vec::with_capacity(files.len());
            let mut tracks = Vec::with_capacity(files.len());
            for file in files {
                let (output, track) = transcript_file(workspace, config, file)?;
                outputs.push(output);
                tracks.push(track);
            }
            Ok((outputs, tracks, Vec::new()))
        }
        Err(DigestError::TranscriptionFailed) => match config.policy {
            TranscriptionPolicy::Require => Err(DigestError::TranscriptionFailed),
            TranscriptionPolicy::BestEffort => Ok((
                Vec::new(),
                Vec::new(),
                vec![DigestWarning {
                    code: "digest.transcription_failed",
                }],
            )),
        },
        Err(error) => Err(error),
    }
}

#[cfg(feature = "digest-ai-transcribe")]
fn transcript_file(
    workspace: &Workspace,
    config: &TranscriptionConfig,
    file: transcribe::TranscriptFile,
) -> Result<(BuiltOutput, MediaTrack), DigestError> {
    let spec = transcript_output_spec(file.format);
    workspace.write_output(spec.file_name, &file.bytes)?;
    let output = built_output(
        spec.variant,
        spec.extension,
        spec.file_name,
        spec.media_type,
    )?;
    let track = MediaTrack {
        variant: spec.variant.into(),
        kind: spec.kind,
        language: config.language.clone(),
        label: config.label.clone(),
        format: spec.format,
    };
    Ok((output, track))
}

#[cfg(feature = "digest-ai-transcribe")]
fn transcript_formats(recipe: &AudioRecipe) -> Vec<CaptionFormat> {
    let mut formats = vec![CaptionFormat::Vtt];
    for format in &recipe.transcript_formats {
        if *format != CaptionFormat::Vtt && !formats.contains(format) {
            formats.push(*format);
        }
    }
    formats
}

#[cfg(feature = "digest-ai-transcribe")]
fn transcript_output_spec(format: CaptionFormat) -> TranscriptOutputSpec {
    match format {
        CaptionFormat::Vtt => TranscriptOutputSpec {
            variant: "transcript-vtt",
            extension: "vtt",
            file_name: "transcript.vtt",
            media_type: "text/vtt",
            format: CaptionFormat::Vtt,
            kind: TrackKind::Captions,
        },
        CaptionFormat::Srt => TranscriptOutputSpec {
            variant: "transcript-srt",
            extension: "srt",
            file_name: "transcript.srt",
            media_type: "application/x-subrip",
            format: CaptionFormat::Srt,
            kind: TrackKind::Subtitles,
        },
        CaptionFormat::Text => TranscriptOutputSpec {
            variant: "transcript-text",
            extension: "txt",
            file_name: "transcript.txt",
            media_type: "text/plain",
            format: CaptionFormat::Text,
            kind: TrackKind::Transcript,
        },
        CaptionFormat::Markdown => TranscriptOutputSpec {
            variant: "transcript-markdown",
            extension: "md",
            file_name: "transcript.md",
            media_type: "text/markdown",
            format: CaptionFormat::Markdown,
            kind: TrackKind::Transcript,
        },
    }
}

fn container_name(container: AudioContainer) -> &'static str {
    match container {
        AudioContainer::OggOpus => "ogg-opus",
        AudioContainer::WebmOpus => "webm-opus",
    }
}

fn metadata_policy_name(policy: AudioMetadataPolicy) -> &'static str {
    match policy {
        AudioMetadataPolicy::Strip => "strip",
        AudioMetadataPolicy::Preserve => "preserve",
    }
}

#[cfg(feature = "digest-ai-transcribe")]
fn caption_format_name(format: CaptionFormat) -> &'static str {
    match format {
        CaptionFormat::Vtt => "vtt",
        CaptionFormat::Srt => "srt",
        CaptionFormat::Text => "text",
        CaptionFormat::Markdown => "markdown",
    }
}
