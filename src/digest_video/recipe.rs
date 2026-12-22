//! Receita explícita de vídeo: perfis, tetos, política de legendas e fingerprint.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno chamado por digest_video; descriptor/plan_variants são reexportados internamente"
)]

use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{PlanVariant, VideoContainer};
use crate::digest_recipe::RecipeDescriptor;

use super::media::{CAPTIONS_VARIANT, POSTER_VARIANT, plan_variant, video_output_spec};
use super::subtitles::{sanitize_vtt, validate_label, validate_language};

pub(super) const RECIPE_ID: &str = "video";
const RECIPE_VERSION: u32 = 1;
const MAX_VIDEO_DURATION_MS: u64 = 86_400_000;
const MAX_VIDEO_DIMENSION: u32 = 8_192;
const MAX_VIDEO_FRAMES: u64 = 10_000_000;
const MAX_VIDEO_PIXELS: u64 = 1_000_000_000;
const MAX_VIDEO_BYTES: u64 = 1_000_000_000;
const MAX_POSTER_PIXELS: u64 = 1_000_000_000;
const MAX_CRF_AV1: u8 = 63;
const MAX_CRF_H264: u8 = 51;
const MIN_AUDIO_BITRATE_KBPS: u32 = 32;
const MAX_AUDIO_BITRATE_KBPS: u32 = 320;

/// Perfil explícito de saída de vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoProfile {
    /// `WebM` com vídeo AV1 (`libsvtav1`) e áudio Opus (`libopus`).
    WebmAv1Opus,
    /// `MP4` com vídeo H.264 (`libx264`) e áudio AAC (`aac`), sujeito aos codecs disponíveis.
    Mp4H264Aac,
}

impl VideoProfile {
    /// Container de apresentação correspondente ao perfil.
    #[must_use]
    pub const fn container(self) -> VideoContainer {
        match self {
            Self::WebmAv1Opus => VideoContainer::WebmAv1Opus,
            Self::Mp4H264Aac => VideoContainer::Mp4H264Aac,
        }
    }
}

/// Política explícita de legendas/transcrição de vídeo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubtitlePolicy {
    /// Sem legendas nem transcrição.
    None,
    /// Normaliza e sanitiza um `WebVTT` fornecido para sidecar `captions.vtt`.
    NormalizeVtt {
        /// Idioma `BCP-47` simplificado da faixa.
        language: Box<str>,
        /// Rótulo visível da faixa.
        label: Box<str>,
        /// Conteúdo `WebVTT` não confiável a normalizar.
        vtt: Box<str>,
    },
    /// Exige transcrição nova; sem adapter configurado falha em vez de ignorar.
    RequireTranscription {
        /// Idioma `BCP-47` simplificado da faixa.
        language: Box<str>,
        /// Rótulo visível da faixa.
        label: Box<str>,
    },
}

/// Receita validada de vídeo; todos os campos são explícitos e não há `Default`.
#[allow(
    clippy::struct_excessive_bools,
    clippy::struct_field_names,
    reason = "strip_metadata/poster e prefixos max_ espelham o contrato explícito e os getters"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoRecipe {
    profiles: Vec<VideoProfile>,
    max_width: u32,
    max_height: u32,
    crf: u8,
    audio_bitrate_kbps: u32,
    max_duration_ms: u64,
    max_frames: u64,
    max_pixels: u64,
    max_bytes: u64,
    strip_metadata: bool,
    poster: bool,
    poster_max_pixels: u64,
    subtitles: SubtitlePolicy,
}

impl VideoRecipe {
    /// Constrói e valida a receita explícita de vídeo.
    ///
    /// `max_width`/`max_height` são tetos de saída (sem upscale); `max_duration_ms`,
    /// `max_frames`, `max_pixels` e `max_bytes` limitam a origem além dos limites do worker.
    /// `poster` gera `poster.jpg` como derivado normal respeitando `poster_max_pixels` e o teto
    /// de bytes do worker. `subtitles` é sempre explícito e sem valor implícito.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para perfil vazio/duplicado, dimensão fora de
    /// `2..=8192`, `CRF`/bitrate/limites fora do contrato, idioma/rótulo inválido ou `WebVTT`
    /// malformado.
    #[allow(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "construtor explícito espelha todos os campos públicos da receita"
    )]
    pub fn new(
        profiles: &[VideoProfile],
        max_width: u32,
        max_height: u32,
        crf: u8,
        audio_bitrate_kbps: u32,
        max_duration_ms: u64,
        max_frames: u64,
        max_pixels: u64,
        max_bytes: u64,
        strip_metadata: bool,
        poster: bool,
        poster_max_pixels: u64,
        subtitles: SubtitlePolicy,
    ) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.video.recipe", {
            let recipe = Self {
                profiles: profiles.to_vec(),
                max_width,
                max_height,
                crf,
                audio_bitrate_kbps,
                max_duration_ms,
                max_frames,
                max_pixels,
                max_bytes,
                strip_metadata,
                poster,
                poster_max_pixels,
                subtitles,
            };
            validate_recipe(&recipe)?;
            Ok(recipe)
        })
    }

    /// Política explícita sem legendas nem transcrição.
    #[must_use]
    pub fn subtitles_none() -> SubtitlePolicy {
        SubtitlePolicy::None
    }

    /// Política explícita que normaliza e sanitiza um `WebVTT` fornecido.
    #[must_use]
    pub fn subtitles_vtt(language: &str, label: &str, vtt: &str) -> SubtitlePolicy {
        SubtitlePolicy::NormalizeVtt {
            language: language.into(),
            label: label.into(),
            vtt: vtt.into(),
        }
    }

    /// Política explícita que exige transcrição nova (falha sem adapter configurado).
    #[must_use]
    pub fn subtitles_require_transcription(language: &str, label: &str) -> SubtitlePolicy {
        SubtitlePolicy::RequireTranscription {
            language: language.into(),
            label: label.into(),
        }
    }

    /// Troca a política para `WebVTT` normalizado e revalida a receita.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para idioma, rótulo ou `WebVTT` inválido.
    pub fn with_normalized_vtt(
        mut self,
        language: &str,
        label: &str,
        vtt: &str,
    ) -> Result<Self, DigestError> {
        self.subtitles = Self::subtitles_vtt(language, label, vtt);
        validate_recipe(&self)?;
        Ok(self)
    }

    /// Troca a política para transcrição exigida e revalida a receita.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para idioma ou rótulo inválido.
    pub fn with_required_transcription(
        mut self,
        language: &str,
        label: &str,
    ) -> Result<Self, DigestError> {
        self.subtitles = Self::subtitles_require_transcription(language, label);
        validate_recipe(&self)?;
        Ok(self)
    }

    /// Liga o poster e revalida a receita.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para `poster_max_pixels` fora do contrato.
    pub fn with_poster(mut self, poster_max_pixels: u64) -> Result<Self, DigestError> {
        self.poster = true;
        self.poster_max_pixels = poster_max_pixels;
        validate_recipe(&self)?;
        Ok(self)
    }

    /// Perfis selecionados, na ordem declarada.
    #[must_use]
    pub fn profiles(&self) -> &[VideoProfile] {
        &self.profiles
    }

    /// Largura máxima de saída.
    #[must_use]
    pub const fn max_width(&self) -> u32 {
        self.max_width
    }

    /// Altura máxima de saída.
    #[must_use]
    pub const fn max_height(&self) -> u32 {
        self.max_height
    }

    /// `CRF` de vídeo (AV1 até 63; H.264 até 51 quando MP4 é selecionado).
    #[must_use]
    pub const fn crf(&self) -> u8 {
        self.crf
    }

    /// Bitrate de áudio em kbps (`32..=320`).
    #[must_use]
    pub const fn audio_bitrate_kbps(&self) -> u32 {
        self.audio_bitrate_kbps
    }

    /// Duração máxima aceita da origem em milissegundos.
    #[must_use]
    pub const fn max_duration_ms(&self) -> u64 {
        self.max_duration_ms
    }

    /// Quadros máximos estimados da origem (duração × `avg_frame_rate`).
    #[must_use]
    pub const fn max_frames(&self) -> u64 {
        self.max_frames
    }

    /// Pixels máximos da origem.
    #[must_use]
    pub const fn max_pixels(&self) -> u64 {
        self.max_pixels
    }

    /// Bytes máximos da origem.
    #[must_use]
    pub const fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    /// Se metadados serão removidos (`-map_metadata -1`).
    #[must_use]
    pub const fn strip_metadata(&self) -> bool {
        self.strip_metadata
    }

    /// Se o poster `poster.jpg` será gerado.
    #[must_use]
    pub const fn poster(&self) -> bool {
        self.poster
    }

    /// Pixels máximos do poster (política de imagem).
    #[must_use]
    pub const fn poster_max_pixels(&self) -> u64 {
        self.poster_max_pixels
    }

    /// Política explícita de legendas/transcrição.
    #[must_use]
    pub fn subtitle_policy(&self) -> &SubtitlePolicy {
        &self.subtitles
    }
}

pub(super) fn validate_recipe(recipe: &VideoRecipe) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.video.validate_recipe",
        { validate_recipe_inner(recipe) }
    )
}

fn validate_recipe_inner(recipe: &VideoRecipe) -> Result<(), DigestError> {
    if recipe.profiles.is_empty() {
        return Err(DigestError::ConfigInvalid);
    }
    let mut seen_webm = false;
    let mut seen_mp4 = false;
    for profile in &recipe.profiles {
        match profile {
            VideoProfile::WebmAv1Opus if seen_webm => return Err(DigestError::ConfigInvalid),
            VideoProfile::WebmAv1Opus => seen_webm = true,
            VideoProfile::Mp4H264Aac if seen_mp4 => return Err(DigestError::ConfigInvalid),
            VideoProfile::Mp4H264Aac => seen_mp4 = true,
        }
    }
    if !(2..=MAX_VIDEO_DIMENSION).contains(&recipe.max_width)
        || !(2..=MAX_VIDEO_DIMENSION).contains(&recipe.max_height)
    {
        return Err(DigestError::ConfigInvalid);
    }
    let max_crf = if seen_mp4 { MAX_CRF_H264 } else { MAX_CRF_AV1 };
    if recipe.crf > max_crf
        || !(MIN_AUDIO_BITRATE_KBPS..=MAX_AUDIO_BITRATE_KBPS).contains(&recipe.audio_bitrate_kbps)
        || recipe.max_duration_ms == 0
        || recipe.max_duration_ms > MAX_VIDEO_DURATION_MS
        || recipe.max_frames == 0
        || recipe.max_frames > MAX_VIDEO_FRAMES
        || recipe.max_pixels == 0
        || recipe.max_pixels > MAX_VIDEO_PIXELS
        || recipe.max_bytes == 0
        || recipe.max_bytes > MAX_VIDEO_BYTES
        || recipe.poster_max_pixels == 0
        || recipe.poster_max_pixels > MAX_POSTER_PIXELS
    {
        return Err(DigestError::ConfigInvalid);
    }
    validate_subtitles(&recipe.subtitles)
}

fn validate_subtitles(policy: &SubtitlePolicy) -> Result<(), DigestError> {
    match policy {
        SubtitlePolicy::None => Ok(()),
        SubtitlePolicy::NormalizeVtt {
            language,
            label,
            vtt,
        } => {
            validate_language(language)?;
            validate_label(label)?;
            sanitize_vtt(vtt).map(|_sanitized| ())
        }
        SubtitlePolicy::RequireTranscription { language, label } => {
            validate_language(language)?;
            validate_label(label)
        }
    }
}

pub(crate) fn descriptor(recipe: &VideoRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.video.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &VideoRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.video.v1");
    fp.write_u32(u32::try_from(recipe.profiles.len()).unwrap_or(u32::MAX));
    for profile in &recipe.profiles {
        fp.write_str(profile_token(*profile));
    }
    fp.write_u32(recipe.max_width);
    fp.write_u32(recipe.max_height);
    fp.write_u32(u32::from(recipe.crf));
    fp.write_u32(recipe.audio_bitrate_kbps);
    fp.write_u64(recipe.max_duration_ms);
    fp.write_u64(recipe.max_frames);
    fp.write_u64(recipe.max_pixels);
    fp.write_u64(recipe.max_bytes);
    fp.write_u32(u32::from(recipe.strip_metadata));
    fp.write_u32(u32::from(recipe.poster));
    fp.write_u64(recipe.poster_max_pixels);
    match &recipe.subtitles {
        SubtitlePolicy::None => fp.write_str("subtitles-none"),
        SubtitlePolicy::NormalizeVtt {
            language,
            label,
            vtt,
        } => {
            fp.write_str("subtitles-vtt");
            fp.write_str(language);
            fp.write_str(label);
            fp.write_str(vtt);
        }
        SubtitlePolicy::RequireTranscription { language, label } => {
            fp.write_str("subtitles-transcription");
            fp.write_str(language);
            fp.write_str(label);
        }
    }
    RecipeDescriptor {
        id: RECIPE_ID,
        version: RECIPE_VERSION,
        spec: fp.finish(),
    }
}

pub(crate) fn plan_variants(
    recipe: &VideoRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.video.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &VideoRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    validate_recipe(recipe)?;
    if matches!(
        recipe.subtitles,
        SubtitlePolicy::RequireTranscription { .. }
    ) {
        return Err(DigestError::UnsupportedInput);
    }
    let mut planned = Vec::new();
    for profile in &recipe.profiles {
        let spec = video_output_spec(*profile);
        planned.push(plan_variant(spec.variant, spec.extension, spec.media_type)?);
    }
    if recipe.poster {
        planned.push(plan_variant(POSTER_VARIANT, "jpg", "image/jpeg")?);
    }
    if matches!(recipe.subtitles, SubtitlePolicy::NormalizeVtt { .. }) {
        planned.push(plan_variant(CAPTIONS_VARIANT, "vtt", "text/vtt")?);
    }
    let count = u32::try_from(planned.len()).map_err(|_| DigestError::LimitExceeded)?;
    if count > limits.max_outputs() {
        return Err(DigestError::LimitExceeded);
    }
    Ok(planned)
}

fn profile_token(profile: VideoProfile) -> &'static str {
    match profile {
        VideoProfile::WebmAv1Opus => "webm-av1-opus",
        VideoProfile::Mp4H264Aac => "mp4-h264-aac",
    }
}
