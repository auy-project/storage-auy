//! Testes de contrato do backend de disco (etapa 4).
#![cfg(feature = "disk")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "testes de disco com tempdir isolado e dados determinísticos"
)]

use std::fmt::Write as _;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};
use storage_auy::{
    Body, BodyStream, ByteRange, DiskBackend, DiskConfig, Error, GetOptions, ListLimit,
    ListOptions, ListStream, MediaType, Metadata, ObjectInfo, ObjectPath, ObjectState, PutOptions,
    Storage, StorageLimits, StorageLimitsInput, WritePrecondition,
};
use tokio::time::timeout;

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
    .expect("limits")
}

fn config(root: &std::path::Path) -> DiskConfig {
    DiskConfig {
        root: root.join("store"),
        lock_dir: root.join("locks"),
        create_missing: true,
        sync_on_commit: false,
        buffer_bytes: 16,
    }
}

fn open_storage(temp: &tempfile::TempDir, max_object_size: u64) -> (Arc<DiskBackend>, Storage) {
    let backend = Arc::new(DiskBackend::open(config(temp.path())).expect("disk open"));
    let backend_dyn: Arc<dyn storage_auy::StorageBackend> = backend.clone();
    let storage = Storage::new(backend_dyn, limits(max_object_size));
    (backend, storage)
}

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path")
}

fn obj_name(path: &ObjectPath) -> String {
    let digest = Sha256Hasher::digest(path.as_str().as_bytes());
    let mut out = String::with_capacity(68);
    for byte in digest {
        write!(&mut out, "{byte:02x}").expect("hex");
    }
    out.push_str(".obj");
    out
}

fn options(precondition: WritePrecondition) -> PutOptions {
    PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition,
        expected_size: None,
        expected_digest: None,
    }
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

struct Pending;

impl Stream for Pending {
    type Item = Result<Bytes, Error>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

struct Failing;

impl Stream for Failing {
    type Item = Result<Bytes, Error>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(Some(Err(Error::Timeout)))
    }
}

#[tokio::test]
async fn disk_roundtrip_range_promote_delete_and_metadata() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_backend, storage) = open_storage(&temp, 1024);
    assert!(storage.capabilities().range);
    assert!(storage.capabilities().digest);
    assert!(storage.capabilities().conditional_write);
    let p = path("dir/file.bin");
    let mut metadata_map = std::collections::BTreeMap::new();
    metadata_map.insert("author".to_owned(), "Alice".to_owned());
    let metadata = Metadata::try_new(metadata_map).expect("metadata");
    let opts = PutOptions {
        media_type: Some(MediaType::try_new("application/octet-stream").expect("media")),
        metadata: metadata.clone(),
        max_size: Some(100),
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
    assert!(info.digest.is_some());
    let head = storage.head(&p).await.expect("head");
    assert_eq!(head.etag, info.etag);
    assert_eq!(
        head.media_type,
        Some(MediaType::try_new("application/octet-stream").expect("media"))
    );
    assert_eq!(head.metadata.get("author"), Some("Alice"));
    let (_, stream) = storage.get(&p, GetOptions::full()).await.expect("get");
    assert_eq!(drain(stream).await.expect("drain"), b"0123456789");
    let range = ByteRange::new(2, 4).expect("range");
    let (_, stream) = storage
        .get(&p, GetOptions { range: Some(range) })
        .await
        .expect("get range");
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
    let promoted = storage.promote(&p, &info.etag).await.expect("promote");
    assert_eq!(promoted.state, ObjectState::Ready);
    assert_eq!(
        storage
            .promote(&p, &info.etag)
            .await
            .expect("idempotent")
            .state,
        ObjectState::Ready
    );
    let listed = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed
            .first()
            .and_then(|item| item.as_ref().ok())
            .map(|i| i.state),
        Some(ObjectState::Ready)
    );
    storage.delete(&p).await.expect("delete");
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
    storage.delete(&p).await.expect("delete idempotent");
}

#[tokio::test]
async fn disk_conditional_writes_and_stale_promote() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_, storage) = open_storage(&temp, 1024);
    let p = path("cond.bin");
    let first = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"one")),
            options(WritePrecondition::CreateOnly),
        )
        .await
        .expect("create");
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"two")),
                options(WritePrecondition::CreateOnly)
            )
            .await,
        Err(Error::PreconditionFailed)
    ));
    let replaced = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"three")),
            options(WritePrecondition::Match(first.etag.clone())),
        )
        .await
        .expect("match");
    assert_ne!(replaced.etag, first.etag);
    assert!(matches!(
        storage.promote(&p, &first.etag).await,
        Err(Error::StateConflict)
    ));
    let race = path("race.bin");
    let first_put = storage.put(
        race.clone(),
        Body::from_bytes(Bytes::from_static(b"x")),
        options(WritePrecondition::CreateOnly),
    );
    let second_put = storage.put(
        race,
        Body::from_bytes(Bytes::from_static(b"y")),
        options(WritePrecondition::CreateOnly),
    );
    let (a, b) = tokio::join!(first_put, second_put);
    assert!(matches!(
        (a.is_ok(), b.is_ok()),
        (true, false) | (false, true)
    ));
    assert!(matches!(
        (
            matches!(&a, Err(Error::PreconditionFailed)),
            matches!(&b, Err(Error::PreconditionFailed))
        ),
        (true, false) | (false, true)
    ));
}

#[tokio::test]
async fn disk_cancel_and_errors_clean_staging() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_, storage) = open_storage(&temp, 4);
    let p = path("cancel.bin");
    let pending = storage.put(
        p.clone(),
        Body::from_stream(Box::pin(Pending)),
        options(WritePrecondition::Unconditional),
    );
    assert!(timeout(Duration::from_millis(5), pending).await.is_err());
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
    let failing = storage.put(
        p.clone(),
        Body::from_stream(Box::pin(Failing)),
        options(WritePrecondition::Unconditional),
    );
    assert!(matches!(failing.await, Err(Error::Timeout)));
    assert!(matches!(
        storage
            .put(
                p.clone(),
                Body::from_bytes(Bytes::from_static(b"12345")),
                options(WritePrecondition::Unconditional)
            )
            .await,
        Err(Error::TooLarge)
    ));
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
    let staging = temp.path().join("store").join(".staging");
    let count = std::fs::read_dir(staging).expect("staging").count();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn disk_list_prefix_start_after_limit_and_precedence() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_, storage) = open_storage(&temp, 1024);
    for name in ["a", "a/1", "a/2", "ab", "b"] {
        storage
            .put(
                path(name),
                Body::from_bytes(Bytes::from_static(b"x")),
                options(WritePrecondition::Unconditional),
            )
            .await
            .expect("put");
    }
    let items = collect_list(storage.list(ListOptions {
        prefix: Some(path("a")),
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    let paths = items
        .into_iter()
        .map(|item| item.expect("item").path.into_string())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a", "a/1", "a/2"]);
    let after = collect_list(storage.list(ListOptions {
        prefix: Some(path("a")),
        start_after: Some(path("a/1")),
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(after.len(), 1);
    let limited = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(2).expect("limit"),
    }))
    .await;
    assert_eq!(limited.len(), 2);
    let p = path("same.bin");
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"old")),
            options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    storage.promote(&p, &info.etag).await.expect("promote");
    storage
        .put(
            p,
            Body::from_bytes(Bytes::from_static(b"new")),
            options(WritePrecondition::Unconditional),
        )
        .await
        .expect("new");
    let all = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(100).expect("limit"),
    }))
    .await;
    let same = all
        .iter()
        .filter_map(|item| item.as_ref().ok())
        .find(|info| info.path.as_str() == "same.bin")
        .expect("same");
    assert_eq!(same.state, ObjectState::Quarantined);
    assert_eq!(same.size, 3);
}

#[cfg(unix)]
#[tokio::test]
async fn disk_rejects_symlink_and_permissions_are_minimal() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().expect("tempdir");
    let (_, storage) = open_storage(&temp, 1024);
    let p = path("perm.bin");
    storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"data")),
            options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    let file_path = temp
        .path()
        .join("store")
        .join("quarantine")
        .join(obj_name(&p));
    let mode = std::fs::metadata(&file_path)
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let dir_mode = std::fs::metadata(temp.path().join("store").join("quarantine"))
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);

    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside).expect("outside");
    std::fs::write(outside.join("secret"), b"secret").expect("write");
    let escaped = path("link/secret");
    let link_path = temp
        .path()
        .join("store")
        .join("quarantine")
        .join(obj_name(&escaped));
    std::os::unix::fs::symlink(outside.join("secret"), &link_path).expect("symlink");
    assert!(matches!(
        storage.head(&escaped).await,
        Err(Error::InvalidPath)
    ));
    assert!(matches!(
        storage.get(&escaped, GetOptions::full()).await,
        Err(Error::InvalidPath)
    ));
    storage
        .put(
            escaped,
            Body::from_bytes(Bytes::from_static(b"replaced")),
            options(WritePrecondition::Unconditional),
        )
        .await
        .expect("rename over symlink is contained");
    assert_eq!(
        std::fs::read(outside.join("secret")).expect("secret"),
        b"secret"
    );
}

#[tokio::test]
async fn disk_invalid_header_is_error_and_orphan_is_hidden() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_, storage) = open_storage(&temp, 1024);
    let quarantine = temp.path().join("store").join("quarantine");
    let bad = path("bad.bin");
    std::fs::write(quarantine.join(obj_name(&bad)), b"not-a-container").expect("write");
    assert!(matches!(
        storage.head(&bad).await,
        Err(Error::IntegrityMismatch)
    ));
    let staging = temp.path().join("store").join(".staging");
    std::fs::write(staging.join("tmp-orphan"), b"orphan").expect("write");
    assert!(matches!(
        storage.head(&path("tmp-orphan")).await,
        Err(Error::NotFound)
    ));
    let listed = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(100).expect("limit"),
    }))
    .await;
    assert_eq!(listed.len(), 1);
    assert!(listed.first().is_some_and(Result::is_err));
}
