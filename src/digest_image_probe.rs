//! Allowlist raster por magic bytes e leitura de dimensões/metadados via `ffprobe`.

use tokio::fs::File;
use tokio::io::AsyncReadExt;

use super::ImageRecipe;
use crate::digest_error::DigestError;
use crate::digest_presentation::ImageSourceFormat;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

const RASTER_HEADER_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RasterKind {
    Png,
    Jpeg,
    WebP,
    Gif,
    Avif,
}

impl RasterKind {
    pub(super) const fn source_format(self) -> ImageSourceFormat {
        match self {
            Self::Png => ImageSourceFormat::Png,
            Self::Jpeg => ImageSourceFormat::Jpeg,
            Self::WebP => ImageSourceFormat::WebP,
            Self::Gif => ImageSourceFormat::Gif,
            Self::Avif => ImageSourceFormat::Avif,
        }
    }
}

pub(super) struct SourceDims {
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) async fn detect_raster(workspace: &Workspace) -> Result<RasterKind, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.detect", {
        detect_raster_inner(workspace).await
    })
}

async fn detect_raster_inner(workspace: &Workspace) -> Result<RasterKind, DigestError> {
    let mut file = File::from_std(workspace.open_input()?);
    let mut header = [0_u8; RASTER_HEADER_BYTES];
    let mut filled = 0_usize;
    while filled < RASTER_HEADER_BYTES {
        let Some(slot) = header.get_mut(filled..) else {
            break;
        };
        let read = file.read(slot).await.map_err(DigestError::io)?;
        if read == 0 {
            break;
        }
        filled = filled.checked_add(read).ok_or(DigestError::InputInvalid)?;
    }
    let bytes = header.get(..filled).ok_or(DigestError::InputInvalid)?;
    classify_header(bytes)
}

fn classify_header(bytes: &[u8]) -> Result<RasterKind, DigestError> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(RasterKind::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Ok(RasterKind::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok(RasterKind::Gif);
    }
    if bytes.get(0..4) == Some(b"RIFF".as_slice()) && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        return Ok(RasterKind::WebP);
    }
    if has_avif_brand(bytes) {
        return Ok(RasterKind::Avif);
    }
    Err(DigestError::InputInvalid)
}

fn has_avif_brand(bytes: &[u8]) -> bool {
    if bytes.get(4..8) != Some(b"ftyp".as_slice()) {
        return false;
    }
    let major = bytes.get(8..12);
    if major == Some(b"avif".as_slice()) || major == Some(b"avis".as_slice()) {
        return true;
    }
    let Some(compat) = bytes.get(16..) else {
        return false;
    };
    compat
        .as_chunks::<4>()
        .0
        .iter()
        .any(|brand| brand == b"avif" || brand == b"avis")
}

fn codec_matches(kind: RasterKind, codec: &str) -> bool {
    match kind {
        RasterKind::Png => matches!(codec, "png" | "apng"),
        RasterKind::Jpeg => codec == "mjpeg",
        RasterKind::WebP => codec == "webp",
        RasterKind::Gif => codec == "gif",
        RasterKind::Avif => matches!(codec, "av1" | "avif"),
    }
}

pub(super) async fn probe_source(
    worker: &DigestWorker,
    workspace: &Workspace,
    kind: RasterKind,
    recipe: &ImageRecipe,
) -> Result<SourceDims, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.image.probe", {
        probe_source_inner(worker, workspace, kind, recipe).await
    })
}

async fn probe_source_inner(
    worker: &DigestWorker,
    workspace: &Workspace,
    kind: RasterKind,
    recipe: &ImageRecipe,
) -> Result<SourceDims, DigestError> {
    let args = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=codec_name,width,height,nb_frames:stream_side_data=rotation:format=format_name",
        "-of",
        "default=noprint_wrappers=1:nokey=0",
        "input.bin",
    ];
    let output = worker.run_tool(workspace, "ffprobe", &args).await?;
    if output.truncated {
        return Err(DigestError::LimitExceeded);
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| DigestError::ToolFailed)?;
    parse_probe(text, kind, recipe)
}

fn parse_probe(
    text: &str,
    kind: RasterKind,
    recipe: &ImageRecipe,
) -> Result<SourceDims, DigestError> {
    let mut codec: Option<&str> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut frames: Option<u64> = None;
    let mut rotation: Option<i32> = None;
    for line in text.lines() {
        let Some((key, raw_value)) = line.trim().split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = raw_value.trim();
        match key {
            "codec_name" => codec = Some(value),
            "width" => width = Some(value.parse().map_err(|_| DigestError::ToolFailed)?),
            "height" => height = Some(value.parse().map_err(|_| DigestError::ToolFailed)?),
            "nb_frames" if value != "N/A" => {
                frames = Some(value.parse().map_err(|_| DigestError::ToolFailed)?);
            }
            _ if key.ends_with("rotation") => {
                rotation = Some(value.parse().map_err(|_| DigestError::ToolFailed)?);
            }
            _ => {}
        }
    }
    let codec = codec.ok_or(DigestError::ToolFailed)?;
    if !codec_matches(kind, codec) {
        return Err(DigestError::InputInvalid);
    }
    let width = width.ok_or(DigestError::ToolFailed)?;
    let height = height.ok_or(DigestError::ToolFailed)?;
    if width == 0 || height == 0 {
        return Err(DigestError::InputInvalid);
    }
    if let Some(frames) = frames
        && frames > u64::from(recipe.max_frames())
    {
        return Err(DigestError::LimitExceeded);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(DigestError::LimitExceeded)?;
    if pixels > recipe.max_pixels() {
        return Err(DigestError::LimitExceeded);
    }
    let quarter_turn = rotation.is_some_and(|angle| matches!(angle.unsigned_abs(), 90 | 270));
    if recipe.normalize_orientation() && quarter_turn {
        return Ok(SourceDims {
            width: height,
            height: width,
        });
    }
    Ok(SourceDims { width, height })
}
