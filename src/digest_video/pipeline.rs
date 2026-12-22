//! Orquestração da execução de vídeo: limites, probe, perfis, poster e legendas.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno chamado por digest_video; execute é reexportado internamente"
)]

use crate::digest_error::DigestError;
use crate::digest_media::hash_output;
use crate::digest_presentation::{
    CaptionFormat, DigestPlan, MediaTrack, MetadataHandling, PresentationMetadata, RecipeExecution,
    TrackKind, ValidationReport, VideoSet, VideoVariant,
};
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

use super::media::{
    CAPTIONS_FILE, CAPTIONS_VARIANT, POSTER_FILE, POSTER_VARIANT, SourceProbe, built_output,
    encode_poster, encode_video, frames_estimate, probe_source, target_dimensions,
    video_output_spec,
};
use super::recipe::{RECIPE_ID, SubtitlePolicy, VideoRecipe, validate_recipe};
use super::subtitles::sanitize_vtt;

pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &VideoRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.video.execute", {
        execute_inner(worker, recipe, plan, workspace).await
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "orquestração sequencial de limite, probe, perfis, poster, legendas e metadados puros"
)]
async fn execute_inner(
    worker: &DigestWorker,
    recipe: &VideoRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    validate_recipe(recipe)?;
    if plan.recipe_id() != RECIPE_ID {
        return Err(DigestError::ConfigInvalid);
    }
    if matches!(
        recipe.subtitle_policy(),
        SubtitlePolicy::RequireTranscription { .. }
    ) {
        return Err(DigestError::UnsupportedInput);
    }
    let input_size = workspace.input_size()?;
    if input_size == 0 {
        return Err(DigestError::InputInvalid);
    }
    if input_size > recipe.max_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    let probe = probe_source(worker, workspace).await?;
    validate_probe(&probe, recipe)?;
    let (target_width, target_height) =
        target_dimensions(&probe, recipe.max_width(), recipe.max_height())?;
    if recipe.poster() {
        let poster_pixels = u64::from(target_width)
            .checked_mul(u64::from(target_height))
            .ok_or(DigestError::LimitExceeded)?;
        if poster_pixels > recipe.poster_max_pixels() {
            return Err(DigestError::LimitExceeded);
        }
    }
    let limits = worker.config().limits();
    let mut outputs = Vec::new();
    let mut variants = Vec::new();
    for profile in recipe.profiles() {
        let spec = video_output_spec(*profile);
        encode_video(
            worker,
            recipe,
            workspace,
            *profile,
            (target_width, target_height),
        )
        .await?;
        let (bytes, digest) = hash_output(workspace, spec.file_name).await?;
        if bytes == 0 {
            return Err(DigestError::ValidationFailed);
        }
        if bytes > limits.max_output_bytes() {
            return Err(DigestError::LimitExceeded);
        }
        variants.push(VideoVariant {
            variant: spec.variant.into(),
            container: profile.container(),
            width: target_width,
            height: target_height,
            duration_ms: probe.duration_ms,
            bytes,
            digest,
        });
        outputs.push(built_output(
            spec.variant,
            spec.extension,
            spec.file_name,
            spec.media_type,
        )?);
    }
    let mut poster_variant: Option<Box<str>> = None;
    if recipe.poster() {
        encode_poster(worker, workspace, (target_width, target_height)).await?;
        let (bytes, _poster_digest) = hash_output(workspace, POSTER_FILE).await?;
        if bytes == 0 {
            return Err(DigestError::ValidationFailed);
        }
        if bytes > limits.max_output_bytes() {
            return Err(DigestError::LimitExceeded);
        }
        poster_variant = Some(POSTER_VARIANT.into());
        outputs.push(built_output(
            POSTER_VARIANT,
            "jpg",
            POSTER_FILE,
            "image/jpeg",
        )?);
    }
    let mut tracks = Vec::new();
    if let SubtitlePolicy::NormalizeVtt {
        language,
        label,
        vtt,
    } = recipe.subtitle_policy()
    {
        let sanitized = sanitize_vtt(vtt)?;
        workspace.write_output(CAPTIONS_FILE, sanitized.as_bytes())?;
        outputs.push(built_output(
            CAPTIONS_VARIANT,
            "vtt",
            CAPTIONS_FILE,
            "text/vtt",
        )?);
        tracks.push(MediaTrack {
            variant: CAPTIONS_VARIANT.into(),
            kind: TrackKind::Captions,
            language: language.clone(),
            label: label.clone(),
            format: CaptionFormat::Vtt,
        });
    }
    Ok(RecipeExecution {
        outputs,
        presentation: PresentationMetadata::Video(VideoSet {
            source_width: probe.width,
            source_height: probe.height,
            duration_ms: probe.duration_ms,
            metadata_handling: if recipe.strip_metadata() {
                MetadataHandling::Stripped
            } else {
                MetadataHandling::Preserved
            },
            variants,
            tracks,
            poster: poster_variant,
        }),
        validation: ValidationReport::unverified(
            "codecs e container de vídeo sem validador independente configurado",
        ),
        warnings: Vec::new(),
    })
}

fn validate_probe(probe: &SourceProbe, recipe: &VideoRecipe) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.video.validate_probe",
        { validate_probe_inner(probe, recipe) }
    )
}

fn validate_probe_inner(probe: &SourceProbe, recipe: &VideoRecipe) -> Result<(), DigestError> {
    if probe.width < 2 || probe.height < 2 || probe.duration_ms == 0 {
        return Err(DigestError::InputInvalid);
    }
    if probe.duration_ms > recipe.max_duration_ms() {
        return Err(DigestError::LimitExceeded);
    }
    let pixels = u64::from(probe.width)
        .checked_mul(u64::from(probe.height))
        .ok_or(DigestError::LimitExceeded)?;
    if pixels > recipe.max_pixels() {
        return Err(DigestError::LimitExceeded);
    }
    if frames_estimate(probe)? > recipe.max_frames() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(())
}
