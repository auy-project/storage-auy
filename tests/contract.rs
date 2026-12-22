//! Testes de contrato da etapa 2: precedência, quarentena, limites e listagem.
#![cfg(feature = "memory")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "testes de contrato com backend em memória e dados determinísticos"
)]

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

use bytes::Bytes;
use futures_core::Stream;
use storage_auy::{
    Body, BodyStream, ByteRange, Capabilities, Error, Etag, GetOptions, ListLimit, ListOptions,
    ListStream, MemoryBackend, Metadata, ObjectInfo, ObjectPath, ObjectState, PutOptions, Sha256,
    Storage, StorageBackend, StorageLimits, StorageLimitsInput, WritePrecondition,
};

fn limits(max_object_size: u64) -> StorageLimits {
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
    .expect("limites válidos")
}

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path válido")
}

fn memory_storage() -> Storage {
    Storage::new(Arc::new(MemoryBackend::new()), limits(1024))
}

fn put_options(precondition: WritePrecondition) -> PutOptions {
    PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition,
        expected_size: None,
        expected_digest: None,
    }
}

struct CappedBackend {
    inner: Arc<MemoryBackend>,
    caps: Capabilities,
}

impl StorageBackend for CappedBackend {
    fn capabilities(&self) -> Capabilities {
        self.caps
    }

    fn put<'a>(
        &'a self,
        key: storage_auy::BackendKey,
        body: Body<'a>,
        opts: storage_auy::BackendPut,
    ) -> storage_auy::BoxFuture<'a, Result<storage_auy::BackendInfo, Error>> {
        StorageBackend::put(self.inner.as_ref(), key, body, opts)
    }

    fn get(
        &self,
        key: storage_auy::BackendKey,
        range: Option<ByteRange>,
    ) -> storage_auy::BoxFuture<'_, storage_auy::BackendGet<'_>> {
        StorageBackend::get(self.inner.as_ref(), key, range)
    }

    fn head(
        &self,
        key: storage_auy::BackendKey,
    ) -> storage_auy::BoxFuture<'_, Result<storage_auy::BackendInfo, Error>> {
        StorageBackend::head(self.inner.as_ref(), key)
    }

    fn delete(
        &self,
        key: storage_auy::BackendKey,
    ) -> storage_auy::BoxFuture<'_, Result<(), Error>> {
        StorageBackend::delete(self.inner.as_ref(), key)
    }

    fn list(&self, query: storage_auy::BackendList) -> ListStream<'_> {
        StorageBackend::list(self.inner.as_ref(), query)
    }

    fn promote(
        &self,
        from: storage_auy::BackendKey,
        to: storage_auy::BackendKey,
        observed: Etag,
    ) -> storage_auy::BoxFuture<'_, Result<storage_auy::BackendInfo, Error>> {
        StorageBackend::promote(self.inner.as_ref(), from, to, observed)
    }
}

fn capped(caps: Capabilities) -> Storage {
    Storage::new(
        Arc::new(CappedBackend {
            inner: Arc::new(MemoryBackend::new()),
            caps,
        }),
        limits(1024),
    )
}

async fn drain(mut stream: BodyStream<'_>) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        let chunk = item?;
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn collect_list(mut stream: ListStream<'_>) -> Vec<Result<ObjectInfo, Error>> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.push(item);
    }
    out
}

struct PendingStream;

impl Stream for PendingStream {
    type Item = Result<Bytes, Error>;
    fn poll_next(
        self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Pending
    }
}

struct FailingStream {
    emitted: bool,
}

impl Stream for FailingStream {
    type Item = Result<Bytes, Error>;
    fn poll_next(
        mut self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        if self.emitted {
            return std::task::Poll::Ready(None);
        }
        self.emitted = true;
        std::task::Poll::Ready(Some(Err(Error::Timeout)))
    }
}

#[tokio::test]
async fn put_is_never_ready_and_exposes_quarantine_precedence() {
    let storage = memory_storage();
    let p = path("a.bin");
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"one")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    assert_eq!(info.state, ObjectState::Quarantined);
    assert_eq!(
        storage.head(&p).await.expect("head").state,
        ObjectState::Quarantined
    );
    storage.promote(&p, &info.etag).await.expect("promote");
    let ready = storage.head(&p).await.expect("head ready");
    assert_eq!(ready.state, ObjectState::Ready);
    let newer = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"two")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put quarantine");
    assert_eq!(newer.state, ObjectState::Quarantined);
    let head = storage.head(&p).await.expect("head quarantine");
    assert_eq!(head.state, ObjectState::Quarantined);
    assert_eq!(head.size, 3);
    let (got, stream) = storage
        .get(&p, GetOptions::full())
        .await
        .expect("server get");
    assert_eq!(got.state, ObjectState::Quarantined);
    assert_eq!(drain(stream).await.expect("drain"), b"two");
}

#[tokio::test]
async fn promote_observed_semantics() {
    let storage = memory_storage();
    let p = path("promote.bin");
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"data")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    let moved = storage.promote(&p, &info.etag).await.expect("promote");
    assert_eq!(moved.state, ObjectState::Ready);
    assert_eq!(
        storage
            .promote(&p, &info.etag)
            .await
            .expect("idempotent")
            .state,
        ObjectState::Ready
    );
    storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"new")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("new quarantine");
    let stale = Etag::try_new(Box::from("stale")).expect("etag");
    assert!(matches!(
        storage.promote(&p, &stale).await,
        Err(Error::StateConflict)
    ));
    assert_eq!(
        storage.head(&p).await.expect("still quarantine").state,
        ObjectState::Quarantined
    );
}

#[tokio::test]
async fn put_preconditions_and_capability_gate() {
    let storage = memory_storage();
    let p = path("pre.bin");
    let create = put_options(WritePrecondition::CreateOnly);
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"one")),
            create.clone(),
        )
        .await
        .expect("create");
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"two")),
                create
            )
            .await,
        Err(Error::PreconditionFailed)
    ));
    storage.promote(&p, &info.etag).await.expect("promote");
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"two")),
                put_options(WritePrecondition::CreateOnly)
            )
            .await,
        Err(Error::PreconditionFailed)
    ));
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"two")),
                put_options(WritePrecondition::Match(info.etag.clone()))
            )
            .await,
        Err(Error::StateConflict)
    ));

    let no_cond = capped(Capabilities {
        range: true,
        digest: true,
        conditional_write: false,
    });
    assert!(!no_cond.capabilities().conditional_write);
    assert!(matches!(
        no_cond
            .put(
                path("c.bin"),
                Body::from_bytes(Bytes::from_static(b"x")),
                put_options(WritePrecondition::CreateOnly)
            )
            .await,
        Err(Error::UnsupportedCapability)
    ));
    assert!(matches!(
        no_cond.promote(&path("c.bin"), &info.etag).await,
        Err(Error::UnsupportedCapability)
    ));
}

#[tokio::test]
async fn put_limits_integrity_and_cancel_leave_no_object() {
    let storage = memory_storage();
    let p = path("limits.bin");
    let too_large = PutOptions {
        max_size: Some(4),
        ..put_options(WritePrecondition::Unconditional)
    };
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"12345")),
                too_large
            )
            .await,
        Err(Error::TooLarge)
    ));
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));

    let size_mismatch = PutOptions {
        expected_size: Some(9),
        ..put_options(WritePrecondition::Unconditional)
    };
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"12345")),
                size_mismatch
            )
            .await,
        Err(Error::IntegrityMismatch)
    ));
    let digest_mismatch = PutOptions {
        expected_digest: Some(Sha256::from_bytes([0; 32])),
        ..put_options(WritePrecondition::Unconditional)
    };
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"12345")),
                digest_mismatch
            )
            .await,
        Err(Error::IntegrityMismatch)
    ));
    let stream_error = storage
        .put(
            p.clone(),
            Body::from_stream(Box::pin(FailingStream { emitted: false })),
            put_options(WritePrecondition::Unconditional),
        )
        .await;
    assert!(matches!(stream_error, Err(Error::Timeout)));
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));

    let pending = storage.put(
        path("cancel.bin"),
        Body::from_stream(Box::pin(PendingStream)),
        put_options(WritePrecondition::Unconditional),
    );
    let timed = timeout(Duration::from_millis(5), pending).await;
    assert!(timed.is_err());
    assert!(matches!(
        storage.head(&path("cancel.bin")).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn get_range_and_capabilities() {
    let storage = memory_storage();
    let p = path("range.bin");
    let payload = Bytes::from_static(b"0123456789");
    storage
        .put(
            p.clone(),
            Body::from_bytes(payload),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    let range = ByteRange::new(2, 4).expect("range");
    let (info, stream) = storage
        .get(&p, GetOptions { range: Some(range) })
        .await
        .expect("get range");
    assert_eq!(info.size, 10);
    assert_eq!(drain(stream).await.expect("drain"), b"2345");
    assert!(matches!(
        storage
            .get(
                &p,
                GetOptions {
                    range: Some(ByteRange::new(9, 2).expect("range"))
                }
            )
            .await,
        Err(Error::InvalidRange)
    ));
    assert!(matches!(
        storage
            .get(
                &p,
                GetOptions {
                    range: Some(ByteRange::new(10, 1).expect("range"))
                }
            )
            .await,
        Err(Error::InvalidRange)
    ));
    let no_range = capped(Capabilities {
        range: false,
        digest: true,
        conditional_write: true,
    });
    assert!(matches!(
        no_range
            .get(
                &p,
                GetOptions {
                    range: Some(ByteRange::new(0, 1).expect("range"))
                }
            )
            .await,
        Err(Error::UnsupportedCapability)
    ));
}

#[tokio::test]
async fn delete_prefers_quarantine_and_removes_both_versions() {
    let storage = memory_storage();
    let p = path("del.bin");
    let first = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"one")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    storage.promote(&p, &first.etag).await.expect("promote");
    let second = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"two")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put quarantine");
    storage.delete(&p).await.expect("delete quarantine");
    let remaining = storage.head(&p).await.expect("ready remains");
    assert_eq!(remaining.state, ObjectState::Ready);
    assert_eq!(remaining.etag, first.etag);
    assert_ne!(remaining.etag, second.etag);
    storage.delete(&p).await.expect("delete ready");
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
    storage.delete(&p).await.expect("delete absent is ok");
}

#[path = "contract/extra.rs"]
mod extra;
#[path = "contract/service_limits.rs"]
mod service_limits;
