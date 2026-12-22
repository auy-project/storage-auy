//! Digestão de vídeo em `WebM/AV1/Opus` e `MP4/H.264/AAC` opcional com poster e `WebVTT`.
//!
//! A receita é explícita e sem `Default`: perfis, teto de dimensões, `CRF`, bitrate de áudio,
//! limites de duração/quadros/pixels/bytes, strip de metadados, poster e política de
//! legendas/transcrição vêm do composition root. `ffprobe` e `ffmpeg` são papéis de
//! `ToolConfig` executados no sandbox fail-closed do worker; nomes originais nunca entram no
//! workspace nem nos argumentos (entrada fixa `input.bin`). Sem GPU e sem rede por padrão;
//! HLS/DASH/DRM ficam fora desta receita.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno chamado por digest_recipe; a superfície pública é reexportada por digest"
)]

mod media;
mod pipeline;
mod recipe;
mod subtitles;

pub(crate) use self::pipeline::execute;
pub use self::recipe::{SubtitlePolicy, VideoProfile, VideoRecipe};
pub(crate) use self::recipe::{descriptor, plan_variants};
