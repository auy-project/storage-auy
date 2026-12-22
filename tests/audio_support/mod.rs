//! Suporte comum dos testes de áudio: sandbox real com ferramentas falsas e storage em memória.
#![allow(
    dead_code,
    clippy::redundant_pub_crate,
    reason = "helpers compartilhados entre os dois binários de teste de áudio"
)]

use std::future::poll_fn;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use sha2::{Digest, Sha256 as Sha256Hasher};
use storage_auy::{
    AudioContainer, AudioRecipe, AudioSet, Body, DigestConfig, DigestError, DigestJob,
    DigestLimits, DigestLimitsInput, DigestOutcome, DigestWorker, GetOptions, MemoryBackend,
    Metadata, NetworkPolicy, ObjectPath, PresentationMetadata, PutOptions, SandboxConfig,
    SandboxConfigInput, Sha256, SourceRef, Storage, StorageLimits, StorageLimitsInput, ToolConfig,
    ToolConfigInput, WritePrecondition,
};

#[cfg(feature = "digest-ai-transcribe")]
use storage_auy::{TranscriptionConfig, TranscriptionPolicy, TranscriptionProvider};

pub(crate) const FFPROBE_SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  echo "ffprobe fake 1.0"
  exit 0
fi
dur=$(sed -n 's/^duration=//p' input.bin | head -n 1)
if [ -z "$dur" ]; then
  echo "invalid input" >&2
  exit 1
fi
printf '%s\n' "$dur"
"#;

pub(crate) const FFMPEG_SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  echo "ffmpeg fake 1.0"
  exit 0
fi
for arg in "$@"; do last="$arg"; done
case " $* " in
  *" libopus "*) ;;
  *) echo "missing libopus" >&2; exit 1 ;;
esac
meta=kept
case " $* " in
  *" -map_metadata -1 "*) meta=stripped ;;
esac
if [ -z "$last" ]; then exit 1; fi
printf 'FAKEAUDIO\nmeta=%s\nargs=%s\n' "$meta" "$*" > "$last"
"#;

pub(crate) const TRANSCRIBE_SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  echo "transcribe fake 1.0"
  exit 0
fi
mode=$(sed -n 's/^transcribe=//p' input.bin | head -n 1)
case "$mode" in
  fail)
    echo "provider secret PII 123.456.789-00" >&2
    exit 1
    ;;
  vtt)
    printf 'WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n<script>alert("x")</script> & <b>bold</b>\n\n00:00:01.000 --> 00:00:02.000\nsegunda fala --> fim\n'
    ;;
  unordered)
    printf 'WEBVTT\n\n00:00:02.000 --> 00:00:03.000\nlate\n\n00:00:01.000 --> 00:00:02.000\nearly\n'
    ;;
  *)
    printf 'transcricao simples PII 123.456.789-00\n'
    ;;
esac
"#;

pub(crate) struct Harness {
    #[allow(dead_code, reason = "mantém o tempdir vivo durante todo o teste")]
    pub(crate) _temp: tempfile::TempDir,
    pub(crate) worker: DigestWorker,
    pub(crate) work_root: PathBuf,
}

fn tempdir() -> tempfile::TempDir {
    // A base ainda monta `extra_ro_binds` antes de `--tmpfs /tmp`; usar `/var/tmp`
    // mantém o diretório de scripts falsos visível dentro do sandbox.
    let mut builder = tempfile::Builder::new();
    builder.prefix("storage-auy-audio-");
    if Path::new("/var/tmp").is_dir() {
        builder.tempdir_in("/var/tmp").expect("tempdir em /var/tmp")
    } else {
        builder.tempdir().expect("tempdir")
    }
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).expect("escrever script");
    let mut permissions = std::fs::metadata(path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("chmod script");
}

pub(crate) fn sha256_file(path: &Path) -> Sha256 {
    let bytes = std::fs::read(path).expect("ler binário");
    let digest: [u8; 32] = Sha256Hasher::digest(&bytes).into();
    Sha256::from_bytes(digest)
}

pub(crate) fn tool(role: &str, program: &Path, version: &str) -> ToolConfig {
    ToolConfig::new(ToolConfigInput {
        role: role.into(),
        program: program.to_path_buf(),
        version: version.into(),
        sha256: sha256_file(program),
        timeout: Duration::from_secs(10),
        version_arg: "-version".into(),
    })
    .expect("tool config")
}

fn harness_inner(roles: &[&str]) -> Harness {
    let temp = tempdir();
    let bin_dir = temp.path().join("bin");
    std::fs::create_dir_all(&bin_dir).expect("bin dir");
    let ffprobe = bin_dir.join("ffprobe");
    let ffmpeg = bin_dir.join("ffmpeg");
    let transcribe = bin_dir.join("transcribe");
    write_script(&ffprobe, FFPROBE_SCRIPT);
    write_script(&ffmpeg, FFMPEG_SCRIPT);
    write_script(&transcribe, TRANSCRIBE_SCRIPT);
    let mut tools = Vec::new();
    for role in roles {
        let (program, version) = if *role == "ffprobe" {
            (&ffprobe, "ffprobe fake 1.0")
        } else if *role == "ffmpeg" {
            (&ffmpeg, "ffmpeg fake 1.0")
        } else {
            (&transcribe, "transcribe fake 1.0")
        };
        tools.push(tool(role, program, version));
    }
    let work_root = temp.path().join("work");
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: wrapper.clone(),
        wrapper_sha256: sha256_file(&wrapper),
        workspace_root: work_root.clone(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![bin_dir],
    })
    .expect("sandbox");
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 4_194_304,
        max_outputs: 8,
        max_workspace_bytes: 8_388_608,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("digest limits");
    let config = DigestConfig::new(limits, sandbox, tools).expect("digest config");
    let storage = Storage::new(
        Arc::new(MemoryBackend::new()),
        StorageLimits::new(StorageLimitsInput {
            max_object_size: 1_048_576,
            max_path_bytes: 512,
            max_metadata_entries: 8,
            max_metadata_key_bytes: 64,
            max_metadata_value_bytes: 256,
            max_metadata_total_bytes: 2048,
            max_list_limit: 1000,
            max_token_bytes: 8192,
            max_ttl_seconds: 31_536_000,
        })
        .expect("storage limits"),
    );
    let worker = DigestWorker::new(storage, config).expect("worker");
    Harness {
        _temp: temp,
        worker,
        work_root,
    }
}

pub(crate) fn harness() -> Harness {
    harness_inner(&["ffprobe", "ffmpeg"])
}

pub(crate) fn harness_with_transcribe() -> Harness {
    harness_inner(&["ffprobe", "ffmpeg", "transcribe"])
}

pub(crate) fn fixture(duration: &str, extra: &str) -> Vec<u8> {
    format!("duration={duration}\n{extra}").into_bytes()
}

pub(crate) async fn source(worker: &DigestWorker, name: &str, bytes: &[u8]) -> SourceRef {
    let path = ObjectPath::parse(name).expect("object path");
    let info = worker
        .storage()
        .put(
            path.clone(),
            Body::from_bytes(Bytes::copy_from_slice(bytes)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::Unconditional,
                expected_size: None,
                expected_digest: None,
            },
        )
        .await
        .expect("put source");
    SourceRef::new(path, info.etag, info.size, info.digest)
}

pub(crate) async fn run(
    worker: &DigestWorker,
    source: &SourceRef,
    recipe: AudioRecipe,
) -> Result<DigestOutcome, DigestError> {
    worker
        .execute(DigestJob::new(source.clone(), recipe.into()))
        .await
}

pub(crate) async fn read_object(worker: &DigestWorker, path: &ObjectPath) -> Vec<u8> {
    let (_, mut stream) = worker
        .storage()
        .get(path, GetOptions::full())
        .await
        .expect("get");
    let mut bytes = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        bytes.extend_from_slice(&item.expect("chunk"));
    }
    bytes
}

pub(crate) fn audio_set(outcome: &DigestOutcome) -> &AudioSet {
    let set = match &outcome.presentation {
        PresentationMetadata::Audio(set) => Some(set),
        _ => None,
    };
    set.expect("apresentação de áudio esperada")
}

pub(crate) fn recipe(containers: &[AudioContainer]) -> AudioRecipe {
    AudioRecipe::new(
        containers,
        48_000,
        1,
        96,
        true,
        60_000,
        AudioRecipe::METADATA_STRIP,
    )
    .expect("receita válida")
}

#[cfg(feature = "digest-ai-transcribe")]
pub(crate) fn transcription(policy: TranscriptionPolicy, label: &str) -> TranscriptionConfig {
    TranscriptionConfig::new(
        policy,
        TranscriptionProvider::Command {
            role: "transcribe".into(),
        },
        "pt-BR",
        label,
        4_000,
    )
    .expect("configuração de transcrição válida")
}

pub(crate) fn tiny_wav() -> Vec<u8> {
    let sample_rate: u32 = 8_000;
    let data_len: u32 = 8_000;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(44 + data_len as usize, 0);
    out
}
