//! Provas da base 5.0: plano, fencing, CAS, limpeza, sweep e metadados puros.
#![cfg(all(feature = "digest", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    reason = "testes de contrato com backend em memória e dados determinísticos"
)]

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use storage_auy::{
    Body, CopyRecipe, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestRecipe, DigestWorker, Etag, GetOptions, MemoryBackend, Metadata, NetworkPolicy,
    ObjectPath, ObjectState, PresentationMetadata, PutOptions, SandboxConfig, SandboxConfigInput,
    Sha256, SourceRef, Storage, StorageLimits, StorageLimitsInput, WritePrecondition,
};
use tempfile::TempDir;

fn storage_limits() -> StorageLimits {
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
    .expect("limites válidos")
}

fn digest_limits() -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 524_288,
        max_output_bytes: 524_288,
        max_total_output_bytes: 1_048_576,
        max_outputs: 16,
        max_workspace_bytes: 2_097_152,
        max_depth: 2,
        max_timeout: Duration::from_secs(60),
    })
    .expect("limites de digestão válidos")
}

fn config(workspace_root: &std::path::Path) -> DigestConfig {
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: std::path::PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes([0; 32]),
        workspace_root: workspace_root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox válido");
    DigestConfig::new(digest_limits(), sandbox, Vec::new()).expect("config válida")
}

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path válido")
}

fn put_options() -> PutOptions {
    PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    }
}

async fn put_source(storage: &Storage, raw: &str, bytes: &'static [u8]) -> SourceRef {
    let path = path(raw);
    let info = storage
        .put(
            path.clone(),
            Body::from_bytes(Bytes::from_static(bytes)),
            put_options(),
        )
        .await
        .expect("put de origem válido");
    SourceRef::new(path, info.etag, info.size, info.digest)
}

fn etag(raw: &str) -> Etag {
    Etag::try_new(raw.into()).expect("etag válido")
}

#[test]
fn plan_is_deterministic_and_versioned() {
    let source = SourceRef::new(path("doc.bin"), etag("etag-1"), 4, None);
    let recipe = DigestRecipe::Copy(CopyRecipe::new());
    let first =
        storage_auy::DigestPlan::build(source.clone(), &recipe, &digest_limits()).expect("plano 1");
    let second =
        storage_auy::DigestPlan::build(source, &recipe, &digest_limits()).expect("plano 2");
    assert_eq!(first, second);
    assert_eq!(first.schema_version(), 1);
    assert_eq!(first.recipe_id(), "copy");
    assert_eq!(first.recipe_version(), 1);
    assert_eq!(first.planned().len(), 1);
    let output = first.output_path("copy", "bin").expect("path de saída");
    assert!(output.as_str().starts_with("digest/"));
    assert!(!output.as_str().contains("doc"));
}

#[test]
fn source_digest_absent_uses_explicit_etag_size() {
    let base = SourceRef::new(path("a.bin"), etag("etag-1"), 10, None);
    let same = SourceRef::new(path("a.bin"), etag("etag-1"), 10, None);
    let other_etag = SourceRef::new(path("a.bin"), etag("etag-2"), 10, None);
    let other_size = SourceRef::new(path("a.bin"), etag("etag-1"), 11, None);
    let digest = Sha256::from_bytes([7; 32]);
    let with_digest = SourceRef::new(path("a.bin"), etag("etag-1"), 10, Some(digest));
    assert_eq!(base.fingerprint(), same.fingerprint());
    assert_ne!(base.fingerprint(), other_etag.fingerprint());
    assert_ne!(base.fingerprint(), other_size.fingerprint());
    assert_ne!(base.fingerprint(), with_digest.fingerprint());
}

#[tokio::test]
async fn job_rejects_changed_source_etag_without_output() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source = put_source(&storage, "origem.bin", b"conteudo").await;
    let wrong = SourceRef::new(
        source.path().clone(),
        etag("outro-etag"),
        source.size(),
        source.digest().copied(),
    );
    let worker = DigestWorker::new(storage.clone(), config(temp.path())).expect("worker");
    let error = worker
        .execute(DigestJob::new(wrong, DigestRecipe::Copy(CopyRecipe::new())))
        .await
        .expect_err("origem trocada deve falhar");
    assert_eq!(error.code(), "digest.source_changed");
    let entries = std::fs::read_dir(temp.path()).expect("dir");
    assert_eq!(entries.count(), 0);
}

#[tokio::test]
async fn concurrent_jobs_publish_one_output_and_conflict_without_overwrite() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source = put_source(&storage, "origem.bin", b"conteudo").await;
    let worker = DigestWorker::new(storage.clone(), config(temp.path())).expect("worker");
    let first = worker.execute(DigestJob::new(
        source.clone(),
        DigestRecipe::Copy(CopyRecipe::new()),
    ));
    let second = worker.execute(DigestJob::new(
        source.clone(),
        DigestRecipe::Copy(CopyRecipe::new()),
    ));
    let (one, two) = tokio::join!(first, second);
    let one = one.expect("job 1");
    let two = two.expect("job 2");
    assert_eq!(one.outputs.len(), 1);
    assert_eq!(two.outputs.len(), 1);
    assert_eq!(one.outputs[0].path, two.outputs[0].path);
    assert_eq!(one.outputs[0].digest, two.outputs[0].digest);
    assert!(one.idempotent || two.idempotent);
    assert_eq!(one.outputs[0].state, ObjectState::Quarantined);
    assert_eq!(one.outputs[0], two.outputs[0]);

    let plan = worker
        .plan(&source, &DigestRecipe::Copy(CopyRecipe::new()))
        .expect("plano");
    let conflict_path = plan.output_path("copy", "bin").expect("path");
    storage
        .put(
            conflict_path.clone(),
            Body::from_bytes(Bytes::from_static(b"divergente")),
            put_options(),
        )
        .await
        .expect("objeto divergente");
    let error = worker
        .execute(DigestJob::new(
            source,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect_err("saída divergente deve conflitar");
    assert!(matches!(error, DigestError::OutputConflict));
    let (_info, mut stream) = storage
        .get(&conflict_path, GetOptions::full())
        .await
        .expect("objeto preservado");
    let mut bytes = Vec::new();
    while let Some(item) = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        bytes.extend_from_slice(&item.expect("chunk"));
    }
    assert_eq!(bytes, b"divergente");
}

#[tokio::test]
async fn worker_execute_leaves_no_temp_on_error_and_startup_sweeps_stale() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source = put_source(&storage, "origem.bin", b"conteudo").await;
    let worker = DigestWorker::new(storage.clone(), config(temp.path())).expect("worker");
    let plan = worker
        .plan(&source, &DigestRecipe::Copy(CopyRecipe::new()))
        .expect("plano");
    let output = plan.output_path("copy", "bin").expect("path");
    storage
        .put(
            output,
            Body::from_bytes(Bytes::from_static(b"outro")),
            put_options(),
        )
        .await
        .expect("pré-existente");
    let error = worker
        .execute(DigestJob::new(
            source,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect_err("conflito");
    assert!(matches!(error, DigestError::OutputConflict));
    assert_eq!(std::fs::read_dir(temp.path()).expect("dir").count(), 0);

    let stale = temp.path().join("digest-stale-1");
    std::fs::create_dir_all(&stale).expect("stale dir");
    std::fs::write(stale.join("lixo"), b"x").expect("stale file");
    let config = config(temp.path());
    let removed = DigestWorker::sweep_stale(&config).expect("sweep");
    assert_eq!(removed, 1);
    assert!(!stale.exists());
}

#[tokio::test]
async fn copy_outcome_metadata_is_pure_and_presentation_has_no_html() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source = put_source(&storage, "origem.bin", b"<b>x</b>").await;
    let worker = DigestWorker::new(storage, config(temp.path())).expect("worker");
    let outcome = worker
        .execute(DigestJob::new(
            source,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect("outcome");
    assert_eq!(outcome.schema_version, 1);
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.outputs[0].state, ObjectState::Quarantined);
    assert_eq!(outcome.source_digest, outcome.outputs[0].digest);
    assert!(matches!(
        outcome.presentation,
        PresentationMetadata::Copy(_)
    ));
    let debug = format!("{:?}", outcome.presentation);
    assert!(!debug.contains("srcset"));
    assert!(!debug.contains("<picture"));
    assert_eq!(
        outcome.validation.status,
        storage_auy::ValidationStatus::NotApplicable
    );
}

#[tokio::test]
async fn promote_outputs_is_idempotent_and_rejects_tampered_outcome() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source = put_source(&storage, "origem.bin", b"conteudo").await;
    let worker = DigestWorker::new(storage.clone(), config(temp.path())).expect("worker");
    let outcome = worker
        .execute(DigestJob::new(
            source.clone(),
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect("outcome em quarentena");
    assert_eq!(outcome.outputs[0].state, ObjectState::Quarantined);
    let promoted = worker
        .promote_outputs(&outcome)
        .await
        .expect("promoção dos derivados");
    assert_eq!(promoted.len(), 1);
    assert_eq!(promoted[0].state, ObjectState::Ready);
    assert_eq!(promoted[0].etag, outcome.outputs[0].etag);
    assert_eq!(promoted[0].digest, Some(outcome.outputs[0].digest));
    let again = worker
        .promote_outputs(&outcome)
        .await
        .expect("retry idempotente");
    assert_eq!(again[0].etag, outcome.outputs[0].etag);

    let repeated = worker
        .execute(DigestJob::new(
            source,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect("outcome idempotente");
    assert_eq!(repeated.outputs[0].state, ObjectState::Ready);
    let already_ready = worker
        .promote_outputs(&repeated)
        .await
        .expect("Ready confere head");
    assert_eq!(already_ready[0].state, ObjectState::Ready);

    let mut tampered = outcome.clone();
    tampered.outputs[0].etag = etag("tampered");
    let error = worker
        .promote_outputs(&tampered)
        .await
        .expect_err("ETag divergente deve conflitar");
    assert!(matches!(error, DigestError::OutputConflict), "{error}");
    assert_eq!(error.code(), "digest.output_conflict");
}

#[tokio::test]
async fn promote_outputs_partial_failure_keeps_first_and_retry_is_idempotent() {
    let temp = TempDir::new().expect("temp");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let source_a = put_source(&storage, "origem-a.bin", b"primeiro").await;
    let source_b = put_source(&storage, "origem-b.bin", b"segundo").await;
    let worker = DigestWorker::new(storage.clone(), config(temp.path())).expect("worker");
    let outcome_a = worker
        .execute(DigestJob::new(
            source_a,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect("outcome A");
    let outcome_b = worker
        .execute(DigestJob::new(
            source_b,
            DigestRecipe::Copy(CopyRecipe::new()),
        ))
        .await
        .expect("outcome B");
    assert_ne!(outcome_a.outputs[0].path, outcome_b.outputs[0].path);

    let mut partial = outcome_a.clone();
    let good_second = outcome_b.outputs[0].clone();
    let mut bad_second = good_second.clone();
    bad_second.etag = etag("tampered");
    partial.outputs = vec![outcome_a.outputs[0].clone(), bad_second];
    let error = worker
        .promote_outputs(&partial)
        .await
        .expect_err("segundo output divergente deve conflitar");
    assert!(matches!(error, DigestError::OutputConflict), "{error}");

    let first = storage
        .head(&outcome_a.outputs[0].path)
        .await
        .expect("primeiro output promovido");
    assert_eq!(first.state, ObjectState::Ready);
    assert_eq!(first.etag, outcome_a.outputs[0].etag);

    partial.outputs[1] = good_second;
    let retried = worker
        .promote_outputs(&partial)
        .await
        .expect("retry promove o restante com o primeiro já Ready");
    assert_eq!(retried.len(), 2);
    assert!(retried.iter().all(|info| info.state == ObjectState::Ready));
    assert_eq!(retried[0].etag, outcome_a.outputs[0].etag);
    assert_eq!(retried[1].etag, outcome_b.outputs[0].etag);
}

#[test]
fn digest_error_redacts_paths_and_secrets() {
    let error = DigestError::InputInvalid;
    let text = format!("{error} {error:?}");
    assert!(!text.contains("/tmp"));
    assert!(!text.contains("secret"));
    assert_eq!(error.code(), "digest.input_invalid");
    assert_eq!(error.exit_code(), 2);
    assert!(!error.retryable());
    assert!(DigestError::ToolTimeout.retryable());
    assert_eq!(DigestError::ToolTimeout.code(), "digest.tool_timeout");
}
