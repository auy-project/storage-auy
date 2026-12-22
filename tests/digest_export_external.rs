//! Interoperabilidade externa da exportação ZIP AES-256 usando `7z` real.
#![cfg(all(feature = "digest-password-export", feature = "memory"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "teste de interoperabilidade com ferramenta externa e arquivo temporário"
)]

use std::fs;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use sha2::{Digest, Sha256 as Sha256Hasher};
use storage_auy::{
    Body, DigestConfig, DigestJob, DigestLimits, DigestLimitsInput, DigestRecipe, DigestWorker,
    ExportPassword, GetOptions, MemoryBackend, Metadata, NetworkPolicy, ObjectPath,
    PasswordExportFormat, PasswordExportRecipe, PutOptions, SandboxConfig, SandboxConfigInput,
    Sha256, SourceRef, Storage, StorageLimits, StorageLimitsInput, WritePrecondition,
};

const MAX: u64 = 1_048_576;

fn storage() -> Storage {
    let limits = StorageLimits::new(StorageLimitsInput {
        max_object_size: MAX,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    })
    .expect("limites de storage válidos");
    Storage::new(Arc::new(MemoryBackend::new()), limits)
}

fn worker(storage: &Storage, root: &Path) -> DigestWorker {
    let wrapper = fs::read("/usr/bin/bwrap").expect("bwrap presente no host");
    let digest: [u8; 32] = Sha256Hasher::digest(&wrapper).into();
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes(digest),
        workspace_root: root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox válido");
    let limits = DigestLimits::new(DigestLimitsInput {
        max_input_bytes: MAX,
        max_output_bytes: MAX,
        max_total_output_bytes: MAX,
        max_outputs: 1,
        max_workspace_bytes: MAX,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites de digestão válidos");
    let config = DigestConfig::new(limits, sandbox, Vec::new()).expect("config válida");
    DigestWorker::new(storage.clone(), config).expect("worker válido")
}

async fn export(
    storage: &Storage,
    worker: &DigestWorker,
    payload: &[u8],
    password: &str,
) -> Vec<u8> {
    let path = ObjectPath::parse("docs/interop.txt").expect("path válido");
    let info = storage
        .put(
            path,
            Body::from_bytes(Bytes::copy_from_slice(payload)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::Unconditional,
                expected_size: Some(u64::try_from(payload.len()).expect("tamanho")),
                expected_digest: None,
            },
        )
        .await
        .expect("origem gravada");
    let source = SourceRef::new(info.path, info.etag, info.size, info.digest);
    let secret = ExportPassword::try_new(password).expect("senha válida");
    let recipe =
        PasswordExportRecipe::new(PasswordExportFormat::ZipAes256, secret).expect("receita válida");
    let outcome = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await
        .expect("exportação concluída");
    let (_, mut stream) = storage
        .get(&outcome.outputs[0].path, GetOptions::full())
        .await
        .expect("get");
    let mut bytes = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        bytes.extend_from_slice(&item.expect("chunk"));
    }
    bytes
}

#[tokio::test]
#[ignore = "requer 7z instalado para interoperabilidade externa; executar com --ignored"]
async fn password_export_roundtrip_with_external_7z() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage();
    let worker = worker(&storage, workspace.path());
    let payload = b"conteudo verificado por leitor independente 7z\n".repeat(16);
    let password = "interop-7z-secret-2026";
    let bytes = export(&storage, &worker, &payload, password).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let archive_path = dir.path().join("export.zip");
    fs::write(&archive_path, &bytes).expect("arquivo temporário");
    let test = Command::new("7z")
        .arg("t")
        .arg("-y")
        .arg("-bd")
        .arg(format!("-p{password}"))
        .arg(&archive_path)
        .output()
        .expect("7z disponível");
    assert!(test.status.success(), "7z t com senha correta deve passar");
    let wrong = Command::new("7z")
        .arg("t")
        .arg("-y")
        .arg("-bd")
        .arg("-pwrong-password")
        .arg(&archive_path)
        .output()
        .expect("7z disponível");
    assert!(!wrong.status.success(), "7z t com senha errada deve falhar");
    let out_dir = dir.path().join("out");
    fs::create_dir(&out_dir).expect("diretório de extração");
    let extract = Command::new("7z")
        .arg("x")
        .arg("-y")
        .arg("-bd")
        .arg(format!("-p{password}"))
        .arg(format!("-o{}", out_dir.display()))
        .arg(&archive_path)
        .output()
        .expect("7z disponível");
    assert!(
        extract.status.success(),
        "7z x com senha correta deve passar"
    );
    let extracted = fs::read(out_dir.join("content.bin")).expect("content.bin extraído");
    assert_eq!(extracted, payload);
}
