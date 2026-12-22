//! Helpers dos testes de `digest-pdf`: storage, scripts falsos e worker em sandbox real.

#![allow(
    clippy::fn_params_excessive_bools,
    clippy::redundant_pub_crate,
    reason = "helpers pub(super) de teste com opções booleanas explícitas para o worker"
)]

use std::fs;
use std::future::poll_fn;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use sha2::{Digest, Sha256 as Sha256Hasher};
use storage_auy::{
    Body, BodyStream, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestOutcome, DigestRecipe, DigestWorker, DocumentSet, GetOptions, MemoryBackend, Metadata,
    NetworkPolicy, ObjectPath, PdfProfile, PdfRecipe, PresentationMetadata, PutOptions,
    SandboxConfig, SandboxConfigInput, Sha256, SourceRef, Storage, StorageLimits,
    StorageLimitsInput, ToolConfig, ToolConfigInput, WritePrecondition,
};

pub(super) const GS_VERSION: &str = "10.07.1";
pub(super) const VERAPDF_VERSION: &str = "1.30.4";

pub(super) const FAKE_GS: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'GPL Ghostscript 10.07.1'
  exit 0
fi
if [ ! -f input.bin ]; then
  exit 9
fi
{
  printf '%%PDF-1.7\n'
  for arg in "$@"; do
    printf '%%ARG:%s\n' "$arg"
  done
  sed -e '/\/JavaScript/d' -e '/\/JS/d' -e '/\/Launch/d' \
      -e '/\/EmbeddedFile/d' -e '/\/AcroForm/d' input.bin
} > out.pdf
"#;

pub(super) const FAKE_GS_SLOW: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'GPL Ghostscript 10.07.1'
  exit 0
fi
sleep 30
"#;

pub(super) fn sha256_file(path: &Path) -> Sha256 {
    let bytes = fs::read(path).expect("ler binário");
    let value: [u8; 32] = Sha256Hasher::digest(&bytes).into();
    Sha256::from_bytes(value)
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("escrever script");
    let mut permissions = fs::metadata(path).expect("metadata script").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).expect("chmod script");
}

pub(super) fn storage_for_test() -> Storage {
    let limits = StorageLimits::new(StorageLimitsInput {
        max_object_size: 1_048_576,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 3600,
    })
    .expect("limites de storage");
    Storage::new(Arc::new(MemoryBackend::new()), limits)
}

pub(super) fn digest_limits(max_outputs: u32) -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 1_048_576,
        max_outputs,
        max_workspace_bytes: 1_048_576,
        max_depth: 2,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites de digest")
}

fn fake_verapdf_script(mode: &str) -> String {
    let tail = match mode {
        "pass" => {
            r#"printf '%s' '<report><jobs><job><validationReport profileName="PDF" isCompliant="true"></validationReport></job></jobs></report>'
exit 0"#
        }
        "noproof" => {
            r#"printf '%s' '<report><jobs><job><validationReport profileName="PDF"></validationReport></job></jobs></report>'
exit 0"#
        }
        _ => "exit 1",
    };
    format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'veraPDF 1.30.4'
  exit 0
fi
if [ "$1" != "--format" ] || [ "$2" != "xml" ] || [ "$3" != "--flavour" ] || [ "$5" != "out.pdf" ]; then
  exit 8
fi
case "$4" in
  2b|3b|ua1|ua2) ;;
  *) exit 7 ;;
esac
{tail}
"#
    )
}

pub(super) struct Fixture {
    pub(super) temp: tempfile::TempDir,
    pub(super) bin: PathBuf,
    pub(super) gs_path: PathBuf,
    verapdf_path: Option<PathBuf>,
    pub(super) storage: Storage,
    pub(super) source: SourceRef,
}

pub(super) async fn fixture(input: &[u8], gs_body: &str, verapdf_mode: Option<&str>) -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let bin = temp.path().join("bin");
    fs::create_dir(&bin).expect("bin dir");
    let gs_path = bin.join("gs");
    write_executable(&gs_path, gs_body);
    let verapdf_path = verapdf_mode.map(|mode| {
        let path = bin.join("verapdf");
        write_executable(&path, &fake_verapdf_script(mode));
        path
    });
    let storage = storage_for_test();
    let path = ObjectPath::parse("src/doc.pdf").expect("path fonte");
    let info = storage
        .put(
            path.clone(),
            Body::from_bytes(Bytes::copy_from_slice(input)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::CreateOnly,
                expected_size: None,
                expected_digest: None,
            },
        )
        .await
        .expect("put fonte");
    let source = SourceRef::new(path, info.etag, info.size, info.digest);
    Fixture {
        temp,
        bin,
        gs_path,
        verapdf_path,
        storage,
        source,
    }
}

pub(super) fn tool(role: &str, program: &Path, version: &str, timeout: Duration) -> ToolConfig {
    ToolConfig::new(ToolConfigInput {
        role: role.into(),
        program: program.to_path_buf(),
        version: version.into(),
        sha256: sha256_file(program),
        timeout,
        version_arg: "--version".into(),
    })
    .expect("tool config")
}

pub(super) fn fixture_worker(
    fixture: &Fixture,
    gs_timeout: Duration,
    include_verapdf: bool,
) -> DigestWorker {
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: wrapper.clone(),
        wrapper_sha256: sha256_file(&wrapper),
        workspace_root: fixture.temp.path().join("workspaces"),
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![fixture.bin.clone()],
    })
    .expect("sandbox config");
    let mut tools = vec![tool("gs", &fixture.gs_path, GS_VERSION, gs_timeout)];
    if include_verapdf && let Some(path) = &fixture.verapdf_path {
        tools.push(tool(
            "verapdf",
            path,
            VERAPDF_VERSION,
            Duration::from_secs(5),
        ));
    }
    let config = DigestConfig::new(digest_limits(4), sandbox, tools).expect("digest config");
    DigestWorker::new(fixture.storage.clone(), config).expect("worker")
}

pub(super) fn custom_worker(
    fixture: &Fixture,
    wrapper_sha256: Sha256,
    gs_sha256: Sha256,
) -> DigestWorker {
    let wrapper = PathBuf::from("/usr/bin/bwrap");
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper,
        wrapper_sha256,
        workspace_root: fixture.temp.path().join("workspaces"),
        network: NetworkPolicy::Deny,
        extra_ro_binds: vec![fixture.bin.clone()],
    })
    .expect("sandbox custom");
    let gs = ToolConfig::new(ToolConfigInput {
        role: "gs".into(),
        program: fixture.gs_path.clone(),
        version: GS_VERSION.into(),
        sha256: gs_sha256,
        timeout: Duration::from_secs(5),
        version_arg: "--version".into(),
    })
    .expect("tool custom");
    let config = DigestConfig::new(digest_limits(4), sandbox, vec![gs]).expect("config custom");
    DigestWorker::new(fixture.storage.clone(), config).expect("worker custom")
}

pub(super) async fn run_recipe(
    fixture: &Fixture,
    recipe: PdfRecipe,
    include_verapdf: bool,
) -> Result<DigestOutcome, DigestError> {
    let worker = fixture_worker(fixture, Duration::from_secs(5), include_verapdf);
    worker
        .execute(DigestJob::new(
            fixture.source.clone(),
            DigestRecipe::from(recipe),
        ))
        .await
}

pub(super) fn document_set(outcome: &DigestOutcome) -> Option<&DocumentSet> {
    match &outcome.presentation {
        PresentationMetadata::Document(set) => Some(set),
        _ => None,
    }
}

pub(super) async fn fetch(storage: &Storage, path: &ObjectPath) -> Vec<u8> {
    let (_, stream) = storage.get(path, GetOptions::full()).await.expect("get");
    let mut output = Vec::new();
    let mut stream: BodyStream<'_> = stream;
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        output.extend_from_slice(&item.expect("chunk"));
    }
    output
}

pub(super) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && needle.len() <= haystack.len()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

pub(super) fn recorded_args(output: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|line| line.strip_prefix("%ARG:").map(str::to_owned))
        .collect()
}

pub(super) fn base_pdf(extra: &str) -> Vec<u8> {
    format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Lang (pt-BR) /Title (Doc PDF) >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R >> endobj\n{extra}\n%%EOF\n"
    )
    .into_bytes()
}

pub(super) fn recipe(profile: PdfProfile) -> PdfRecipe {
    PdfRecipe::new(profile, false, PdfRecipe::ENCRYPTED_INPUT_REJECT, true, 4).expect("receita pdf")
}
