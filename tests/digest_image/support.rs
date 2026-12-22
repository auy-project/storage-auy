//! Helpers compartilhados dos testes de `digest-image`: worker, storage e scripts falsos.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::redundant_pub_crate,
    reason = "fixtures determinísticas e scripts falsos no sandbox real"
)]
#![allow(
    dead_code,
    reason = "módulo de apoio compartilhado por mais de um binário de teste"
)]

use std::fs;
use std::future::poll_fn;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};
use tempfile::{Builder as TempBuilder, TempDir};

use storage_auy::digest::{
    DigestConfig, DigestLimits, DigestLimitsInput, DigestOutcome, DigestWorker, ImageFormat,
    ImageRecipe, ImageRecipeInput, ImageSet, NetworkPolicy, PresentationMetadata, SandboxConfig,
    SandboxConfigInput, SourceRef, ToolConfig, ToolConfigInput,
};
use storage_auy::{
    Body, GetOptions, MemoryBackend, Metadata, ObjectPath, PutOptions, Sha256, Storage,
    StorageLimits, StorageLimitsInput, WritePrecondition,
};

pub(super) struct Harness {
    pub(super) _root: TempDir,
    pub(super) worker: DigestWorker,
    pub(super) storage: Storage,
}

pub(super) fn storage_limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: 10_000_000,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2_048,
        max_list_limit: 100,
        max_token_bytes: 8_192,
        max_ttl_seconds: 3_600,
    })
    .expect("limites de storage")
}

pub(super) fn digest_limits(max_outputs: u32) -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_000_000,
        max_output_bytes: 500_000,
        max_total_output_bytes: 2_000_000,
        max_outputs,
        max_workspace_bytes: 4_000_000,
        max_depth: 1,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites de digest")
}

pub(super) fn test_root() -> TempDir {
    TempBuilder::new()
        .prefix("storage-image-")
        .tempdir()
        .expect("tempdir de teste")
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    let value: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(value)
}

pub(super) fn file_sha256(path: &Path) -> Sha256 {
    sha256_bytes(&fs::read(path).expect("ler binário"))
}

pub(super) fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("escrever script");
    let mut permissions = fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("chmod");
    path
}

fn ffprobe_script(width: u32, height: u32) -> String {
    format!(
        r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  echo "ffprobe version fake-ffprobe-1"
  exit 0
fi
size=$(wc -c < input.bin)
if [ "$size" -lt 64 ]; then
  exit 1
fi
echo "codec_name=png"
echo "width={width}"
echo "height={height}"
echo "nb_frames=N/A"
echo "format_name=png_pipe"
"#
    )
}

fn ffmpeg_script(ssim: &str) -> String {
    format!(
        r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  echo "ffmpeg version fake-ffmpeg-1"
  exit 0
fi
is_ssim=0
for arg in "$@"; do
  case "$arg" in
    *stats_file=ssim.log*) is_ssim=1 ;;
  esac
done
if [ "$is_ssim" = 1 ]; then
  echo "n:1 Y:1 U:1 V:1 All:{ssim} (99.0)" > ssim.log
  exit 0
fi
size=$(wc -c < input.bin)
if [ "$size" -lt 64 ]; then
  exit 1
fi
filter=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-vf" ]; then
    filter="$arg"
  fi
  prev="$arg"
done
width=$(echo "$filter" | sed -E 's/^scale=([0-9]+):([0-9]+):.*/\1/')
height=$(echo "$filter" | sed -E 's/^scale=([0-9]+):([0-9]+):.*/\2/')
out=""
for arg in "$@"; do
  out="$arg"
done
(
  printf 'FAKE-IMAGE w=%s h=%s\n' "$width" "$height"
  printf 'ARGS'
  for arg in "$@"; do
    printf ' %s' "$arg"
  done
  printf '\n'
) > "$out"
exit 0
"#
    )
}

pub(super) fn setup(probe_width: u32, probe_height: u32, ssim: &str, max_outputs: u32) -> Harness {
    let root = test_root();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let ffprobe_path = write_script(&bin, "ffprobe", &ffprobe_script(probe_width, probe_height));
    let ffmpeg_path = write_script(&bin, "ffmpeg", &ffmpeg_script(ssim));
    let workspace_root = root.path().join("workspaces");
    fs::create_dir_all(&workspace_root).expect("workspace root");
    let bwrap = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: bwrap.clone(),
        wrapper_sha256: file_sha256(&bwrap),
        workspace_root,
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![bin],
    })
    .expect("sandbox");
    let probe_tool = ToolConfig::new(ToolConfigInput {
        role: "ffprobe".into(),
        program: ffprobe_path.clone(),
        version: "fake-ffprobe-1".into(),
        sha256: file_sha256(&ffprobe_path),
        timeout: Duration::from_secs(5),
        version_arg: "-version".into(),
    })
    .expect("ffprobe falso");
    let encode_tool = ToolConfig::new(ToolConfigInput {
        role: "ffmpeg".into(),
        program: ffmpeg_path.clone(),
        version: "fake-ffmpeg-1".into(),
        sha256: file_sha256(&ffmpeg_path),
        timeout: Duration::from_secs(5),
        version_arg: "-version".into(),
    })
    .expect("ffmpeg falso");
    let config = DigestConfig::new(
        digest_limits(max_outputs),
        sandbox,
        vec![probe_tool, encode_tool],
    )
    .expect("config");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    Harness {
        _root: root,
        worker,
        storage,
    }
}

pub(super) fn base_input() -> ImageRecipeInput {
    ImageRecipeInput {
        formats: vec![ImageFormat::Avif, ImageFormat::WebP],
        widths: vec![360, 640],
        jpeg_fallback: false,
        avif_quality: 50,
        webp_quality: 75,
        jpeg_quality: 82,
        quality_threshold_millis: 900,
        max_pixels: 24_000_000,
        max_frames: 1,
        strip_metadata: true,
        normalize_orientation: true,
    }
}

pub(super) fn recipe(input: ImageRecipeInput) -> ImageRecipe {
    ImageRecipe::try_new(input).expect("receita válida")
}

pub(super) async fn put_source(storage: &Storage, raw_path: &str, bytes: Vec<u8>) -> SourceRef {
    let path = ObjectPath::parse(raw_path).expect("path");
    let size = u64::try_from(bytes.len()).expect("u64");
    let digest = sha256_bytes(&bytes);
    let opts = PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: Some(10_000_000),
        precondition: WritePrecondition::CreateOnly,
        expected_size: Some(size),
        expected_digest: Some(digest),
    };
    let info = storage
        .put(path.clone(), Body::from_bytes(Bytes::from(bytes)), opts)
        .await
        .expect("put origem");
    SourceRef::new(path, info.etag, info.size, Some(digest))
}

pub(super) async fn read_object(storage: &Storage, path: &ObjectPath) -> Vec<u8> {
    let (_info, mut stream) = storage
        .get(path, GetOptions::full())
        .await
        .expect("get derivado");
    let mut out = Vec::new();
    while let Some(chunk) = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        out.extend_from_slice(&chunk.expect("chunk"));
    }
    out
}

pub(super) fn png_fixture() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.resize(256, 0);
    bytes
}

pub(super) fn image_set(outcome: &DigestOutcome) -> &ImageSet {
    let set = match &outcome.presentation {
        PresentationMetadata::Image(set) => Some(set),
        _ => None,
    };
    set.expect("presentation deve ser Image")
}
