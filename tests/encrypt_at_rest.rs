//! Testes de integração da cifra em repouso (`encrypt-at-rest`).
#![cfg(all(feature = "encrypt-at-rest", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "testes de integração com dados determinísticos e backend em memória"
)]

use std::sync::Arc;

use bytes::Bytes;
use storage_auy::{
    BackendArea, BackendKey, Body, ByteRange, EncryptedBackend, EncryptedConfig,
    EncryptedConfigInput, EncryptedKeyring, Error, GetOptions, ListLimit, ListOptions,
    MemoryBackend, ObjectState, PutOptions, StorageBackend, WritePrecondition,
};

#[path = "encrypt_at_rest_support/cases.rs"]
mod cases;
#[path = "encrypt_at_rest_support/support.rs"]
mod support;
use support::*;

#[tokio::test]
async fn roundtrip_put_head_get_range_delete() {
    cases::roundtrip_put_head_get_range_delete().await;
}

#[tokio::test]
async fn physical_name_has_no_path_name_extension_media_or_state() {
    cases::physical_name_has_no_path_name_extension_media_or_state().await;
}

#[tokio::test]
async fn tampered_chunk_or_truncated_is_error() {
    cases::tampered_chunk_or_truncated_is_error().await;
}

#[tokio::test]
async fn wrong_key_or_wrong_layout_key_fails() {
    let memory = Arc::new(MemoryBackend::new());
    let dynamic: Arc<dyn StorageBackend> = memory.clone();
    let backend =
        EncryptedBackend::new(dynamic, config(keyring(1, 0x11), 64, 4096)).expect("backend");
    let p = path("wrong.bin");
    let payload = b"wrong-key-payload";
    let info = backend_put(&backend, BackendArea::Quarantine, &p, payload).await;
    let wrong_key_arc: Arc<dyn StorageBackend> = memory.clone();
    let wrong_key =
        EncryptedBackend::new(wrong_key_arc, config(keyring(2, 0x22), 64, 4096)).expect("wrong");
    let key = BackendKey::new(BackendArea::Quarantine, p.clone());
    assert!(matches!(
        wrong_key.head(key.clone()).await,
        Err(Error::IntegrityMismatch)
    ));
    assert!(matches!(
        backend_get(&wrong_key, key.clone()).await,
        Err(Error::IntegrityMismatch)
    ));
    let wrong_layout_arc: Arc<dyn StorageBackend> = memory.clone();
    let wrong_layout = EncryptedBackend::new(
        wrong_layout_arc,
        config_with(keyring(1, 0x11), [0x99; 32], "tests", 64, 4096),
    )
    .expect("layout");
    assert!(matches!(
        wrong_layout.head(key.clone()).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        backend_get(&wrong_layout, key.clone()).await,
        Err(Error::NotFound)
    ));
    let prev = keyring(2, 0x22)
        .with_previous(1, [0x11; 32])
        .expect("previous");
    let prev_arc: Arc<dyn StorageBackend> = memory.clone();
    let with_previous = EncryptedBackend::new(prev_arc, config(prev, 64, 4096)).expect("prev");
    assert_eq!(
        with_previous
            .head(key.clone())
            .await
            .expect("head prev")
            .etag,
        info.etag
    );
    assert_eq!(
        backend_get(&with_previous, key).await.expect("get prev"),
        payload
    );
}

#[tokio::test]
async fn range_decrypts_only_covering_chunks() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("range-chunks.bin");
    let payload: Vec<u8> = (0_u16..256)
        .map(|value| u8::try_from(value % 251).unwrap())
        .collect();
    storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from(payload.clone())),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    let physical = inner_entries(&memory, BackendArea::Quarantine).await[0]
        .path
        .clone();
    let mut raw = inner_raw(&memory, BackendArea::Quarantine, &physical).await;
    let last = raw.len().checked_sub(1).unwrap();
    raw[last] ^= 0x01;
    inner_overwrite(&memory, BackendArea::Quarantine, &physical, raw).await;
    let inside = ByteRange::new(10, 100).expect("range");
    let (_, stream) = storage
        .get(
            &p,
            GetOptions {
                range: Some(inside),
            },
        )
        .await
        .expect("range cobre só chunks válidos");
    assert_eq!(drain(stream).await.expect("drain"), payload[10..110]);
    let tail = ByteRange::new(200, 40).expect("range cauda");
    assert!(matches!(
        storage.get(&p, GetOptions { range: Some(tail) }).await,
        Err(Error::IntegrityMismatch)
    ));
}

#[tokio::test]
async fn plaintext_etag_size_and_digest_are_consistent() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("digest.bin");
    let payload = b"plaintext-consistency-check";
    let digest = storage_auy::Sha256::from_bytes(sha256(payload));
    let expected_etag = format!("sha256:{}", digest.to_hex());
    let opts = PutOptions {
        media_type: Some(media("text/plain")),
        metadata: metadata(&[("kind", "report")]),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: Some(digest),
    };
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::copy_from_slice(payload)),
            opts,
        )
        .await
        .expect("put");
    assert_eq!(info.etag.as_str(), expected_etag);
    assert_eq!(info.digest, Some(digest));
    assert_eq!(info.size, u64::try_from(payload.len()).unwrap());
    let head = storage.head(&p).await.expect("head");
    assert_eq!(head.etag.as_str(), expected_etag);
    assert_eq!(head.digest, Some(digest));
    assert_eq!(head.size, info.size);
    let entries = inner_entries(&memory, BackendArea::Quarantine).await;
    assert_eq!(entries.len(), 1);
    assert_ne!(entries[0].digest, Some(digest));
    assert_ne!(entries[0].size, info.size);
}

#[tokio::test]
async fn rotation_accepts_previous_key_and_reencrypt_explicit() {
    cases::rotation_accepts_previous_key_and_reencrypt_explicit().await;
}

#[tokio::test]
async fn concurrent_rotation_and_promote_do_not_mix_versions() {
    let memory = Arc::new(MemoryBackend::new());
    let slow = Arc::new(YieldingBackend { inner: memory });
    let dyn_slow: Arc<dyn StorageBackend> = slow.clone();
    let backend_old =
        EncryptedBackend::new(dyn_slow.clone(), config(keyring(1, 0x11), 64, 4096)).expect("old");
    let p = path("race.bin");
    let payload = b"concurrent-rotation-promote-payload-0123456789";
    let info = backend_put(&backend_old, BackendArea::Quarantine, &p, payload).await;
    let kr2 = keyring(2, 0x22).with_previous(1, [0x11; 32]).expect("kr2");
    let backend_rot =
        Arc::new(EncryptedBackend::new(dyn_slow, config(kr2.clone(), 64, 4096)).expect("rot"));
    let storage_backend: Arc<dyn StorageBackend> = backend_rot.clone();
    let storage_rot = storage_auy::Storage::new(storage_backend, limits(4096));
    let rotate = backend_rot.reencrypt_object(BackendArea::Quarantine, p.clone(), kr2.clone());
    let promote = storage_rot.promote(&p, &info.etag);
    let (rot_res, prom_res) = tokio::join!(rotate, promote);
    assert!(
        rot_res.is_ok() || prom_res.is_ok(),
        "rotação={rot_res:?} promoção={prom_res:?}"
    );
    if let Err(error) = &rot_res {
        assert!(matches!(
            error,
            Error::StateConflict | Error::PreconditionFailed
        ));
    }
    if let Err(error) = &prom_res {
        assert!(matches!(error, Error::StateConflict));
    }
    let head = storage_rot.head(&p).await.expect("head final");
    assert_eq!(head.etag, info.etag);
    assert_eq!(head.size, u64::try_from(payload.len()).unwrap());
    if prom_res.is_ok() {
        assert_eq!(head.state, ObjectState::Ready);
    } else {
        assert_eq!(head.state, ObjectState::Quarantined);
    }
    let (_, stream) = storage_rot
        .get(&p, GetOptions::full())
        .await
        .expect("get final");
    assert_eq!(drain(stream).await.expect("drain"), payload);
}

#[tokio::test]
async fn no_plaintext_metadata_or_media_type_in_backend() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("private/document.txt");
    let opts = PutOptions {
        media_type: Some(media("text/plain")),
        metadata: metadata(&[("subject", "classified-metadata-marker")]),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    storage
        .put(
            p,
            Body::from_bytes(Bytes::from_static(b"classified-payload-marker")),
            opts,
        )
        .await
        .expect("put");
    let entries = inner_entries(&memory, BackendArea::Quarantine).await;
    assert_eq!(entries.len(), 1);
    assert!(entries[0].media_type.is_none());
    assert!(entries[0].metadata.is_empty());
    let raw = inner_raw(&memory, BackendArea::Quarantine, &entries[0].path).await;
    for needle in [
        b"text/plain".as_slice(),
        b"classified-metadata-marker".as_slice(),
        b"classified-payload-marker".as_slice(),
    ] {
        assert!(!contains(&raw, needle));
    }
}

#[tokio::test]
async fn debug_never_prints_keys() {
    let keyring_value = EncryptedKeyring::new(4, [0xa5; 32])
        .expect("kr")
        .with_previous(1, [0x5a; 32])
        .expect("prev");
    assert!(format!("{keyring_value:?}").contains("<redacted>"));
    let input = EncryptedConfigInput {
        keyring: keyring_value.clone(),
        layout_key: [0x3c; 32],
        namespace: "debug-ns".into(),
        chunk_bytes: 64,
        max_object_size: 4096,
    };
    let input_debug = format!("{input:?}");
    let config_value = EncryptedConfig::new(input).expect("config");
    let config_debug = format!("{config_value:?}");
    let memory = Arc::new(MemoryBackend::new());
    let dynamic: Arc<dyn StorageBackend> = memory;
    let backend = EncryptedBackend::new(dynamic, config_value).expect("backend");
    let backend_debug = format!("{backend:?}");
    for text in [
        input_debug,
        config_debug,
        format!("{keyring_value:?}"),
        backend_debug,
    ] {
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("a5a5a5"));
        assert!(!text.contains("5a5a5a"));
        assert!(!text.contains("3c3c3c"));
        assert!(!text.contains("debug-ns"));
    }
}

#[tokio::test]
async fn no_plaintext_fallback() {
    let valid_keyring = keyring(1, 0x11);
    let bad_chunk = EncryptedConfig::new(EncryptedConfigInput {
        keyring: valid_keyring.clone(),
        layout_key: [0x5a; 32],
        namespace: "tests".into(),
        chunk_bytes: 0,
        max_object_size: 1024,
    });
    assert!(matches!(bad_chunk, Err(Error::ConfigInvalid)));
    let bad_max = EncryptedConfig::new(EncryptedConfigInput {
        keyring: valid_keyring.clone(),
        layout_key: [0x5a; 32],
        namespace: "tests".into(),
        chunk_bytes: 64,
        max_object_size: 0,
    });
    assert!(matches!(bad_max, Err(Error::ConfigInvalid)));
    let bad_ns = EncryptedConfig::new(EncryptedConfigInput {
        keyring: valid_keyring.clone(),
        layout_key: [0x5a; 32],
        namespace: "".into(),
        chunk_bytes: 64,
        max_object_size: 1024,
    });
    assert!(matches!(bad_ns, Err(Error::ConfigInvalid)));
    assert!(matches!(
        EncryptedKeyring::new(0, [0x11; 32]),
        Err(Error::ConfigInvalid)
    ));
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("fallback.bin");
    let marker = b"NEVER-PLAINTEXT-FALLBACK-MARKER";
    storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(marker)),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    let physical = inner_entries(&memory, BackendArea::Quarantine).await[0]
        .path
        .clone();
    let mut raw = inner_raw(&memory, BackendArea::Quarantine, &physical).await;
    assert!(!contains(&raw, marker));
    raw[40] ^= 0xff;
    inner_overwrite(&memory, BackendArea::Quarantine, &physical, raw).await;
    assert!(matches!(
        storage.head(&p).await,
        Err(Error::IntegrityMismatch)
    ));
    assert!(matches!(
        storage.get(&p, GetOptions::full()).await,
        Err(Error::IntegrityMismatch)
    ));
}

#[tokio::test]
async fn list_filters_and_sorts_by_logical_path() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 32, 4096), 4096);
    for name in ["a/1.bin", "b/2.bin", "b/3.bin", "c/4.bin"] {
        storage
            .put(
                path(name),
                Body::from_bytes(Bytes::from_static(b"x")),
                put_options(WritePrecondition::Unconditional),
            )
            .await
            .expect("put");
    }
    assert_eq!(
        inner_entries(&memory, BackendArea::Quarantine).await.len(),
        4
    );
    let filtered = collect_list(storage.list(ListOptions {
        prefix: Some(path("b")),
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await
    .into_iter()
    .map(Result::unwrap)
    .map(|item| item.path)
    .collect::<Vec<_>>();
    assert_eq!(filtered, vec![path("b/2.bin"), path("b/3.bin")]);
    let paged = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: Some(path("b/2.bin")),
        limit: ListLimit::try_new(2).expect("limit"),
    }))
    .await
    .into_iter()
    .map(Result::unwrap)
    .map(|item| item.path)
    .collect::<Vec<_>>();
    assert_eq!(paged, vec![path("b/3.bin"), path("c/4.bin")]);
}

#[tokio::test]
async fn overhead_fixed_header_is_bounded() {
    let payload = vec![0x42_u8; 65_536];
    let (memory, _backend, storage) =
        encrypted_memory(config(keyring(1, 0x11), 16_384, 1_048_576), 1_048_576);
    let p = path("measure/object.bin");
    for _ in 0..50 {
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::copy_from_slice(&payload)),
                put_options(WritePrecondition::Unconditional),
            )
            .await
            .expect("put");
        let (_, stream) = storage.get(&p, GetOptions::full()).await.expect("get");
        assert_eq!(drain(stream).await.expect("drain"), payload);
    }
    let entries = inner_entries(&memory, BackendArea::Quarantine).await;
    let physical_size = entries[0].size;
    let plaintext_size = u64::try_from(payload.len()).unwrap();
    let overhead = physical_size.checked_sub(plaintext_size).unwrap();
    assert_eq!(overhead, 199);
    assert!(overhead.saturating_mul(100) < plaintext_size);
}

#[cfg(feature = "disk")]
#[tokio::test]
async fn backend_contract_suite_memory_disk_and_s3_wrapped() {
    use storage_auy::{DiskBackend, DiskConfig};

    let temp = tempfile::tempdir().expect("tempdir");
    let disk = Arc::new(
        DiskBackend::open(DiskConfig {
            root: temp.path().join("store"),
            lock_dir: temp.path().join("locks"),
            create_missing: true,
            sync_on_commit: false,
            buffer_bytes: 16,
        })
        .expect("disk open"),
    );
    let dynamic: Arc<dyn StorageBackend> = disk;
    let backend = Arc::new(
        EncryptedBackend::new(dynamic, config(keyring(1, 0x11), 64, 4096)).expect("wrapper"),
    );
    let storage_backend: Arc<dyn StorageBackend> = backend;
    let storage = storage_auy::Storage::new(storage_backend, limits(4096));
    assert!(storage.capabilities().range);
    assert!(storage.capabilities().digest);
    assert!(storage.capabilities().conditional_write);
    exercise_contract(&storage).await;
}
