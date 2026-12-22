//! Testes de contrato da extração ZIP (`digest-zip`).
#![cfg(all(feature = "digest-zip", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "testes determinísticos com fixtures ZIP construídas localmente e backend em memória"
)]

#[path = "digest_zip/support.rs"]
mod support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::timeout;

use storage_auy::{
    ArchiveEntryStatus, ArchivePolicy, DigestJob, DigestRecipe, DigestWorker, MemoryBackend,
    ObjectState, Storage, ValidationStatus,
};
use support::{
    EntrySpec, PendingGetBackend, archive_set, build_worker, config, corrupt_entry_data,
    digest_limits, entries, execute_fixture, execute_fixture_with, limits_with,
    patch_duplicate_names, policy, read_output, recipe, recipe_with, seed_source_at,
    storage_limits, wait_for_workspace, zip_bytes,
};

fn error_code(
    result: Result<storage_auy::DigestOutcome, storage_auy::DigestError>,
) -> &'static str {
    result.expect_err("erro esperado").code()
}

#[tokio::test]
async fn zip_extracts_entries_as_individual_quarantined_objects() {
    let first = b"primeiro conteudo do arquivo";
    let second = b"segundo conteudo repetido ".repeat(8);
    let fixture = zip_bytes(&[
        EntrySpec::stored("docs/primeiro.txt", first),
        EntrySpec::stored("segundo.bin", &second).deflated(),
    ]);
    let run = execute_fixture(&fixture, recipe()).await;
    let outcome = run.result.expect("extração válida");
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(outcome.warnings.is_empty());
    assert_eq!(outcome.outputs.len(), 2);
    let set = archive_set(&outcome);
    assert!(!set.partial);
    assert_eq!(set.entries.len(), 2);
    for (index, expected) in [first, second.as_slice()].into_iter().enumerate() {
        let entry = &set.entries[index];
        let output = &outcome.outputs[index];
        let variant = format!("entry-{index}");
        assert_eq!(entry.index, u32::try_from(index).expect("índice"));
        assert_eq!(entry.status, ArchiveEntryStatus::Extracted);
        assert_eq!(entry.size, u64::try_from(expected.len()).expect("tamanho"));
        assert_eq!(entry.variant.as_deref(), Some(variant.as_str()));
        assert_eq!(entry.digest.as_ref(), Some(&output.digest));
        assert_eq!(output.variant.as_ref(), variant.as_str());
        assert_eq!(output.media_type.as_str(), "application/octet-stream");
        assert_eq!(output.state, ObjectState::Quarantined);
        assert!(output.path.as_str().starts_with("digest/"));
        assert!(output.path.as_str().contains("/zip/"));
        assert!(output.path.as_str().ends_with(&format!("/{variant}.bin")));
        assert!(!output.path.as_str().contains("primeiro"));
        assert!(!output.path.as_str().contains("pacote-original"));
        assert_eq!(
            read_output(&run.storage, &outcome, &variant).await,
            expected
        );
    }
    assert!(entries(&run.workspace_root).is_empty());
}

#[tokio::test]
async fn zip_rejects_traversal_absolute_symlink_and_duplicates() {
    let duplicate = patch_duplicate_names(zip_bytes(&[
        EntrySpec::stored("dup-a.txt", b"a"),
        EntrySpec::stored("dup-b.txt", b"b"),
    ]));
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "traversal",
            zip_bytes(&[EntrySpec::stored("../escape.txt", b"x")]),
        ),
        (
            "absolute",
            zip_bytes(&[EntrySpec::stored("/etc/evil.txt", b"x")]),
        ),
        (
            "drive",
            zip_bytes(&[EntrySpec::stored("C:/windows/evil.txt", b"x")]),
        ),
        (
            "unc",
            zip_bytes(&[EntrySpec::stored("//servidor/share/evil", b"x")]),
        ),
        (
            "backslash",
            zip_bytes(&[EntrySpec::stored("dir\\evil.txt", b"x")]),
        ),
        (
            "control",
            zip_bytes(&[EntrySpec::stored("evil\nname.txt", b"x")]),
        ),
        (
            "symlink",
            zip_bytes(&[EntrySpec::stored("link", b"/etc/passwd").with_unix_mode(0o120_777)]),
        ),
        ("duplicate", duplicate),
    ];
    for (label, fixture) in cases {
        let run = execute_fixture(&fixture, recipe()).await;
        assert_eq!(error_code(run.result), "digest.input_invalid", "{label}");
        assert!(
            entries(&run.workspace_root).is_empty(),
            "{label} deixou workspace residual"
        );
    }
}

#[tokio::test]
async fn zip_rejects_bomb_ratio_and_entry_limit() {
    let zeros = vec![b'0'; 65_536];
    let bomb = zip_bytes(&[EntrySpec::stored("zeros.bin", &zeros).deflated()]);
    let mut bomb_policy = policy();
    bomb_policy.max_compression_ratio = 10;
    bomb_policy.max_total_bytes = 131_072;
    let run = execute_fixture(&bomb, recipe_with(bomb_policy)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");
    assert!(entries(&run.workspace_root).is_empty());

    let many = zip_bytes(&[
        EntrySpec::stored("a.bin", b"a"),
        EntrySpec::stored("b.bin", b"b"),
        EntrySpec::stored("c.bin", b"c"),
    ]);
    let mut entry_policy = policy();
    entry_policy.max_entries = 2;
    let run = execute_fixture(&many, recipe_with(entry_policy)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");

    let run = execute_fixture_with(&many, recipe(), limits_with(2, 1_000_000, 2_000_000)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");
}

#[tokio::test]
async fn zip_limits_total_bytes_and_nested_depth() {
    let chunk = vec![b'x'; 100];
    let pair = zip_bytes(&[
        EntrySpec::stored("um.bin", &chunk),
        EntrySpec::stored("dois.bin", &chunk),
    ]);
    let mut total_policy = policy();
    total_policy.max_total_bytes = 150;
    let run = execute_fixture(&pair, recipe_with(total_policy)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");

    let run = execute_fixture_with(&pair, recipe(), limits_with(8, 100, 150)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");

    let deep = zip_bytes(&[EntrySpec::stored("deep.txt", b"conteudo profundo")]);
    let middle = zip_bytes(&[
        EntrySpec::stored("mid.txt", b"conteudo medio"),
        EntrySpec::stored("inner.zip", &deep),
    ]);
    let outer = zip_bytes(&[
        EntrySpec::stored("outer.zip", &middle),
        EntrySpec::stored("plain.txt", b"conteudo plano"),
    ]);
    let mut reject = policy();
    reject.nested = ArchivePolicy::NESTED_REJECT;
    let run = execute_fixture(&outer, recipe_with(reject)).await;
    assert_eq!(error_code(run.result), "digest.input_invalid");

    let mut shallow = policy();
    shallow.nested = ArchivePolicy::nested_allow(1);
    let run = execute_fixture(&outer, recipe_with(shallow)).await;
    assert_eq!(error_code(run.result), "digest.limit_exceeded");

    let mut allowed = policy();
    allowed.nested = ArchivePolicy::nested_allow(2);
    let run = execute_fixture(&outer, recipe_with(allowed)).await;
    let outcome = run.result.expect("aninhamento permitido até 2");
    let set = archive_set(&outcome);
    assert!(!set.partial);
    assert_eq!(set.entries.len(), 3);
    assert_eq!(outcome.outputs.len(), 3);
    let mut contents = Vec::new();
    for entry in &set.entries {
        assert_eq!(entry.status, ArchiveEntryStatus::Extracted);
        let variant = entry.variant.as_deref().expect("variante");
        let bytes = read_output(&run.storage, &outcome, variant).await;
        contents.push(String::from_utf8(bytes).expect("UTF-8"));
    }
    contents.sort();
    assert_eq!(
        contents,
        vec![
            "conteudo medio".to_owned(),
            "conteudo plano".to_owned(),
            "conteudo profundo".to_owned(),
        ]
    );

    let mut too_deep = policy();
    too_deep.nested = ArchivePolicy::nested_allow(5);
    let run = execute_fixture(&outer, recipe_with(too_deep)).await;
    assert_eq!(error_code(run.result), "digest.config_invalid");
}

#[tokio::test]
async fn zip_encrypted_requires_explicit_policy() {
    let fixture = zip_bytes(&[
        EntrySpec::stored("plain.txt", b"conteudo claro"),
        EntrySpec::stored("secret.txt", b"segredo").encrypted(),
    ]);
    let run = execute_fixture(&fixture, recipe()).await;
    assert_eq!(error_code(run.result), "digest.input_invalid");

    let mut skipping = policy();
    skipping.encrypted_entries = ArchivePolicy::ENCRYPTED_SKIP_WITH_REPORT;
    let run = execute_fixture(&fixture, recipe_with(skipping.clone())).await;
    let outcome = run.result.expect("skip explícito com relatório");
    let set = archive_set(&outcome);
    assert!(set.partial);
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.outputs[0].variant.as_ref(), "entry-0");
    assert_eq!(outcome.warnings.len(), 1);
    assert_eq!(outcome.warnings[0].code, "digest.archive_partial");
    assert_eq!(set.entries.len(), 2);
    assert_eq!(set.entries[0].status, ArchiveEntryStatus::Extracted);
    assert_eq!(set.entries[1].status, ArchiveEntryStatus::Skipped);
    assert!(set.entries[1].variant.is_none());
    assert!(set.entries[1].digest.is_none());
    assert_eq!(set.entries[1].size, 7);
    assert_eq!(
        read_output(&run.storage, &outcome, "entry-0").await,
        b"conteudo claro"
    );

    let only_encrypted = zip_bytes(&[EntrySpec::stored("secret.txt", b"segredo").encrypted()]);
    let run = execute_fixture(&only_encrypted, recipe_with(skipping.clone())).await;
    assert_eq!(error_code(run.result), "digest.input_invalid");
}

#[tokio::test]
async fn zip_partial_report_on_entry_failure() {
    let corrupt = b"CONTEUDO-CORROMPIDO-UNICO-9f2c";
    let valid = b"conteudo valido";
    let fixture = zip_bytes(&[
        EntrySpec::stored("corrompe.bin", corrupt),
        EntrySpec::stored("valido.txt", valid),
    ]);
    let corrupted = corrupt_entry_data(fixture, corrupt);
    let run = execute_fixture(&corrupted, recipe()).await;
    let outcome = run.result.expect("resultado parcial com entrada válida");
    let set = archive_set(&outcome);
    assert!(set.partial);
    assert_eq!(outcome.outputs.len(), 1);
    assert_eq!(outcome.outputs[0].variant.as_ref(), "entry-1");
    assert_eq!(outcome.warnings.len(), 1);
    assert_eq!(outcome.warnings[0].code, "digest.archive_partial");
    assert_eq!(set.entries.len(), 2);
    assert_eq!(set.entries[0].status, ArchiveEntryStatus::Rejected);
    assert!(set.entries[0].variant.is_none());
    assert!(set.entries[0].digest.is_none());
    assert_eq!(set.entries[1].status, ArchiveEntryStatus::Extracted);
    assert_eq!(set.entries[1].variant.as_deref(), Some("entry-1"));
    assert_eq!(
        set.entries[1].digest.as_ref(),
        Some(&outcome.outputs[0].digest)
    );
    assert_eq!(read_output(&run.storage, &outcome, "entry-1").await, valid);
}

#[tokio::test]
async fn zip_cleanup_on_cancel_and_no_outside_write() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_root = temp.path().join("workspaces");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = build_worker(&storage, digest_limits(), &workspace_root);
    let escaped = temp.path().join("escaped.txt");
    let absolute_name = escaped.to_string_lossy().into_owned();
    let fixtures = [
        zip_bytes(&[EntrySpec::stored(&absolute_name, b"mal")]),
        zip_bytes(&[EntrySpec::stored("../escape-2.txt", b"mal")]),
    ];
    for (index, fixture) in fixtures.iter().enumerate() {
        let source = seed_source_at(&storage, &format!("incoming/fora-{index}.zip"), fixture).await;
        let result = worker
            .execute(DigestJob::new(source, DigestRecipe::from(recipe())))
            .await;
        assert_eq!(error_code(result), "digest.input_invalid");
        assert!(!escaped.exists());
        assert!(!temp.path().join("escape-2.txt").exists());
        assert!(!workspace_root.join("escaped.txt").exists());
        assert!(entries(&workspace_root).is_empty());
    }

    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_root = temp.path().join("workspaces");
    let storage = Storage::new(Arc::new(PendingGetBackend::new()), storage_limits());
    let worker = build_worker(&storage, digest_limits(), &workspace_root);
    let fixture = zip_bytes(&[EntrySpec::stored("ok.txt", b"ok")]);
    let source = seed_source_at(&storage, "incoming/cancel.zip", &fixture).await;
    let job = DigestJob::new(source, DigestRecipe::from(recipe()));
    let handle = tokio::spawn(async move { worker.execute(job).await });
    let entered = timeout(Duration::from_secs(5), wait_for_workspace(&workspace_root)).await;
    assert!(
        entered.is_ok(),
        "workspace deveria existir antes do cancelamento"
    );
    assert!(!entries(&workspace_root).is_empty());
    handle.abort();
    let joined = handle.await;
    assert!(joined.is_err(), "tarefa cancelada não deve concluir");
    assert!(entries(&workspace_root).is_empty());
}

#[tokio::test]
async fn zip_startup_sweep_removes_crash_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    fs::create_dir(root.join("digest-crash-1")).expect("dir crash");
    fs::write(root.join("digest-crash-1/input.bin"), b"x").expect("arquivo crash");
    fs::write(root.join("digest-crash-file"), b"x").expect("arquivo crash");
    fs::create_dir(root.join("keep-dir")).expect("dir manter");
    fs::write(root.join("keep.txt"), b"x").expect("arquivo manter");
    let config = config(root);
    let removed = DigestWorker::sweep_stale(&config).expect("sweep");
    assert_eq!(removed, 2);
    assert!(!root.join("digest-crash-1").exists());
    assert!(!root.join("digest-crash-file").exists());
    assert!(root.join("keep-dir").exists());
    assert!(root.join("keep.txt").exists());
}

#[tokio::test]
async fn zip_concurrent_output_uses_cas() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_root = temp.path().join("workspaces");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = build_worker(&storage, digest_limits(), &workspace_root);
    let fixture = zip_bytes(&[
        EntrySpec::stored("a.bin", b"conteudo a"),
        EntrySpec::stored("b.bin", b"conteudo b"),
    ]);
    let source = seed_source_at(&storage, "incoming/cas.zip", &fixture).await;
    let first = worker
        .execute(DigestJob::new(source.clone(), DigestRecipe::from(recipe())))
        .await
        .expect("primeira execução");
    assert!(!first.idempotent);
    let second = worker
        .execute(DigestJob::new(source.clone(), DigestRecipe::from(recipe())))
        .await
        .expect("segunda execução idempotente");
    assert!(second.idempotent);
    assert_eq!(first.outputs.len(), second.outputs.len());
    for (left, right) in first.outputs.iter().zip(second.outputs.iter()) {
        assert_eq!(left.path, right.path);
        assert_eq!(left.digest, right.digest);
        assert_eq!(left.size, right.size);
        assert_eq!(left.state, ObjectState::Quarantined);
    }

    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_root = temp.path().join("workspaces");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = build_worker(&storage, digest_limits(), &workspace_root);
    let source = seed_source_at(&storage, "incoming/cas-concorrente.zip", &fixture).await;
    let left = worker.clone();
    let right = worker.clone();
    let left_source = source.clone();
    let right_source = source;
    let (first, second) = tokio::join!(
        left.execute(DigestJob::new(left_source, DigestRecipe::from(recipe()),)),
        right.execute(DigestJob::new(right_source, DigestRecipe::from(recipe()),)),
    );
    let first = first.expect("execução concorrente A");
    let second = second.expect("execução concorrente B");
    assert_ne!(first.idempotent, second.idempotent);
    assert_eq!(first.outputs.len(), second.outputs.len());
    for (left, right) in first.outputs.iter().zip(second.outputs.iter()) {
        assert_eq!(left.path, right.path);
        assert_eq!(left.digest, right.digest);
        assert_eq!(left.state, ObjectState::Quarantined);
        let info = storage.head(&left.path).await.expect("objeto publicado");
        assert_eq!(info.state, ObjectState::Quarantined);
    }
    assert!(entries(&workspace_root).is_empty());
}

#[tokio::test]
async fn zip_never_executes_entries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let marker = temp.path().join("executed-marker");
    let script = format!("#!/bin/sh\ntouch '{}'\necho executado\n", marker.display());
    let script_bytes = script.as_bytes();
    let binary = b"\x7fELF\x02\x01\x01\x00conteudo binario";
    let fixture = zip_bytes(&[
        EntrySpec::stored("run.sh", script_bytes).with_unix_mode(0o100_755),
        EntrySpec::stored("binario.bin", binary),
    ]);
    let run = execute_fixture(&fixture, recipe()).await;
    let outcome = run.result.expect("extração sem execução");
    assert_eq!(outcome.outputs.len(), 2);
    assert!(!marker.exists(), "entrada executável nunca deve rodar");
    for output in &outcome.outputs {
        assert_eq!(output.media_type.as_str(), "application/octet-stream");
        assert_eq!(output.state, ObjectState::Quarantined);
    }
    assert_eq!(
        read_output(&run.storage, &outcome, "entry-0").await,
        script_bytes
    );
    assert_eq!(read_output(&run.storage, &outcome, "entry-1").await, binary);
    assert_eq!(entries(run.temp.path()).len(), 1);
    assert!(entries(&run.workspace_root).is_empty());
}

#[tokio::test]
async fn zip_large_synthetic_archive_bounded() {
    let data = vec![b'A'; 16_384];
    let names: Vec<String> = (0..24)
        .map(|index| format!("grande/arquivo-{index}.bin"))
        .collect();
    let specs: Vec<EntrySpec<'_>> = names
        .iter()
        .map(|name| EntrySpec::stored(name.as_str(), &data))
        .collect();
    let fixture = zip_bytes(&specs);
    let mut chosen = policy();
    chosen.max_entries = 32;
    chosen.max_total_bytes = 512 * 1024;
    let run = execute_fixture_with(
        &fixture,
        recipe_with(chosen),
        limits_with(32, 64 * 1024, 1024 * 1024),
    )
    .await;
    let outcome = run.result.expect("arquivo sintético extraído");
    assert_eq!(outcome.outputs.len(), 24);
    let set = archive_set(&outcome);
    assert!(!set.partial);
    assert_eq!(set.entries.len(), 24);
    assert!(set.entries.iter().all(|entry| entry.size == 16_384));
    let total: u64 = set.entries.iter().map(|entry| entry.size).sum();
    assert_eq!(total, 24 * 16_384);
    let sample = read_output(&run.storage, &outcome, "entry-23").await;
    assert_eq!(sample.len(), 16_384);
    assert!(entries(&run.workspace_root).is_empty());
}
