//! Receita de imagem: AVIF/WebP, fallback JPEG explícito, larguras sem upscale e SSIM.
//!
//! A receita é fechada e explícita: sem `Default`, sem `from_env` e sem fallback implícito.
//! Ferramentas externas (`ffprobe`/`ffmpeg`) vêm do `DigestConfig`; argv é fixo, nomes
//! originais nunca entram no workspace e o sandbox é fail-closed.

#![allow(
    clippy::redundant_pub_crate,
    reason = "helpers pub(crate) ficam internos ao crate; a superfície pública é reexportada por digest"
)]

use crate::contract::MediaType;
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{ImageFormat, PlanVariant};
use crate::digest_recipe::RecipeDescriptor;

#[path = "digest_image_pipeline.rs"]
mod pipeline;
#[path = "digest_image_probe.rs"]
mod probe;

pub(crate) use pipeline::execute;

const MAX_IMAGE_WIDTH: u32 = 2_048;
const MAX_IMAGE_PIXELS: u64 = 1_000_000_000;
const MAX_IMAGE_FRAMES: u32 = 1_000;
const MOBILE_TO_2K_WIDTHS: [u32; 5] = [360, 640, 1_024, 1_600, 2_048];
const RECIPE_ID: &str = "image";
const RECIPE_VERSION: u32 = 1;
const PRESET_AVIF_QUALITY: u8 = 50;
const PRESET_WEBP_QUALITY: u8 = 75;
const PRESET_JPEG_QUALITY: u8 = 82;
const PRESET_THRESHOLD_MILLIS: u32 = 900;
const PRESET_MAX_PIXELS: u64 = 24_000_000;
const PRESET_MAX_FRAMES: u32 = 1;

/// Entrada explícita da receita de imagem; todos os campos são obrigatórios.
#[allow(
    clippy::struct_excessive_bools,
    reason = "as três políticas booleanas (fallback, metadata, orientação) são explícitas na receita"
)]
#[allow(
    clippy::struct_field_names,
    reason = "campos de qualidade espelham os três formatos e os getters públicos"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRecipeInput {
    /// Subconjunto não vazio de `Avif`/`WebP`; `Jpeg` é rejeitado aqui.
    pub formats: Vec<ImageFormat>,
    /// Larguras em pixels (1..=2048); ordenadas e deduplicadas na validação.
    pub widths: Vec<u32>,
    /// Fallback JPEG explícito; nunca é gerado por padrão.
    pub jpeg_fallback: bool,
    /// Qualidade AVIF em 0..=100.
    pub avif_quality: u8,
    /// Qualidade WebP em 0..=100.
    pub webp_quality: u8,
    /// Qualidade JPEG em 0..=100 (usada só se `jpeg_fallback` for `true`).
    pub jpeg_quality: u8,
    /// SSIM mínimo em milésimos (1..=1000) para aprovar cada variante.
    pub quality_threshold_millis: u32,
    /// Pixels máximos da origem (`1..=1_000_000_000`); acima disso, `LimitExceeded`.
    pub max_pixels: u64,
    /// Frames máximos da origem (1..=1000); GIF/WebP animados acima disso falham.
    pub max_frames: u32,
    /// Remove metadata/EXIF/GPS com `-map_metadata -1` antes de codificar.
    pub strip_metadata: bool,
    /// Normaliza orientação via `-autorotate`; `false` usa `-noautorotate`.
    pub normalize_orientation: bool,
}

/// Receita validada de imagem; sem `Default` e sem parâmetros implícitos.
#[allow(
    clippy::struct_excessive_bools,
    reason = "as três políticas booleanas são contrato explícito e validadas em try_new"
)]
#[allow(
    clippy::struct_field_names,
    reason = "campos de qualidade espelham os três formatos e os getters públicos"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRecipe {
    formats: Vec<ImageFormat>,
    widths: Vec<u32>,
    jpeg_fallback: bool,
    avif_quality: u8,
    webp_quality: u8,
    jpeg_quality: u8,
    quality_threshold_millis: u32,
    max_pixels: u64,
    max_frames: u32,
    strip_metadata: bool,
    normalize_orientation: bool,
}

impl ImageRecipe {
    /// Preset nomeado: AVIF+WebP, 5 larguras até 2048 px, SSIM ≥ 900‰, metadata removida
    /// e orientação normalizada. É política explícita, não `Default`.
    #[must_use]
    pub fn mobile_to_2k() -> Self {
        Self {
            formats: vec![ImageFormat::Avif, ImageFormat::WebP],
            widths: MOBILE_TO_2K_WIDTHS.to_vec(),
            jpeg_fallback: false,
            avif_quality: PRESET_AVIF_QUALITY,
            webp_quality: PRESET_WEBP_QUALITY,
            jpeg_quality: PRESET_JPEG_QUALITY,
            quality_threshold_millis: PRESET_THRESHOLD_MILLIS,
            max_pixels: PRESET_MAX_PIXELS,
            max_frames: PRESET_MAX_FRAMES,
            strip_metadata: true,
            normalize_orientation: true,
        }
    }

    /// Valida a entrada explícita: formatos, larguras, qualidades, limites e política.
    ///
    /// Larguras são ordenadas e deduplicadas; formatos saem na ordem canônica AVIF, WebP.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para qualquer campo fora do contrato.
    pub fn try_new(input: ImageRecipeInput) -> Result<Self, DigestError> {
        commons_auy::auy_trace_result!(public, "storage", "storage.digest.image.recipe", {
            Self::try_new_inner(input)
        })
    }

    fn try_new_inner(input: ImageRecipeInput) -> Result<Self, DigestError> {
        let formats = validated_formats(&input.formats)?;
        let widths = validated_widths(&input.widths)?;
        let valid = input.avif_quality <= 100
            && input.webp_quality <= 100
            && input.jpeg_quality <= 100
            && (1..=1_000).contains(&input.quality_threshold_millis)
            && (1..=MAX_IMAGE_PIXELS).contains(&input.max_pixels)
            && (1..=MAX_IMAGE_FRAMES).contains(&input.max_frames);
        if !valid {
            return Err(DigestError::ConfigInvalid);
        }
        Ok(Self {
            formats,
            widths,
            jpeg_fallback: input.jpeg_fallback,
            avif_quality: input.avif_quality,
            webp_quality: input.webp_quality,
            jpeg_quality: input.jpeg_quality,
            quality_threshold_millis: input.quality_threshold_millis,
            max_pixels: input.max_pixels,
            max_frames: input.max_frames,
            strip_metadata: input.strip_metadata,
            normalize_orientation: input.normalize_orientation,
        })
    }

    /// Formatos principais validados, em ordem canônica.
    #[must_use]
    pub fn formats(&self) -> &[ImageFormat] {
        &self.formats
    }

    /// Larguras ordenadas e deduplicadas.
    #[must_use]
    pub fn widths(&self) -> &[u32] {
        &self.widths
    }

    /// Se o fallback JPEG foi pedido explicitamente.
    #[must_use]
    pub const fn jpeg_fallback(&self) -> bool {
        self.jpeg_fallback
    }

    /// Qualidade AVIF em 0..=100.
    #[must_use]
    pub const fn avif_quality(&self) -> u8 {
        self.avif_quality
    }

    /// Qualidade WebP em 0..=100.
    #[must_use]
    pub const fn webp_quality(&self) -> u8 {
        self.webp_quality
    }

    /// Qualidade JPEG em 0..=100 (só usada com fallback explícito).
    #[must_use]
    pub const fn jpeg_quality(&self) -> u8 {
        self.jpeg_quality
    }

    /// SSIM mínimo em milésimos.
    #[must_use]
    pub const fn quality_threshold_millis(&self) -> u32 {
        self.quality_threshold_millis
    }

    /// Pixels máximos da origem.
    #[must_use]
    pub const fn max_pixels(&self) -> u64 {
        self.max_pixels
    }

    /// Frames máximos da origem.
    #[must_use]
    pub const fn max_frames(&self) -> u32 {
        self.max_frames
    }

    /// Se metadata/EXIF/GPS serão removidos.
    #[must_use]
    pub const fn strip_metadata(&self) -> bool {
        self.strip_metadata
    }

    /// Se a orientação será normalizada.
    #[must_use]
    pub const fn normalize_orientation(&self) -> bool {
        self.normalize_orientation
    }
}

fn validated_formats(raw: &[ImageFormat]) -> Result<Vec<ImageFormat>, DigestError> {
    let mut has_avif = false;
    let mut has_webp = false;
    for format in raw {
        match format {
            ImageFormat::Avif if has_avif => return Err(DigestError::ConfigInvalid),
            ImageFormat::Avif => has_avif = true,
            ImageFormat::WebP if has_webp => return Err(DigestError::ConfigInvalid),
            ImageFormat::WebP => has_webp = true,
            ImageFormat::Jpeg => return Err(DigestError::ConfigInvalid),
        }
    }
    let mut formats = Vec::with_capacity(2);
    if has_avif {
        formats.push(ImageFormat::Avif);
    }
    if has_webp {
        formats.push(ImageFormat::WebP);
    }
    if formats.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    Ok(formats)
}

fn validated_widths(raw: &[u32]) -> Result<Vec<u32>, DigestError> {
    if raw.is_empty()
        || raw
            .iter()
            .any(|width| !(1..=MAX_IMAGE_WIDTH).contains(width))
    {
        return Err(DigestError::ConfigInvalid);
    }
    let mut widths = raw.to_vec();
    widths.sort_unstable();
    widths.dedup();
    Ok(widths)
}

pub(crate) fn descriptor(recipe: &ImageRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.image.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &ImageRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.image.v1");
    fp.write_u32(u32::try_from(recipe.formats.len()).unwrap_or(u32::MAX));
    for format in &recipe.formats {
        fp.write_str(format_token(*format));
    }
    fp.write_u32(u32::try_from(recipe.widths.len()).unwrap_or(u32::MAX));
    for width in &recipe.widths {
        fp.write_u32(*width);
    }
    fp.write_u32(u32::from(recipe.jpeg_fallback));
    fp.write_u32(u32::from(recipe.avif_quality));
    fp.write_u32(u32::from(recipe.webp_quality));
    fp.write_u32(u32::from(recipe.jpeg_quality));
    fp.write_u32(recipe.quality_threshold_millis);
    fp.write_u64(recipe.max_pixels);
    fp.write_u32(recipe.max_frames);
    fp.write_u32(u32::from(recipe.strip_metadata));
    fp.write_u32(u32::from(recipe.normalize_orientation));
    RecipeDescriptor {
        id: RECIPE_ID,
        version: RECIPE_VERSION,
        spec: fp.finish(),
    }
}

fn effective_formats(recipe: &ImageRecipe) -> Vec<ImageFormat> {
    let mut formats = recipe.formats.clone();
    if recipe.jpeg_fallback {
        formats.push(ImageFormat::Jpeg);
    }
    formats
}

fn format_token(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Avif => "avif",
        ImageFormat::WebP => "webp",
        ImageFormat::Jpeg => "jpeg",
    }
}

fn format_extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Avif => "avif",
        ImageFormat::WebP => "webp",
        ImageFormat::Jpeg => "jpg",
    }
}

fn format_media_type(format: ImageFormat) -> Result<MediaType, DigestError> {
    let raw = match format {
        ImageFormat::Avif => "image/avif",
        ImageFormat::WebP => "image/webp",
        ImageFormat::Jpeg => "image/jpeg",
    };
    MediaType::try_new(raw).map_err(|_| DigestError::ConfigInvalid)
}

fn plan_variant(format: ImageFormat, width: u32) -> Result<PlanVariant, DigestError> {
    let token = format_token(format);
    Ok(PlanVariant {
        variant: format!("{token}-{width}w").into(),
        extension: format_extension(format).into(),
        media_type: format_media_type(format)?,
    })
}

pub(crate) fn plan_variants(
    recipe: &ImageRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &ImageRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    let formats = effective_formats(recipe);
    let mut planned = Vec::with_capacity(recipe.widths.len().saturating_mul(formats.len()));
    for width in &recipe.widths {
        for format in &formats {
            planned.push(plan_variant(*format, *width)?);
        }
    }
    let count = u32::try_from(planned.len()).map_err(|_| DigestError::LimitExceeded)?;
    if planned.is_empty() || count > limits.max_outputs() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(planned)
}
