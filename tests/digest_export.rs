//! Testes da exportação ZIP AES-256 com senha de abertura.
#![cfg(all(feature = "digest-password-export", feature = "memory"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "testes de integração com arquivos temporários, leitor ZIP e 7z externo opcional"
)]

use std::future::poll_fn;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::task::yield_now;
use tokio::time::timeout;

use bytes::Bytes;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};
use storage_auy::{
    BackendGet, BackendInfo, BackendKey, BackendList, BackendPut, Body, BodyStream, BoxFuture,
    ByteRange, Capabilities, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestRecipe, DigestWorker, Error, ExportPassword, GetOptions, ListStream, MemoryBackend,
    Metadata, NetworkPolicy, ObjectPath, ObjectState, PasswordExportFormat, PasswordExportRecipe,
    PresentationMetadata, PutOptions, SandboxConfig, SandboxConfigInput, Sha256, SourceRef,
    Storage, StorageBackend, StorageLimits, StorageLimitsInput, ValidationStatus,
    WritePrecondition,
};

const WORKSPACE_BUDGET: u64 = 1_048_576;
const STORAGE_MAX: u64 = 1_048_576;

fn storage_limits(max_object_size: u64) -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    })
    .expect("limites de storage válidos")
}

fn storage(max_object_size: u64) -> Storage {
    Storage::new(
        Arc::new(MemoryBackend::new()),
        storage_limits(max_object_size),
    )
}

fn digest_limits(max_input: u64, max_output: u64) -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: max_input,
        max_output_bytes: max_output,
        max_total_output_bytes: max_output,
        max_outputs: 1,
        max_workspace_bytes: WORKSPACE_BUDGET,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites de digestão válidos")
}

fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    let digest: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(digest)
}

fn sandbox(workspace_root: &Path) -> SandboxConfig {
    let wrapper = std::fs::read("/usr/bin/bwrap").expect("bwrap presente no host");
    let digest: [u8; 32] = Sha256Hasher::digest(&wrapper).into();
    SandboxConfig::new(SandboxConfigInput {
        wrapper: PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes(digest),
        workspace_root: workspace_root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox válido")
}

fn worker(
    storage: &Storage,
    max_input: u64,
    max_output: u64,
    workspace_root: &Path,
) -> DigestWorker {
    let config = DigestConfig::new(
        digest_limits(max_input, max_output),
        sandbox(workspace_root),
        Vec::new(),
    )
    .expect("config válida");
    DigestWorker::new(storage.clone(), config).expect("worker válido")
}

fn recipe(password: &str) -> PasswordExportRecipe {
    let secret = ExportPassword::try_new(password).expect("senha válida");
    PasswordExportRecipe::new(PasswordExportFormat::ZipAes256, secret).expect("receita válida")
}

async fn seed_source(storage: &Storage, raw_path: &str, bytes: &[u8]) -> SourceRef {
    let path = ObjectPath::parse(raw_path).expect("path válido");
    let info = storage
        .put(
            path,
            Body::from_bytes(Bytes::copy_from_slice(bytes)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::Unconditional,
                expected_size: Some(u64::try_from(bytes.len()).expect("tamanho")),
                expected_digest: None,
            },
        )
        .await
        .expect("origem gravada");
    SourceRef::new(info.path, info.etag, info.size, info.digest)
}

async fn drain(mut stream: BodyStream<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.extend_from_slice(&item.expect("chunk"));
    }
    out
}

async fn read_quarantine(storage: &Storage, path: &ObjectPath) -> Vec<u8> {
    let (info, stream) = storage.get(path, GetOptions::full()).await.expect("get");
    assert_eq!(info.state, ObjectState::Quarantined);
    drain(stream).await
}

fn entries(root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(root) else {
        return names;
    };
    for entry in read_dir.flatten() {
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names
}

async fn export_once(
    storage: &Storage,
    worker: &DigestWorker,
    raw_path: &str,
    payload: &[u8],
    password: &str,
) -> (storage_auy::DigestOutcome, Vec<u8>) {
    let source = seed_source(storage, raw_path, payload).await;
    let digest_recipe = DigestRecipe::from(recipe(password));
    let outcome = worker
        .execute(DigestJob::new(source, digest_recipe))
        .await
        .expect("exportação concluída");
    let output = &outcome.outputs[0];
    let bytes = read_quarantine(storage, &output.path).await;
    (outcome, bytes)
}

fn password_error(secret: &str) -> Option<DigestError> {
    ExportPassword::try_new(secret).err()
}

async fn wait_for_workspace(root: &Path) {
    while entries(root).is_empty() {
        yield_now().await;
    }
}

#[tokio::test]
async fn password_export_roundtrip_with_standard_reader() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage(STORAGE_MAX);
    let worker = worker(&storage, STORAGE_MAX, STORAGE_MAX, workspace.path());
    let payload = b"linha 1\nlinha 2\nconteudo de exportacao com senha\n".repeat(32);
    let password = "correct-horse-battery-staple-2026";
    let (outcome, bytes) = export_once(
        &storage,
        &worker,
        "privado/nome-original.txt",
        &payload,
        password,
    )
    .await;
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.outputs[0].variant.as_ref(), "export");
    assert_eq!(outcome.outputs[0].media_type.as_str(), "application/zip");
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).expect("ZIP válido");
    assert_eq!(archive.len(), 1);
    let names: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("nome UTF-8").into_owned())
        .collect();
    assert_eq!(names, vec!["content.bin".to_owned()]);
    let mut entry = archive
        .by_name_decrypt("content.bin", password.as_bytes())
        .expect("senha correta abre a entrada");
    let mut extracted = Vec::new();
    entry.read_to_end(&mut extracted).expect("conteúdo legível");
    assert_eq!(extracted, payload);
    assert_eq!(sha256_bytes(&bytes), outcome.outputs[0].digest);
    assert_eq!(
        u64::try_from(bytes.len()).expect("len"),
        outcome.outputs[0].size
    );
}

#[tokio::test]
async fn wrong_or_empty_password_is_error_generic() {
    let empty = password_error("").expect("senha vazia rejeitada");
    assert_eq!(empty.code(), "digest.config_invalid");
    assert!(!format!("{empty:?} {empty}").contains("senha"));
    let long_secret = "SENHA-LONGA-CANARIO-9f2c".repeat(20);
    let too_long = password_error(&long_secret).expect("senha longa rejeitada");
    assert_eq!(too_long.code(), "digest.limit_exceeded");
    let rendered = format!("{too_long:?} {too_long}");
    assert!(!rendered.contains("SENHA-LONGA-CANARIO-9f2c"));
    assert!(ExportPassword::try_new(&"z".repeat(256)).is_ok());

    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage(STORAGE_MAX);
    let worker = worker(&storage, STORAGE_MAX, STORAGE_MAX, workspace.path());
    let correct = "senha-correta-2026";
    let wrong = "senha-errada-2026";
    let (outcome, bytes) =
        export_once(&storage, &worker, "docs/arquivo.txt", b"conteudo", correct).await;
    assert_eq!(outcome.outputs.len(), 1);
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).expect("ZIP válido");
    let error_text = match archive.by_name_decrypt("content.bin", wrong.as_bytes()) {
        Ok(mut entry) => {
            let mut out = Vec::new();
            let error = entry
                .read_to_end(&mut out)
                .expect_err("senha errada não decifra");
            format!("{error} {error:?}")
        }
        Err(error) => format!("{error} {error:?}"),
    };
    assert!(!error_text.contains(wrong));
    assert!(!error_text.contains(correct));
}

#[tokio::test]
async fn password_never_appears_in_files_names_metadata_logs_or_errors() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage(STORAGE_MAX);
    let worker = worker(&storage, STORAGE_MAX, STORAGE_MAX, workspace.path());
    let canary = "SENHA-CANARIO-nao-vaze-9c41";
    let payload = b"dados privados de origem";
    let source = seed_source(&storage, "privado/nome-original-secreto.txt", payload).await;
    let export_recipe = recipe(canary);
    let recipe_debug = format!("{export_recipe:?}");
    assert!(!recipe_debug.contains(canary));
    assert!(recipe_debug.contains("<redacted>"));
    let digest_recipe = DigestRecipe::from(export_recipe);
    let outcome = worker
        .execute(DigestJob::new(source, digest_recipe))
        .await
        .expect("exportação concluída");
    let outcome_debug = format!("{outcome:?}");
    assert!(!outcome_debug.contains(canary));
    assert!(!format!("{:?}", outcome.presentation).contains(canary));
    assert!(!format!("{:?}", outcome.validation).contains(canary));
    let output = &outcome.outputs[0];
    let path_text = output.path.as_str();
    assert!(!path_text.contains(canary));
    assert!(!path_text.contains("privado"));
    assert!(!path_text.contains("nome-original-secreto"));
    assert_eq!(output.variant.as_ref(), "export");
    assert!(entries(workspace.path()).is_empty());
    let bytes = read_quarantine(&storage, &output.path).await;
    assert!(!bytes.windows(canary.len()).any(|w| w == canary.as_bytes()));
    assert!(
        !bytes
            .windows("nome-original-secreto".len())
            .any(|w| w == b"nome-original-secreto")
    );
    let archive = zip::ZipArchive::new(Cursor::new(&bytes)).expect("ZIP válido");
    let names: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("nome UTF-8").into_owned())
        .collect();
    assert_eq!(names, vec!["content.bin".to_owned()]);
    let oversize = format!("{canary}{}", "x".repeat(300));
    let error = password_error(&oversize).expect("senha longa rejeitada");
    assert!(!format!("{error:?} {error}").contains(canary));
}

struct PendingStream;

impl Stream for PendingStream {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

struct PendingGetBackend {
    inner: Arc<MemoryBackend>,
}

impl StorageBackend for PendingGetBackend {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        StorageBackend::put(self.inner.as_ref(), key, body, opts)
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            let (info, stream) = StorageBackend::get(self.inner.as_ref(), key, range).await?;
            drop(stream);
            let pending: BodyStream<'_> = Box::pin(PendingStream);
            Ok((info, pending))
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        StorageBackend::head(self.inner.as_ref(), key)
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        StorageBackend::delete(self.inner.as_ref(), key)
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        StorageBackend::list(self.inner.as_ref(), query)
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: storage_auy::Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        StorageBackend::promote(self.inner.as_ref(), from, to, observed)
    }
}

#[tokio::test]
async fn export_streaming_limits_and_cleanup_on_error_cancel() {
    let ws_input = tempfile::tempdir().expect("tempdir");
    let storage_input = storage(STORAGE_MAX);
    let big = vec![b'x'; 512];
    let source = seed_source(&storage_input, "docs/grande.bin", &big).await;
    let worker_input = worker(&storage_input, 128, STORAGE_MAX, ws_input.path());
    let error = worker_input
        .execute(DigestJob::new(
            source,
            DigestRecipe::from(recipe("senha-limite")),
        ))
        .await
        .expect_err("entrada acima do limite");
    assert_eq!(error.code(), "digest.limit_exceeded");
    assert!(entries(ws_input.path()).is_empty());
    assert!(matches!(error, DigestError::LimitExceeded));

    let ws_output = tempfile::tempdir().expect("tempdir");
    let storage_output = storage(STORAGE_MAX);
    let source = seed_source(&storage_output, "docs/pequeno.bin", b"conteudo pequeno").await;
    let worker_output = worker(&storage_output, STORAGE_MAX, 64, ws_output.path());
    let digest_recipe = DigestRecipe::from(recipe("senha-saida"));
    let plan = worker_output
        .plan(&source, &digest_recipe)
        .expect("plano válido");
    let expected_path = plan.output_path("export", "zip").expect("path do plano");
    let error = worker_output
        .execute(DigestJob::new(source, digest_recipe))
        .await
        .expect_err("saída acima do limite");
    assert!(matches!(error, DigestError::LimitExceeded));
    assert!(matches!(
        storage_output.head(&expected_path).await,
        Err(Error::NotFound)
    ));
    assert!(entries(ws_output.path()).is_empty());

    let ws_cancel = tempfile::tempdir().expect("tempdir");
    let inner = Arc::new(MemoryBackend::new());
    let storage_cancel = Storage::new(
        Arc::new(PendingGetBackend {
            inner: Arc::clone(&inner),
        }),
        storage_limits(STORAGE_MAX),
    );
    let source = seed_source(&storage_cancel, "cancel/fonte.bin", b"conteudo").await;
    let worker_cancel = worker(&storage_cancel, STORAGE_MAX, STORAGE_MAX, ws_cancel.path());
    let job = DigestJob::new(source, DigestRecipe::from(recipe("senha-cancel")));
    let handle = tokio::spawn(async move { worker_cancel.execute(job).await });
    let root = ws_cancel.path().to_path_buf();
    let entered = timeout(Duration::from_secs(5), wait_for_workspace(&root)).await;
    assert!(
        entered.is_ok(),
        "workspace temporário deveria existir antes do cancelamento"
    );
    assert!(!entries(&root).is_empty());
    handle.abort();
    let joined = handle.await;
    assert!(joined.is_err(), "tarefa cancelada não deve concluir");
    assert!(entries(&root).is_empty());
}

#[tokio::test]
async fn export_enters_quarantine() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage(STORAGE_MAX);
    let worker = worker(&storage, STORAGE_MAX, STORAGE_MAX, workspace.path());
    let source = seed_source(&storage, "docs/quarentena.txt", b"conteudo em quarentena").await;
    let digest_recipe = DigestRecipe::from(recipe("senha-quarentena"));
    let plan = worker.plan(&source, &digest_recipe).expect("plano válido");
    let expected = plan.output_path("export", "zip").expect("path esperado");
    let outcome = worker
        .execute(DigestJob::new(source, digest_recipe))
        .await
        .expect("exportação concluída");
    assert_eq!(outcome.outputs.len(), 1);
    let output = &outcome.outputs[0];
    assert_eq!(output.path, expected);
    assert_eq!(output.state, ObjectState::Quarantined);
    assert_eq!(output.variant.as_ref(), "export");
    assert_eq!(output.media_type.as_str(), "application/zip");
    assert!(!outcome.idempotent);
    let head = storage.head(&output.path).await.expect("head do derivado");
    assert_eq!(head.state, ObjectState::Quarantined);
    assert_eq!(head.digest, Some(output.digest));
    assert_eq!(head.size, output.size);
    let bytes = read_quarantine(&storage, &output.path).await;
    assert_eq!(sha256_bytes(&bytes), output.digest);
}

#[tokio::test]
async fn password_export_does_not_claim_at_rest_equivalence() {
    let workspace = tempfile::tempdir().expect("tempdir");
    let storage = storage(STORAGE_MAX);
    let worker = worker(&storage, STORAGE_MAX, STORAGE_MAX, workspace.path());
    let (outcome, bytes) = export_once(
        &storage,
        &worker,
        "docs/compat.txt",
        b"conteudo",
        "senha-compat",
    )
    .await;
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(!outcome.validation.is_certified());
    assert!(outcome.validation.validator.is_none());
    assert!(!outcome.validation.limitations.is_empty());
    let text = outcome
        .validation
        .limitations
        .iter()
        .map(Box::as_ref)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(text.contains("compatibilidade"));
    assert!(text.contains("encrypt-at-rest"));
    assert!(text.contains("kdf"));
    assert!(text.contains("offline"));
    let mut checked = false;
    if let PresentationMetadata::PasswordExport(set) = &outcome.presentation {
        checked = true;
        assert_eq!(set.format.as_ref(), "zip-aes256");
        assert_eq!(set.entry_count, 1);
        assert_eq!(set.bytes, outcome.outputs[0].size);
        assert_eq!(set.digest, outcome.outputs[0].digest);
        assert_eq!(sha256_bytes(&bytes), set.digest);
    }
    assert!(checked, "apresentação deveria ser PasswordExport");
}
