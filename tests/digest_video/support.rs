//! Helpers dos testes de `digest-video`: worker, storage e scripts falsos no sandbox real.
#![allow(
    dead_code,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::redundant_pub_crate,
    reason = "fixtures determinísticas e scripts falsos no sandbox real; cada binário usa um subconjunto"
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
    DigestConfig, DigestError, DigestLimits, DigestLimitsInput, DigestOutcome, DigestWorker,
    NetworkPolicy, PresentationMetadata, SandboxConfig, SandboxConfigInput, SourceRef, ToolConfig,
    ToolConfigInput, VideoProfile, VideoRecipe, VideoSet,
};
use storage_auy::{
    Body, GetOptions, MemoryBackend, Metadata, ObjectPath, PutOptions, Sha256, Storage,
    StorageLimits, StorageLimitsInput, WritePrecondition,
};

const BWRAP: &str = "/usr/bin/bwrap";
const MISSING_WRAPPER: &str = "/var/tmp/storage-video-wrapper-ausente";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProbeMode {
    Valid,
    Malformed,
    Fail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProbeConfig {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) duration: String,
    pub(super) fps: String,
    pub(super) codec: String,
    pub(super) mode: ProbeMode,
}

impl ProbeConfig {
    pub(super) fn valid_640x360() -> Self {
        Self {
            width: 640,
            height: 360,
            duration: "2.500000".into(),
            fps: "30/1".into(),
            codec: "vp9".into(),
            mode: ProbeMode::Valid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FakeFfmpeg {
    Normal,
    Sleep,
    EnvDump,
    PadPoster { bytes: usize },
}

#[derive(Clone, Debug)]
pub(super) struct LimitsCfg {
    pub(super) max_input_bytes: u64,
    pub(super) max_output_bytes: u64,
    pub(super) max_total_output_bytes: u64,
    pub(super) max_outputs: u32,
    pub(super) max_timeout: Duration,
    pub(super) tool_timeout: Duration,
}

pub(super) fn base_limits() -> LimitsCfg {
    LimitsCfg {
        max_input_bytes: 1_000_000,
        max_output_bytes: 500_000,
        max_total_output_bytes: 2_000_000,
        max_outputs: 8,
        max_timeout: Duration::from_secs(10),
        tool_timeout: Duration::from_secs(5),
    }
}

#[derive(Clone, Debug)]
pub(super) struct Setup {
    pub(super) probe: ProbeConfig,
    pub(super) ffmpeg: FakeFfmpeg,
    pub(super) limits: LimitsCfg,
    pub(super) wrapper_missing: bool,
}

pub(super) fn base_setup() -> Setup {
    Setup {
        probe: ProbeConfig::valid_640x360(),
        ffmpeg: FakeFfmpeg::Normal,
        limits: base_limits(),
        wrapper_missing: false,
    }
}

pub(super) struct Harness {
    pub(super) _root: TempDir,
    pub(super) worker: DigestWorker,
    pub(super) storage: Storage,
    pub(super) workspace_root: PathBuf,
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

pub(super) fn test_root() -> TempDir {
    TempBuilder::new()
        .prefix("storage-video-")
        .tempdir_in("/var/tmp")
        .expect("tempdir fora de /tmp para não ser sombreado pelo tmpfs do sandbox")
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    let value: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(value)
}

pub(super) fn file_sha256(path: &Path) -> Sha256 {
    sha256_bytes(&fs::read(path).expect("ler binário"))
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("escrever script");
    let mut permissions = fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("chmod");
    path
}

fn ffprobe_script(probe: &ProbeConfig) -> String {
    let body = match probe.mode {
        ProbeMode::Valid => format!(
            "echo \"codec_name={codec}\"\necho \"width={width}\"\necho \"height={height}\"\n\
             echo \"avg_frame_rate={fps}\"\necho \"duration={duration}\"\n",
            codec = probe.codec,
            width = probe.width,
            height = probe.height,
            fps = probe.fps,
            duration = probe.duration,
        ),
        ProbeMode::Malformed => "echo \"width=abc\"\necho \"duration=nope\"\n".into(),
        ProbeMode::Fail => "exit 1\n".into(),
    };
    format!(
        r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  [ "$#" -eq 1 ] || exit 1
  echo "ffprobe version fake-ffprobe-1"
  exit 0
fi
expected='-v error -select_streams v:0 -show_entries format=duration:stream=codec_name,width,height,avg_frame_rate -of default=noprint_wrappers=1 input.bin'
if [ "$*" != "$expected" ]; then
  exit 1
fi
size=$(wc -c < input.bin)
if [ "$size" -lt 1 ]; then
  exit 1
fi
{body}"#
    )
}

fn ffmpeg_script(behavior: FakeFfmpeg) -> String {
    if matches!(behavior, FakeFfmpeg::Sleep) {
        return r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  [ "$#" -eq 1 ] || exit 1
  echo "ffmpeg version fake-ffmpeg-1"
  exit 0
fi
sleep 30
exit 1
"#
        .into();
    }
    let writer = match behavior {
        FakeFfmpeg::Normal | FakeFfmpeg::Sleep => r#"{
  printf 'FAKE-VIDEO scale=%s\n' "$scale"
  printf 'ARGS'
  for arg in "$@"; do printf ' %s' "$arg"; done
  printf '\n'
} > "$out"
exit 0
"#
        .to_owned(),
        FakeFfmpeg::EnvDump => r#"{
  printf 'FAKE-VIDEO scale=%s\n' "$scale"
  printf 'ARGS'
  for arg in "$@"; do printf ' %s' "$arg"; done
  printf '\n'
} > "$out"
{
  printf 'ENV\n'
  env
  printf 'NETROUTE\n'
  if [ -r /proc/net/route ]; then cat /proc/net/route; else echo NO_ROUTE_FILE; fi
} >> "$out"
exit 0
"#
        .to_owned(),
        FakeFfmpeg::PadPoster { bytes } => format!(
            r#"case "$out" in
  *.jpg)
    {{
      printf 'FAKE-POSTER\n'
      count=0
      while [ "$count" -lt {bytes} ]; do
        printf 'P'
        count=$((count + 1))
      done
      printf '\n'
    }} > "$out"
    ;;
  *)
    {{
      printf 'FAKE-VIDEO scale=%s\n' "$scale"
      printf 'ARGS'
      for arg in "$@"; do printf ' %s' "$arg"; done
      printf '\n'
    }} > "$out"
    ;;
esac
exit 0
"#
        ),
    };
    format!(
        r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  [ "$#" -eq 1 ] || exit 1
  echo "ffmpeg version fake-ffmpeg-1"
  exit 0
fi
size=$(wc -c < input.bin)
if [ "$size" -lt 1 ]; then
  exit 1
fi
out=""
prev=""
scale="none"
for arg in "$@"; do
  out="$arg"
  if [ "$prev" = "-vf" ]; then scale="$arg"; fi
  prev="$arg"
done
{writer}"#
    )
}

pub(super) fn setup(probe: ProbeConfig) -> Harness {
    setup_with(Setup {
        probe,
        ..base_setup()
    })
}

pub(super) fn setup_missing_wrapper(probe: ProbeConfig) -> Harness {
    setup_with(Setup {
        probe,
        wrapper_missing: true,
        ..base_setup()
    })
}

pub(super) fn setup_with(setup: Setup) -> Harness {
    let root = test_root();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let ffprobe_path = write_script(&bin, "ffprobe", &ffprobe_script(&setup.probe));
    let ffmpeg_path = write_script(&bin, "ffmpeg", &ffmpeg_script(setup.ffmpeg));
    let workspace_root = root.path().join("workspaces");
    fs::create_dir_all(&workspace_root).expect("workspace root");
    let (wrapper, wrapper_sha) = if setup.wrapper_missing {
        (PathBuf::from(MISSING_WRAPPER), sha256_bytes(b"missing"))
    } else {
        let path = PathBuf::from(BWRAP);
        let sha = file_sha256(&path);
        (path, sha)
    };
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper,
        wrapper_sha256: wrapper_sha,
        workspace_root: workspace_root.clone(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![bin],
    })
    .expect("sandbox");
    let probe_tool = ToolConfig::new(ToolConfigInput {
        role: "ffprobe".into(),
        program: ffprobe_path.clone(),
        version: "fake-ffprobe-1".into(),
        sha256: file_sha256(&ffprobe_path),
        timeout: setup.limits.tool_timeout,
        version_arg: "-version".into(),
    })
    .expect("ffprobe falso");
    let encode_tool = ToolConfig::new(ToolConfigInput {
        role: "ffmpeg".into(),
        program: ffmpeg_path.clone(),
        version: "fake-ffmpeg-1".into(),
        sha256: file_sha256(&ffmpeg_path),
        timeout: setup.limits.tool_timeout,
        version_arg: "-version".into(),
    })
    .expect("ffmpeg falso");
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: setup.limits.max_input_bytes,
        max_output_bytes: setup.limits.max_output_bytes,
        max_total_output_bytes: setup.limits.max_total_output_bytes,
        max_outputs: setup.limits.max_outputs,
        max_workspace_bytes: setup
            .limits
            .max_output_bytes
            .saturating_mul(8)
            .max(setup.limits.max_output_bytes),
        max_depth: 1,
        max_timeout: setup.limits.max_timeout,
    })
    .expect("limites de digest");
    let config = DigestConfig::new(limits, sandbox, vec![probe_tool, encode_tool]).expect("config");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    Harness {
        _root: root,
        worker,
        storage,
        workspace_root,
    }
}

#[allow(
    clippy::struct_excessive_bools,
    clippy::struct_field_names,
    reason = "helper de teste espelha os campos explícitos da receita de vídeo"
)]
#[derive(Clone, Debug)]
pub(super) struct RecipeArgs {
    pub(super) profiles: Vec<VideoProfile>,
    pub(super) max_width: u32,
    pub(super) max_height: u32,
    pub(super) crf: u8,
    pub(super) audio_bitrate_kbps: u32,
    pub(super) max_duration_ms: u64,
    pub(super) max_frames: u64,
    pub(super) max_pixels: u64,
    pub(super) max_bytes: u64,
    pub(super) strip_metadata: bool,
    pub(super) poster: bool,
    pub(super) poster_max_pixels: u64,
}

impl RecipeArgs {
    pub(super) fn base() -> Self {
        Self {
            profiles: vec![VideoProfile::WebmAv1Opus],
            max_width: 640,
            max_height: 360,
            crf: 32,
            audio_bitrate_kbps: 96,
            max_duration_ms: 10_000,
            max_frames: 100_000,
            max_pixels: 1_000_000_000,
            max_bytes: 1_000_000,
            strip_metadata: true,
            poster: false,
            poster_max_pixels: 1_000_000,
        }
    }

    pub(super) fn build(&self) -> Result<VideoRecipe, DigestError> {
        VideoRecipe::new(
            &self.profiles,
            self.max_width,
            self.max_height,
            self.crf,
            self.audio_bitrate_kbps,
            self.max_duration_ms,
            self.max_frames,
            self.max_pixels,
            self.max_bytes,
            self.strip_metadata,
            self.poster,
            self.poster_max_pixels,
            VideoRecipe::subtitles_none(),
        )
    }
}

pub(super) fn base_recipe() -> VideoRecipe {
    RecipeArgs::base().build().expect("receita base")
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

pub(super) fn video_fixture() -> Vec<u8> {
    let mut bytes = b"FAKE-VIDEO-CONTAINER".to_vec();
    bytes.resize(256, 0);
    bytes
}

pub(super) fn video_set(outcome: &DigestOutcome) -> &VideoSet {
    let set = match &outcome.presentation {
        PresentationMetadata::Video(set) => Some(set),
        _ => None,
    };
    set.expect("presentation deve ser Video")
}

pub(super) fn assert_handling_and_variants(set: &VideoSet, handling: &str, variants: usize) {
    assert_eq!(set.metadata_handling.as_str(), handling);
    assert_eq!(set.variants.len(), variants);
}
