//! Fixtures compartilhados dos testes de `digest-docs` (sandbox real, fakes de ferramenta).

#![allow(
    clippy::redundant_pub_crate,
    clippy::too_many_arguments,
    dead_code,
    reason = "fixtures compartilhados por caminho em dois crates de teste; cada alvo usa um subconjunto"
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
use storage_auy::{
    Body, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput, DigestOutcome,
    DigestRecipe, DigestWorker, DocumentInputFormat, DocumentOutput, DocumentRecipe, GetOptions,
    MemoryBackend, Metadata, NetworkPolicy, ObjectPath, PutOptions, SandboxConfig,
    SandboxConfigInput, Sha256, SourceRef, Storage, StorageLimits, StorageLimitsInput, ToolConfig,
    ToolConfigInput, WritePrecondition,
};
use tempfile::TempDir;

pub(crate) const FAKE_LO_VERSION: &str = "fake-libreoffice 1.0";
pub(crate) const FAKE_VERAPDF_VERSION: &str = "fake-verapdf 1.0";

pub(crate) const FAKE_LO: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  printf '%s\n' 'fake-libreoffice 1.0'
  exit 0
fi
fmt=""
out=""
input=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --convert-to) fmt="$2"; shift 2 ;;
    --outdir) out="$2"; shift 2 ;;
    -version) shift ;;
    --headless|--norestore|--nolockcheck|--nodefault|--nofirststartwizard) shift ;;
    --infilter=*) shift ;;
    *) input="$1"; shift ;;
  esac
done
[ -n "$input" ] || exit 3
[ -n "$out" ] || exit 4
mkdir -p "$out" || exit 5
case "$fmt" in
  html*) cp "$input" "$out/input.html" ;;
  pdf*) { printf '%%PDF-1.7\n'; cat "$input"; } > "$out/input.pdf" ;;
  docx*) cp "$input" "$out/input.docx" ;;
  odt*) cp "$input" "$out/input.odt" ;;
  *) exit 6 ;;
esac
"#;

pub(crate) const FAKE_LO_SLOW: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  printf '%s\n' 'fake-libreoffice 1.0'
  exit 0
fi
sleep 30
"#;

pub(crate) const FAKE_VERAPDF_PASS: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  printf '%s\n' 'fake-verapdf 1.0'
  exit 0
fi
[ "$1" = "--flavour" ] || exit 8
[ "$3" = "document.pdf" ] || exit 8
case "$2" in
  2b|3b|ua1|ua2) exit 0 ;;
  *) exit 7 ;;
esac
"#;

pub(crate) const FAKE_VERAPDF_FAIL: &str = r#"#!/bin/sh
if [ "$1" = "-version" ]; then
  printf '%s\n' 'fake-verapdf 1.0'
  exit 0
fi
[ "$1" = "--flavour" ] || exit 8
[ "$3" = "document.pdf" ] || exit 8
exit 1
"#;

pub(crate) fn storage_limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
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
    .expect("limites de storage válidos")
}

pub(crate) fn digest_limits() -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 1_048_576,
        max_outputs: 8,
        max_workspace_bytes: 1_048_576,
        max_depth: 2,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites de digestão válidos")
}

pub(crate) fn limits_with(
    max_output_bytes: u64,
    max_outputs: u32,
    max_timeout: Duration,
) -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 1_048_576,
        max_output_bytes,
        max_total_output_bytes: max_output_bytes.max(1_048_576),
        max_outputs,
        max_workspace_bytes: max_output_bytes.max(1_048_576),
        max_depth: 2,
        max_timeout,
    })
    .expect("limites customizados válidos")
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    let value: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(value)
}

pub(crate) fn sha256_file(path: &Path) -> Sha256 {
    sha256_bytes(&fs::read(path).expect("leitura para hash"))
}

pub(crate) fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("script");
    let mut permissions = fs::metadata(path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).expect("chmod");
}

pub(crate) fn html_recipe(outputs: Vec<DocumentOutput>) -> DocumentRecipe {
    recipe(DocumentInputFormat::Html, outputs)
}

pub(crate) fn recipe(
    input_format: DocumentInputFormat,
    outputs: Vec<DocumentOutput>,
) -> DocumentRecipe {
    DocumentRecipe {
        input_format,
        outputs,
        title: Some("Título seguro".into()),
        language: Some("pt-BR".into()),
        strip_metadata: false,
        sanitize_links: true,
        max_pages: 10,
        max_bytes: 1_048_576,
    }
}

pub(crate) struct Env {
    pub temp: TempDir,
    pub storage: Storage,
    pub bin: PathBuf,
}

impl Env {
    pub(crate) fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let bin = temp.path().join("bin");
        fs::create_dir(&bin).expect("bin dir");
        let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
        Self { temp, storage, bin }
    }

    pub(crate) fn workspace_root(&self) -> PathBuf {
        self.temp.path().join("workspaces")
    }

    pub(crate) fn worker(&self, limits: DigestLimits, tools: Vec<ToolConfig>) -> DigestWorker {
        let sandbox = SandboxConfig::new(SandboxConfigInput {
            wrapper: PathBuf::from("/usr/bin/bwrap"),
            wrapper_sha256: sha256_file(Path::new("/usr/bin/bwrap")),
            workspace_root: self.workspace_root(),
            network: NetworkPolicy::Deny,
            extra_ro_binds: vec![self.bin.clone()],
        })
        .expect("sandbox válido");
        let config = DigestConfig::new(limits, sandbox, tools).expect("config válida");
        DigestWorker::new(self.storage.clone(), config).expect("worker")
    }

    pub(crate) fn tool(
        &self,
        role: &str,
        program_name: &str,
        body: &str,
        version: &str,
        version_arg: &str,
        timeout: Duration,
    ) -> ToolConfig {
        let path = self.bin.join(program_name);
        write_executable(&path, body);
        ToolConfig::new(ToolConfigInput {
            role: role.into(),
            program: path,
            version: version.into(),
            sha256: sha256_file(&self.bin.join(program_name)),
            timeout,
            version_arg: version_arg.into(),
        })
        .expect("tool config válida")
    }

    pub(crate) fn fake_libreoffice(&self) -> ToolConfig {
        self.tool(
            "libreoffice",
            "fake-lo",
            FAKE_LO,
            FAKE_LO_VERSION,
            "-version",
            Duration::from_secs(5),
        )
    }

    pub(crate) fn fake_verapdf(&self, body: &str) -> ToolConfig {
        self.tool(
            "verapdf",
            "fake-verapdf",
            body,
            FAKE_VERAPDF_VERSION,
            "-version",
            Duration::from_secs(5),
        )
    }

    pub(crate) async fn put_source(&self, raw: &str, bytes: &[u8]) -> SourceRef {
        let path = ObjectPath::parse(raw).expect("path");
        let info = self
            .storage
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
            .expect("put origem");
        SourceRef::new(path, info.etag, info.size, info.digest)
    }

    pub(crate) async fn run(
        &self,
        worker: &DigestWorker,
        recipe: DocumentRecipe,
        raw: &str,
        bytes: &[u8],
    ) -> Result<DigestOutcome, DigestError> {
        let source = self.put_source(raw, bytes).await;
        worker
            .execute(DigestJob::new(
                source,
                DigestRecipe::Document(Box::new(recipe)),
            ))
            .await
    }

    pub(crate) async fn read_output(&self, outcome: &DigestOutcome, variant: &str) -> Vec<u8> {
        let output = outcome
            .outputs
            .iter()
            .find(|item| item.variant.as_ref() == variant)
            .expect("variante presente");
        let (_info, mut stream) = self
            .storage
            .get(&output.path, GetOptions::full())
            .await
            .expect("get saída");
        let mut bytes = Vec::new();
        while let Some(item) = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
            bytes.extend_from_slice(&item.expect("chunk"));
        }
        bytes
    }
}
