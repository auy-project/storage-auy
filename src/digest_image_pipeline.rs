//! Execução do pipeline de imagem: encode fixo, SSIM e montagem de metadados puros.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno chamado por digest_image; a superfície pública é reexportada por digest"
)]

use sha2::{Digest, Sha256 as Sha256Hasher};

use super::probe::{detect_raster, probe_source};
use super::{
    ImageRecipe, RECIPE_ID, effective_formats, format_extension, format_media_type, format_token,
};
use crate::contract::{MediaType, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_presentation::{
    BuiltOutput, DigestPlan, ImageFormat, ImageSet, ImageVariant, MetadataHandling,
    PresentationMetadata, QualityMetric, QualityReport, RecipeExecution, ValidationReport,
};
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

const SSIM_LOG: &str = "ssim.log";

struct VariantSpec {
    variant: Box<str>,
    file_name: Box<str>,
    extension: &'static str,
    media_type: MediaType,
    format: ImageFormat,
    width: u32,
    height: u32,
}

impl VariantSpec {
    fn new(
        format: ImageFormat,
        width: u32,
        source_width: u32,
        source_height: u32,
    ) -> Result<Self, DigestError> {
        let height = scaled_height(source_height, source_width, width)?;
        let token = format_token(format);
        let extension = format_extension(format);
        let variant = format!("{token}-{width}w");
        let file_name = format!("{variant}.{extension}");
        Ok(Self {
            variant: variant.into(),
            file_name: file_name.into(),
            extension,
            media_type: format_media_type(format)?,
            format,
            width,
            height,
        })
    }
}

fn scaled_height(source_height: u32, source_width: u32, width: u32) -> Result<u32, DigestError> {
    let numerator = u64::from(source_height)
        .checked_mul(u64::from(width))
        .ok_or(DigestError::LimitExceeded)?;
    let half = u64::from(source_width)
        .checked_div(2)
        .ok_or(DigestError::LimitExceeded)?;
    let rounded = numerator
        .checked_add(half)
        .ok_or(DigestError::LimitExceeded)?
        .checked_div(u64::from(source_width))
        .ok_or(DigestError::LimitExceeded)?;
    let height = u32::try_from(rounded).map_err(|_| DigestError::LimitExceeded)?;
    Ok(height.max(1))
}

pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.execute", {
        execute_inner(worker, recipe, plan, workspace).await
    })
}

async fn execute_inner(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    if plan.recipe_id() != RECIPE_ID {
        return Err(DigestError::ConfigInvalid);
    }
    let kind = detect_raster(workspace).await?;
    let source = probe_source(worker, workspace, kind, recipe).await?;
    let widths: Vec<u32> = recipe
        .widths()
        .iter()
        .copied()
        .filter(|width| *width <= source.width)
        .collect();
    if widths.is_empty() {
        return Err(DigestError::UnsupportedInput);
    }
    let formats = effective_formats(recipe);
    let limits = worker.config().limits();
    let mut outputs = Vec::new();
    let mut variants = Vec::new();
    let mut quality_reports = Vec::new();
    let mut total_bytes = 0_u64;
    for width in &widths {
        for format in &formats {
            let spec = VariantSpec::new(*format, *width, source.width, source.height)?;
            let (built, variant, report, size) =
                run_variant(worker, recipe, workspace, &spec).await?;
            total_bytes = add_output_bytes(total_bytes, size, limits)?;
            outputs.push(built);
            variants.push(variant);
            quality_reports.push(report);
        }
    }
    Ok(RecipeExecution {
        outputs,
        presentation: PresentationMetadata::Image(ImageSet {
            source_width: source.width,
            source_height: source.height,
            source_format: kind.source_format(),
            metadata_handling: if recipe.strip_metadata() {
                MetadataHandling::Stripped
            } else {
                MetadataHandling::Preserved
            },
            variants,
            quality_reports,
        }),
        validation: ValidationReport::unverified(
            "ssim medido pela ferramenta configurada; sem validador visual independente",
        ),
        warnings: Vec::new(),
    })
}

fn add_output_bytes(total: u64, size: u64, limits: &DigestLimits) -> Result<u64, DigestError> {
    let total = total.checked_add(size).ok_or(DigestError::LimitExceeded)?;
    if total > limits.max_total_output_bytes() || total > limits.max_workspace_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(total)
}

async fn run_variant(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<(BuiltOutput, ImageVariant, QualityReport, u64), DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.variant", {
        run_variant_inner(worker, recipe, workspace, spec).await
    })
}

async fn run_variant_inner(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<(BuiltOutput, ImageVariant, QualityReport, u64), DigestError> {
    encode_variant(worker, recipe, workspace, spec).await?;
    let size = workspace.output_size(&spec.file_name)?;
    if size == 0 {
        return Err(DigestError::ToolFailed);
    }
    if size > worker.config().limits().max_output_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    let bytes = workspace.read_output(&spec.file_name)?;
    let digest_bytes: [u8; 32] = Sha256Hasher::digest(&bytes).into();
    let digest = Sha256::from_bytes(digest_bytes);
    let value_millis = measure_ssim(worker, recipe, workspace, spec).await?;
    let threshold_millis = recipe.quality_threshold_millis();
    let approved = value_millis >= threshold_millis;
    if !approved {
        return Err(DigestError::ValidationFailed);
    }
    let report = QualityReport {
        variant: spec.variant.clone(),
        metric: QualityMetric::Ssim,
        value_millis,
        threshold_millis,
        approved,
    };
    let variant = ImageVariant {
        variant: spec.variant.clone(),
        width: spec.width,
        height: spec.height,
        format: spec.format,
        bytes: size,
        digest,
    };
    let built = BuiltOutput {
        variant: spec.variant.clone(),
        extension: spec.extension.into(),
        file_name: spec.file_name.clone(),
        media_type: spec.media_type.clone(),
    };
    Ok((built, variant, report, size))
}

async fn encode_variant(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.encode", {
        encode_variant_inner(worker, recipe, workspace, spec).await
    })
}

async fn encode_variant_inner(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<(), DigestError> {
    let scale = format!("scale={}:{}:flags=lanczos", spec.width, spec.height);
    let mut args = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    let orientation = if recipe.normalize_orientation() {
        "-autorotate"
    } else {
        "-noautorotate"
    };
    args.push(orientation.to_owned());
    for part in ["-i", "input.bin"] {
        args.push(part.to_owned());
    }
    if recipe.strip_metadata() {
        for part in ["-map_metadata", "-1"] {
            args.push(part.to_owned());
        }
    }
    for part in ["-vf", scale.as_str(), "-frames:v", "1"] {
        args.push(part.to_owned());
    }
    push_codec_args(&mut args, spec, recipe)?;
    args.push(spec.file_name.to_string());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = worker.run_tool(workspace, "ffmpeg", &refs).await?;
    if output.truncated {
        return Err(DigestError::LimitExceeded);
    }
    Ok(())
}

fn push_codec_args(
    args: &mut Vec<String>,
    spec: &VariantSpec,
    recipe: &ImageRecipe,
) -> Result<(), DigestError> {
    match spec.format {
        ImageFormat::Avif => {
            let crf = avif_crf(recipe.avif_quality())?;
            for part in [
                "-c:v",
                "libaom-av1",
                "-still-picture",
                "1",
                "-crf",
                crf.as_str(),
                "-b:v",
                "0",
                "-f",
                "avif",
            ] {
                args.push(part.to_owned());
            }
        }
        ImageFormat::WebP => {
            let quality = recipe.webp_quality().to_string();
            for part in ["-c:v", "libwebp", "-quality", quality.as_str()] {
                args.push(part.to_owned());
            }
        }
        ImageFormat::Jpeg => {
            let qscale = mjpeg_qscale(recipe.jpeg_quality())?;
            for part in ["-c:v", "mjpeg", "-q:v", qscale.as_str()] {
                args.push(part.to_owned());
            }
        }
    }
    Ok(())
}

fn avif_crf(quality: u8) -> Result<String, DigestError> {
    let gap = 100_u32
        .checked_sub(u32::from(quality))
        .ok_or(DigestError::ConfigInvalid)?;
    let crf = gap
        .checked_mul(63)
        .ok_or(DigestError::ConfigInvalid)?
        .checked_add(50)
        .ok_or(DigestError::ConfigInvalid)?
        .checked_div(100)
        .ok_or(DigestError::ConfigInvalid)?;
    Ok(crf.to_string())
}

fn mjpeg_qscale(quality: u8) -> Result<String, DigestError> {
    let scaled = u32::from(quality)
        .checked_mul(29)
        .ok_or(DigestError::ConfigInvalid)?
        .checked_add(50)
        .ok_or(DigestError::ConfigInvalid)?
        .checked_div(100)
        .ok_or(DigestError::ConfigInvalid)?;
    let qscale = 31_u32
        .checked_sub(scaled)
        .ok_or(DigestError::ConfigInvalid)?;
    Ok(qscale.to_string())
}

async fn measure_ssim(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<u32, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.ssim", {
        measure_ssim_inner(worker, recipe, workspace, spec).await
    })
}

async fn measure_ssim_inner(
    worker: &DigestWorker,
    recipe: &ImageRecipe,
    workspace: &Workspace,
    spec: &VariantSpec,
) -> Result<u32, DigestError> {
    let graph = format!(
        "[1:v]scale={}:{}:flags=lanczos[ref];[0:v][ref]ssim=stats_file={SSIM_LOG}[out]",
        spec.width, spec.height
    );
    let mut args = vec!["-nostdin", "-hide_banner", "-loglevel", "error", "-y"];
    let orientation = if recipe.normalize_orientation() {
        "-autorotate"
    } else {
        "-noautorotate"
    };
    args.push(orientation);
    for part in [
        "-i",
        spec.file_name.as_ref(),
        "-i",
        "input.bin",
        "-filter_complex",
        graph.as_str(),
        "-map",
        "[out]",
        "-f",
        "null",
        "-",
    ] {
        args.push(part);
    }
    let output = worker.run_tool(workspace, "ffmpeg", &args).await?;
    if output.truncated {
        return Err(DigestError::LimitExceeded);
    }
    let log = workspace.read_output(SSIM_LOG)?;
    let text = std::str::from_utf8(&log).map_err(|_| DigestError::ToolFailed)?;
    let mut value = None;
    for line in text.lines() {
        let Some((_, rest)) = line.split_once("All:") else {
            continue;
        };
        let Some(token) = rest.split_whitespace().next() else {
            continue;
        };
        value = Some(parse_ssim_millis(token).ok_or(DigestError::ToolFailed)?);
    }
    value.ok_or(DigestError::ToolFailed)
}

fn parse_ssim_millis(raw: &str) -> Option<u32> {
    let value: f64 = raw.parse().ok()?;
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return None;
    }
    let scaled = (value * 1_000.0).round();
    format!("{scaled:.0}").parse().ok()
}
