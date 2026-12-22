//! Suporte compartilhado dos testes de `encrypt-at-rest`.

#![allow(
    clippy::redundant_pub_crate,
    reason = "modulo auxiliar privado do teste de integracao"
)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_arguments,
    reason = "suporte de integração com backend em memória e dados determinísticos"
)]

use std::collections::BTreeMap;
use std::future::poll_fn;
use std::sync::Arc;

use bytes::Bytes;
use tokio::task::yield_now;

use storage_auy::{
    AbsencePrecondition, BackendArea, BackendGet, BackendInfo, BackendKey, BackendList, BackendPut,
    Body, BodyStream, BoxFuture, ByteRange, Capabilities, EncryptedBackend, EncryptedConfig,
    EncryptedConfigInput, EncryptedKeyring, Error, ListLimit, ListStream, MediaType, MemoryBackend,
    Metadata, ObjectInfo, ObjectPath, PutOptions, Storage, StorageBackend, StorageLimits,
    StorageLimitsInput, WritePrecondition,
};

pub(crate) fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path válido")
}

pub(crate) fn keyring(kid: u8, byte: u8) -> EncryptedKeyring {
    EncryptedKeyring::new(kid, [byte; 32]).expect("keyring válido")
}

pub(crate) fn config_with(
    keyring: EncryptedKeyring,
    layout: [u8; 32],
    namespace: &str,
    chunk_bytes: u32,
    max_object_size: u64,
) -> EncryptedConfig {
    EncryptedConfig::new(EncryptedConfigInput {
        keyring,
        layout_key: layout,
        namespace: namespace.into(),
        chunk_bytes,
        max_object_size,
    })
    .expect("config válida")
}

pub(crate) fn config(
    keyring: EncryptedKeyring,
    chunk_bytes: u32,
    max_object_size: u64,
) -> EncryptedConfig {
    config_with(keyring, [0x5a; 32], "tests", chunk_bytes, max_object_size)
}

pub(crate) fn limits(max_object_size: u64) -> StorageLimits {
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

pub(crate) fn put_options(precondition: WritePrecondition) -> PutOptions {
    PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition,
        expected_size: None,
        expected_digest: None,
    }
}

pub(crate) fn backend_put_options() -> BackendPut {
    BackendPut {
        media_type: None,
        metadata: Metadata::empty(),
        if_match: None,
        absence: AbsencePrecondition::None,
        expected_size: None,
        expected_digest: None,
    }
}

pub(crate) fn metadata(pairs: &[(&str, &str)]) -> Metadata {
    let mut map = BTreeMap::new();
    for (key, value) in pairs {
        map.insert((*key).to_owned(), (*value).to_owned());
    }
    Metadata::try_new(map).expect("metadata válida")
}

pub(crate) fn media(raw: &str) -> MediaType {
    MediaType::try_new(raw).expect("media type válido")
}

pub(crate) fn encrypted_memory(
    cfg: EncryptedConfig,
    max: u64,
) -> (Arc<MemoryBackend>, Arc<EncryptedBackend>, Storage) {
    let memory = Arc::new(MemoryBackend::new());
    let dynamic: Arc<dyn StorageBackend> = memory.clone();
    let backend = Arc::new(EncryptedBackend::new(dynamic, cfg).expect("backend cifrado"));
    let storage_backend: Arc<dyn StorageBackend> = backend.clone();
    let storage = Storage::new(storage_backend, limits(max));
    (memory, backend, storage)
}

pub(crate) fn encrypted_from_memory(
    memory: Arc<MemoryBackend>,
    cfg: EncryptedConfig,
    max: u64,
) -> (Arc<EncryptedBackend>, Storage) {
    let dynamic: Arc<dyn StorageBackend> = memory;
    let backend = Arc::new(EncryptedBackend::new(dynamic, cfg).expect("backend cifrado"));
    let storage_backend: Arc<dyn StorageBackend> = backend.clone();
    let storage = Storage::new(storage_backend, limits(max));
    (backend, storage)
}

pub(crate) async fn drain(mut stream: BodyStream<'_>) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        let chunk = item?;
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) async fn collect_list(mut stream: ListStream<'_>) -> Vec<Result<ObjectInfo, Error>> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.push(item);
    }
    out
}

pub(crate) fn max_limit() -> ListLimit {
    ListLimit::try_new(ListLimit::MAX).expect("limite máximo")
}

pub(crate) async fn inner_entries(memory: &MemoryBackend, area: BackendArea) -> Vec<ObjectInfo> {
    collect_list(memory.list(BackendList {
        area,
        prefix: None,
        start_after: None,
        limit: max_limit(),
    }))
    .await
    .into_iter()
    .map(|item| item.expect("entrada física"))
    .collect()
}

pub(crate) async fn inner_raw(
    memory: &MemoryBackend,
    area: BackendArea,
    physical: &ObjectPath,
) -> Vec<u8> {
    let (_, stream) = memory
        .get(BackendKey::new(area, physical.clone()), None)
        .await
        .expect("get físico");
    drain(stream).await.expect("drain físico")
}

pub(crate) async fn inner_overwrite(
    memory: &MemoryBackend,
    area: BackendArea,
    physical: &ObjectPath,
    raw: Vec<u8>,
) {
    memory
        .put(
            BackendKey::new(area, physical.clone()),
            Body::from_bytes(Bytes::from(raw)),
            backend_put_options(),
        )
        .await
        .expect("overwrite físico");
}

pub(crate) async fn backend_put(
    backend: &dyn StorageBackend,
    area: BackendArea,
    object: &ObjectPath,
    payload: &[u8],
) -> BackendInfo {
    backend
        .put(
            BackendKey::new(area, object.clone()),
            Body::from_bytes(Bytes::copy_from_slice(payload)),
            backend_put_options(),
        )
        .await
        .expect("put no backend")
}

pub(crate) async fn backend_get(
    backend: &dyn StorageBackend,
    key: BackendKey,
) -> Result<Vec<u8>, Error> {
    let (_, stream) = backend.get(key, None).await?;
    drain(stream).await
}

pub(crate) fn sha256(payload: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(payload).into()
}

pub(crate) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Backend que cede o scheduler antes de delegar, forçando interleaving real nos testes.
pub(crate) struct YieldingBackend {
    pub inner: Arc<MemoryBackend>,
}

impl StorageBackend for YieldingBackend {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async move {
            yield_now().await;
            self.inner.put(key, body, opts).await
        })
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            yield_now().await;
            self.inner.get(key, range).await
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            yield_now().await;
            self.inner.head(key).await
        })
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            yield_now().await;
            self.inner.delete(key).await
        })
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        self.inner.list(query)
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: storage_auy::Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            yield_now().await;
            self.inner.promote(from, to, observed).await
        })
    }
}

#[cfg(feature = "disk")]
pub(crate) async fn exercise_contract(storage: &Storage) {
    let p = path("disk/report.bin");
    let payload = b"disk-backed-encrypted-contract-payload";
    let opts = PutOptions {
        media_type: Some(media("text/plain")),
        metadata: metadata(&[("author", "Disk")]),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    let info = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::copy_from_slice(payload)),
            opts,
        )
        .await
        .expect("put contrato");
    assert_eq!(info.state, storage_auy::ObjectState::Quarantined);
    assert_eq!(
        storage.head(&p).await.expect("head contrato").etag,
        info.etag
    );
    let (_, stream) = storage
        .get(&p, storage_auy::GetOptions::full())
        .await
        .expect("get contrato");
    assert_eq!(drain(stream).await.expect("drain contrato"), payload);
    let range = ByteRange::new(5, 6).expect("range contrato");
    let (_, stream) = storage
        .get(&p, storage_auy::GetOptions { range: Some(range) })
        .await
        .expect("range contrato");
    assert_eq!(drain(stream).await.expect("drain range"), b"backed");
    storage
        .promote(&p, &info.etag)
        .await
        .expect("promote contrato");
    assert_eq!(
        storage.head(&p).await.expect("ready contrato").state,
        storage_auy::ObjectState::Ready
    );
    storage.delete(&p).await.expect("delete contrato");
    assert!(matches!(storage.head(&p).await, Err(Error::NotFound)));
}
