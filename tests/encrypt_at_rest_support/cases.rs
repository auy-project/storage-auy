//! Casos pesados chamados pelos testes nomeados de `encrypt_at_rest.rs`.

#![allow(
    clippy::redundant_pub_crate,
    reason = "modulo auxiliar privado do teste de integracao"
)]

use std::sync::Arc;

use bytes::Bytes;
use storage_auy::{
    BackendArea, BackendKey, Body, ByteRange, EncryptedBackend, Error, GetOptions, ListLimit,
    ListOptions, MemoryBackend, ObjectState, PutOptions, StorageBackend, WritePrecondition,
};

use crate::support::*;

pub(crate) async fn roundtrip_put_head_get_range_delete() {
    let (_memory, backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    assert!(backend.capabilities().range);
    assert!(backend.capabilities().digest);
    assert!(backend.capabilities().conditional_write);
    let p = path("docs/report.bin");
    let meta = metadata(&[("author", "Alice")]);
    let opts = PutOptions {
        media_type: Some(media("application/octet-stream")),
        metadata: meta.clone(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: Some(10),
        expected_digest: None,
    };
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"0123456789")),
            opts,
        )
        .await
        .expect("put");
    assert_eq!(info.state, ObjectState::Quarantined);
    assert_eq!(info.size, 10);
    assert_eq!(info.metadata.get("author"), Some("Alice"));
    assert_eq!(info.media_type, Some(media("application/octet-stream")));
    let head = storage.head(&p).await.expect("head");
    assert_eq!(head.etag, info.etag);
    assert_eq!(head.size, 10);
    let (_, stream) = storage.get(&p, GetOptions::full()).await.expect("get");
    assert_eq!(drain(stream).await.expect("drain"), b"0123456789");
    let range = ByteRange::new(2, 4).expect("range");
    let (_, stream) = storage
        .get(&p, GetOptions { range: Some(range) })
        .await
        .expect("range get");
    assert_eq!(drain(stream).await.expect("drain"), b"2345");
    let promoted = storage.promote(&p, &info.etag).await.expect("promote");
    assert_eq!(promoted.state, ObjectState::Ready);
    assert_eq!(
        storage.head(&p).await.expect("ready head").state,
        ObjectState::Ready
    );
    let listed = collect_list(storage.list(ListOptions {
        prefix: Some(path("docs")),
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await
    .into_iter()
    .map(Result::unwrap)
    .collect::<Vec<_>>();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, p);
    assert_eq!(listed[0].state, ObjectState::Ready);
    storage.delete(&p).await.expect("delete");
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
    storage.delete(&p).await.expect("delete idempotent");
}

pub(crate) async fn physical_name_has_no_path_name_extension_media_or_state() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("secret/photos/cat.png");
    let payload = b"PAYLOAD-MARKER-SECRET-0123456789-abcdefghijklmnopqrstuvwxyz";
    let opts = PutOptions {
        media_type: Some(media("image/png")),
        metadata: metadata(&[("owner", "metadata-marker-owner")]),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::copy_from_slice(payload)),
            opts,
        )
        .await
        .expect("put");
    let entries = inner_entries(&memory, BackendArea::Quarantine).await;
    assert_eq!(entries.len(), 1);
    let physical = entries[0].path.clone();
    assert_eq!(physical.as_str().len(), 64);
    assert!(physical.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
    for token in [
        "secret",
        "photos",
        "cat",
        "png",
        "image",
        "quarantine",
        "ready",
        "marker",
    ] {
        assert!(!physical.as_str().contains(token), "token físico: {token}");
    }
    assert!(entries[0].media_type.is_none());
    assert!(entries[0].metadata.is_empty());
    let raw = inner_raw(&memory, BackendArea::Quarantine, &physical).await;
    for needle in [
        b"secret/photos/cat.png".as_slice(),
        b"image/png".as_slice(),
        b"metadata-marker-owner".as_slice(),
        b"PAYLOAD-MARKER-SECRET".as_slice(),
    ] {
        assert!(!contains(&raw, needle));
    }
    let info = storage.head(&p).await.expect("head");
    storage.promote(&p, &info.etag).await.expect("promote");
    let ready = inner_entries(&memory, BackendArea::Ready).await;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].path, physical);
}

pub(crate) async fn tampered_chunk_or_truncated_is_error() {
    let (memory, _backend, storage) = encrypted_memory(config(keyring(1, 0x11), 64, 4096), 4096);
    let p = path("tamper.bin");
    let payload = vec![0x42_u8; 300];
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
    raw[last] ^= 0xff;
    inner_overwrite(&memory, BackendArea::Quarantine, &physical, raw).await;
    assert_eq!(storage.head(&p).await.expect("head intacto").size, 300);
    assert!(matches!(
        storage.get(&p, GetOptions::full()).await,
        Err(Error::IntegrityMismatch)
    ));
    let early = ByteRange::new(0, 32).expect("range cedo");
    let (_, stream) = storage
        .get(&p, GetOptions { range: Some(early) })
        .await
        .expect("range fora do chunk adulterado");
    assert_eq!(drain(stream).await.expect("drain"), payload[0..32]);

    let p2 = path("trunc.bin");
    storage
        .put(
            p2.clone(),
            Body::from_bytes(Bytes::from(payload.clone())),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put2");
    let physical2 = inner_entries(&memory, BackendArea::Quarantine)
        .await
        .into_iter()
        .find(|entry| entry.path != physical)
        .expect("físico 2")
        .path;
    let mut raw2 = inner_raw(&memory, BackendArea::Quarantine, &physical2).await;
    raw2.truncate(raw2.len().checked_sub(8).unwrap());
    let original_len = raw2.len();
    let tail = ByteRange::new(280, 20).expect("range cauda");
    inner_overwrite(&memory, BackendArea::Quarantine, &physical2, raw2.clone()).await;
    assert!(matches!(
        storage.get(&p2, GetOptions::full()).await,
        Err(Error::IntegrityMismatch)
    ));
    assert!(matches!(
        storage.get(&p2, GetOptions { range: Some(tail) }).await,
        Err(Error::IntegrityMismatch)
    ));
    let mut header_raw = raw2;
    assert!(original_len > 41);
    header_raw.truncate(41);
    header_raw[40] ^= 0xff;
    inner_overwrite(&memory, BackendArea::Quarantine, &physical2, header_raw).await;
    assert!(matches!(
        storage.head(&p2).await,
        Err(Error::IntegrityMismatch)
    ));
}

pub(crate) async fn rotation_accepts_previous_key_and_reencrypt_explicit() {
    let memory = Arc::new(MemoryBackend::new());
    let dynamic: Arc<dyn StorageBackend> = memory.clone();
    let backend1 = EncryptedBackend::new(dynamic, config(keyring(1, 0x11), 64, 4096)).expect("b1");
    let p = path("rotate.bin");
    let payload = b"rotation-payload";
    let info = backend_put(&backend1, BackendArea::Quarantine, &p, payload).await;
    let kr2 = keyring(2, 0x22).with_previous(1, [0x11; 32]).expect("kr2");
    let (backend2, storage2) =
        encrypted_from_memory(memory.clone(), config(kr2.clone(), 64, 4096), 4096);
    let key = BackendKey::new(BackendArea::Quarantine, p.clone());
    assert_eq!(
        backend_get(backend2.as_ref(), key.clone())
            .await
            .expect("prev"),
        payload
    );
    backend1
        .reencrypt_object(BackendArea::Quarantine, p.clone(), kr2.clone())
        .await
        .expect("reencrypt q");
    assert!(matches!(
        backend1.head(key).await,
        Err(Error::IntegrityMismatch)
    ));
    assert_eq!(
        backend_get(
            backend2.as_ref(),
            BackendKey::new(BackendArea::Quarantine, p.clone())
        )
        .await
        .expect("novo"),
        payload
    );
    let promoted = storage2.promote(&p, &info.etag).await.expect("promote");
    assert_eq!(promoted.state, ObjectState::Ready);
    let kr3 = keyring(3, 0x33)
        .with_previous(2, [0x22; 32])
        .expect("prev2")
        .with_previous(1, [0x11; 32])
        .expect("prev1");
    let (backend3, storage3) = encrypted_from_memory(memory, config(kr3.clone(), 64, 4096), 4096);
    assert_eq!(
        backend_get(
            backend3.as_ref(),
            BackendKey::new(BackendArea::Ready, p.clone())
        )
        .await
        .expect("ready prev"),
        payload
    );
    backend3
        .reencrypt_object(BackendArea::Ready, p.clone(), kr3)
        .await
        .expect("reencrypt ready");
    let (head, stream) = storage3
        .get(&p, GetOptions::full())
        .await
        .expect("get final");
    assert_eq!(head.state, ObjectState::Ready);
    assert_eq!(drain(stream).await.expect("drain"), payload);
    assert!(matches!(
        backend2.head(BackendKey::new(BackendArea::Ready, p)).await,
        Err(Error::IntegrityMismatch)
    ));
}
