#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes com backend em memória e dados determinísticos"
)]

use std::future::poll_fn;

use bytes::Bytes;

use super::MemoryBackend;
use crate::contract::{
    ByteRange, Capabilities, Error, Etag, ListLimit, Metadata, ObjectInfo, ObjectPath, ObjectState,
};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendKey, BackendList, BackendPut, Body, BodyStream,
    ListStream, StorageBackend,
};

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path válido")
}

fn key(area: BackendArea, raw: &str) -> BackendKey {
    BackendKey::new(area, path(raw))
}

fn put_opts() -> BackendPut {
    BackendPut {
        media_type: None,
        metadata: Metadata::empty(),
        if_match: None,
        absence: AbsencePrecondition::None,
        expected_size: None,
        expected_digest: None,
    }
}

async fn collect(mut stream: BodyStream<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        let chunk = item.expect("stream válido");
        out.extend_from_slice(&chunk);
    }
    out
}

async fn collect_list(mut stream: ListStream<'_>) -> Vec<Result<ObjectInfo, Error>> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.push(item);
    }
    out
}

#[test]
fn memory_capabilities_are_explicit() {
    let backend = MemoryBackend::new();
    assert_eq!(
        backend.capabilities(),
        Capabilities {
            range: true,
            digest: true,
            conditional_write: true,
        }
    );
}

#[tokio::test]
async fn memory_put_head_get_delete_roundtrip() {
    let backend = MemoryBackend::new();
    let key = key(BackendArea::Quarantine, "dir/file.bin");
    let info = backend
        .put(
            key.clone(),
            Body::from_bytes(Bytes::from_static(b"data")),
            BackendPut {
                expected_size: Some(4),
                ..put_opts()
            },
        )
        .await
        .expect("put");
    assert_eq!(info.size, 4);
    assert!(info.digest.is_some());
    assert_eq!(backend.head(key.clone()).await.expect("head").size, 4);
    let (_, stream) = backend.get(key.clone(), None).await.expect("get");
    assert_eq!(collect(stream).await, b"data");
    backend.delete(key.clone()).await.expect("delete");
    assert!(matches!(backend.head(key).await, Err(Error::NotFound)));
}

#[tokio::test]
async fn memory_range_slice_and_bounds() {
    let backend = MemoryBackend::new();
    let key = key(BackendArea::Ready, "range.bin");
    backend
        .put(
            key.clone(),
            Body::from_bytes(Bytes::from_static(b"0123456789")),
            put_opts(),
        )
        .await
        .expect("put");
    let range = ByteRange::new(2, 4).expect("range");
    let (info, stream) = backend
        .get(key.clone(), Some(range))
        .await
        .expect("get range");
    assert_eq!(info.size, 10);
    assert_eq!(collect(stream).await, b"2345");
    assert!(matches!(
        backend
            .get(key, Some(ByteRange::new(8, 5).expect("range")))
            .await,
        Err(Error::InvalidRange)
    ));
}

#[tokio::test]
async fn memory_conditional_create_and_match() {
    let backend = MemoryBackend::new();
    let p = path("cond.bin");
    let create = BackendPut {
        absence: AbsencePrecondition::BothAreas,
        ..put_opts()
    };
    let info = backend
        .put(
            BackendKey::new(BackendArea::Quarantine, p.clone()),
            Body::from_bytes(Bytes::from_static(b"one")),
            create.clone(),
        )
        .await
        .expect("create");
    assert!(matches!(
        backend
            .put(
                BackendKey::new(BackendArea::Quarantine, p.clone()),
                Body::from_bytes(Bytes::from_static(b"two")),
                create
            )
            .await,
        Err(Error::PreconditionFailed)
    ));
    let matched = BackendPut {
        if_match: Some(info.etag.clone()),
        ..put_opts()
    };
    backend
        .put(
            BackendKey::new(BackendArea::Quarantine, p.clone()),
            Body::from_bytes(Bytes::from_static(b"two")),
            matched,
        )
        .await
        .expect("match");
    let stale = BackendPut {
        if_match: Some(Etag::try_new(Box::from("stale")).expect("etag")),
        ..put_opts()
    };
    assert!(matches!(
        backend
            .put(
                BackendKey::new(BackendArea::Quarantine, p),
                Body::from_bytes(Bytes::from_static(b"three")),
                stale
            )
            .await,
        Err(Error::PreconditionFailed)
    ));
}

#[tokio::test]
async fn memory_promote_move_and_idempotent() {
    let backend = MemoryBackend::new();
    let from = key(BackendArea::Quarantine, "move.bin");
    let to = key(BackendArea::Ready, "move.bin");
    let info = backend
        .put(
            from.clone(),
            Body::from_bytes(Bytes::from_static(b"payload")),
            put_opts(),
        )
        .await
        .expect("put");
    assert!(matches!(
        backend
            .promote(
                from.clone(),
                to.clone(),
                Etag::try_new(Box::from("other")).expect("etag")
            )
            .await,
        Err(Error::StateConflict)
    ));
    let moved = backend
        .promote(from.clone(), to.clone(), info.etag.clone())
        .await
        .expect("promote");
    assert_eq!(moved.etag, info.etag);
    assert!(matches!(backend.head(from).await, Err(Error::NotFound)));
    let again = backend
        .promote(
            BackendKey::new(BackendArea::Quarantine, path("move.bin")),
            to,
            info.etag,
        )
        .await
        .expect("idempotente");
    assert_eq!(again.size, 7);
}

#[tokio::test]
async fn memory_list_prefix_start_after_and_limit() {
    let backend = MemoryBackend::new();
    for name in ["a/1", "a/2", "ab", "b/1"] {
        backend
            .put(
                key(BackendArea::Ready, name),
                Body::from_bytes(Bytes::from_static(b"x")),
                put_opts(),
            )
            .await
            .expect("put");
    }
    let items = collect_list(backend.list(BackendList {
        area: BackendArea::Ready,
        prefix: Some(path("a")),
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    let paths = items
        .into_iter()
        .map(|item| item.expect("item").path.into_string())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a/1", "a/2"]);

    let after = collect_list(backend.list(BackendList {
        area: BackendArea::Ready,
        prefix: Some(path("a")),
        start_after: Some(path("a/1")),
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(after.len(), 1);
    assert_eq!(
        after
            .first()
            .and_then(|item| item.as_ref().ok())
            .map(|item| item.path.as_str()),
        Some("a/2")
    );

    let limited = collect_list(backend.list(BackendList {
        area: BackendArea::Ready,
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(2).expect("limit"),
    }))
    .await;
    assert_eq!(limited.len(), 2);
    assert!(limited.iter().all(|item| {
        item.as_ref()
            .is_ok_and(|info| info.state == ObjectState::Ready)
    }));
}
