//! Backend em memória para contrato e testes; atrás da feature `memory`.

use std::collections::BTreeMap;
use std::future::poll_fn;
use std::ops::Bound;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use bytes::Bytes;
use commons_auy::auy_trace;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{
    ByteRange, Capabilities, Error, Etag, ObjectInfo, ObjectPath, ObjectState, Sha256,
};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendGet, BackendInfo, BackendKey, BackendList, BackendPut,
    Body, BoxFuture, ListStream, StorageBackend, bytes_stream, list_stream,
};

#[derive(Clone)]
struct Stored {
    bytes: Bytes,
    info: BackendInfo,
}

#[derive(Default)]
struct Inner {
    quarantine: BTreeMap<ObjectPath, Stored>,
    ready: BTreeMap<ObjectPath, Stored>,
}

/// Backend em memória: bytes imutáveis, `BTreeMap` ordenado e precondição atômica sob lock.
#[derive(Clone)]
pub struct MemoryBackend {
    inner: Arc<RwLock<Inner>>,
}

impl MemoryBackend {
    /// Cria um backend vazio; sem `Default` implícito.
    #[allow(
        clippy::new_without_default,
        reason = "construção explícita do backend de teste, sem Default silencioso"
    )]
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(Inner::default())),
        }
    }
}

#[allow(
    clippy::excessive_nesting,
    reason = "backend sequencial com precondição e I/O sob lock sem helpers artificiais"
)]
impl StorageBackend for MemoryBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            range: true,
            digest: true,
            conditional_write: true,
        }
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        mut body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async move {
            traced_async!(internal, "storage", "storage.memory.put", {
                if opts.if_match.is_some() && opts.absence != AbsencePrecondition::None {
                    return Err(Error::ConfigInvalid);
                }
                let bytes = read_body(&mut body).await?;
                let Ok(size) = u64::try_from(bytes.len()) else {
                    return Err(Error::TooLarge);
                };
                if opts.expected_size.is_some_and(|expected| expected != size) {
                    return Err(Error::IntegrityMismatch);
                }
                let digest_bytes: [u8; 32] = Sha256Hasher::digest(&bytes).into();
                let digest = Sha256::from_bytes(digest_bytes);
                if opts
                    .expected_digest
                    .is_some_and(|expected| expected != digest)
                {
                    return Err(Error::IntegrityMismatch);
                }
                let mut etag_text = String::with_capacity(71);
                etag_text.push_str("sha256:");
                etag_text.push_str(&digest.to_hex());
                let etag = Etag::try_new(etag_text.into_boxed_str())?;
                let info = BackendInfo {
                    etag,
                    size,
                    digest: Some(digest),
                    last_modified: None,
                    media_type: opts.media_type.clone(),
                    metadata: opts.metadata.clone(),
                };
                let mut guard = self
                    .inner
                    .write()
                    .map_err(|_| Error::io(std::io::Error::other("memory lock poisoned")))?;
                check_precondition(&guard, key.path(), &opts)?;
                let stored = Stored {
                    bytes,
                    info: info.clone(),
                };
                match key.area() {
                    BackendArea::Quarantine => {
                        guard.quarantine.insert(key.path().clone(), stored);
                    }
                    BackendArea::Ready => {
                        guard.ready.insert(key.path().clone(), stored);
                    }
                }
                drop(guard);
                Ok(info)
            })
        })
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            traced_sync!(internal, "storage", "storage.memory.get", {
                let guard = self
                    .inner
                    .read()
                    .map_err(|_| Error::io(std::io::Error::other("memory lock poisoned")))?;
                let stored = find(&guard, &key).ok_or(Error::NotFound)?;
                let bytes = match range {
                    None => stored.bytes.clone(),
                    Some(range) => slice_bytes(&stored.bytes, range)?,
                };
                let info = stored.info.clone();
                drop(guard);
                Ok((info, bytes_stream(bytes)))
            })
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            traced_sync!(internal, "storage", "storage.memory.head", {
                let guard = self
                    .inner
                    .read()
                    .map_err(|_| Error::io(std::io::Error::other("memory lock poisoned")))?;
                find(&guard, &key)
                    .map(|stored| stored.info.clone())
                    .ok_or(Error::NotFound)
            })
        })
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            traced_sync!(internal, "storage", "storage.memory.delete", {
                let mut guard = self
                    .inner
                    .write()
                    .map_err(|_| Error::io(std::io::Error::other("memory lock poisoned")))?;
                match key.area() {
                    BackendArea::Quarantine => {
                        guard.quarantine.remove(key.path());
                    }
                    BackendArea::Ready => {
                        guard.ready.remove(key.path());
                    }
                }
                drop(guard);
                Ok(())
            })
        })
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        let items = auy_trace!(internal, "storage", "storage.memory.list", {
            match self.inner.read().map_or_else(
                |_| Err(Error::io(std::io::Error::other("memory lock poisoned"))),
                Ok,
            ) {
                Ok(guard) => list_items(&guard, &query),
                Err(error) => vec![Err(error)],
            }
        });
        list_stream(items)
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            traced_sync!(internal, "storage", "storage.memory.promote", {
                let mut guard = self
                    .inner
                    .write()
                    .map_err(|_| Error::io(std::io::Error::other("memory lock poisoned")))?;
                let outcome = promote_locked(&mut guard, &from, &to, &observed);
                drop(guard);
                outcome
            })
        })
    }
}

async fn read_body(body: &mut Body<'_>) -> Result<Bytes, Error> {
    traced_async!(internal, "storage", "storage.memory.read_body", {
        let mut data: Vec<u8> = Vec::new();
        loop {
            let next = poll_fn(|cx| Pin::new(&mut *body).poll_next(cx)).await;
            match next {
                None => break,
                Some(Err(error)) => return Err(error),
                Some(Ok(chunk)) => {
                    data.try_reserve(chunk.len()).map_err(|_| Error::TooLarge)?;
                    data.extend_from_slice(&chunk);
                }
            }
        }
        Ok(Bytes::from(data))
    })
}

fn find<'a>(inner: &'a Inner, key: &BackendKey) -> Option<&'a Stored> {
    match key.area() {
        BackendArea::Quarantine => inner.quarantine.get(key.path()),
        BackendArea::Ready => inner.ready.get(key.path()),
    }
}

#[allow(
    clippy::excessive_nesting,
    reason = "precondição sequencial de put precisa checar quarentena e ready sob o mesmo lock"
)]
fn check_precondition(inner: &Inner, path: &ObjectPath, opts: &BackendPut) -> Result<(), Error> {
    traced_sync!(internal, "storage", "storage.memory.precondition", {
        match opts.absence {
            AbsencePrecondition::None => {}
            AbsencePrecondition::BothAreas => {
                if inner.quarantine.contains_key(path) || inner.ready.contains_key(path) {
                    return Err(Error::PreconditionFailed);
                }
            }
            AbsencePrecondition::QuarantineOnly => {
                if inner.quarantine.contains_key(path) {
                    return Err(Error::PreconditionFailed);
                }
            }
        }
        if let Some(observed) = &opts.if_match {
            if let Some(stored) = inner.quarantine.get(path) {
                if stored.info.etag != *observed {
                    return Err(Error::PreconditionFailed);
                }
                return Ok(());
            }
            if inner.ready.contains_key(path) {
                return Err(Error::StateConflict);
            }
            return Err(Error::PreconditionFailed);
        }
        Ok(())
    })
}

fn promote_locked(
    inner: &mut Inner,
    from: &BackendKey,
    to: &BackendKey,
    observed: &Etag,
) -> Result<BackendInfo, Error> {
    traced_sync!(internal, "storage", "storage.memory.promote_locked", {
        if let Some(stored) = inner.quarantine.get(from.path())
            && stored.info.etag != *observed
        {
            return Err(Error::StateConflict);
        }
        if let Some(stored) = inner.quarantine.remove(from.path()) {
            let info = stored.info.clone();
            inner.ready.insert(to.path().clone(), stored);
            return Ok(info);
        }
        if let Some(stored) = inner.ready.get(to.path()) {
            if stored.info.etag == *observed {
                return Ok(stored.info.clone());
            }
            return Err(Error::StateConflict);
        }
        Err(Error::NotFound)
    })
}

fn slice_bytes(bytes: &Bytes, range: ByteRange) -> Result<Bytes, Error> {
    let Ok(start) = usize::try_from(range.start()) else {
        return Err(Error::InvalidRange);
    };
    let Ok(end) = usize::try_from(range.end()) else {
        return Err(Error::InvalidRange);
    };
    if start >= bytes.len() || end > bytes.len() || start >= end {
        return Err(Error::InvalidRange);
    }
    Ok(bytes.slice(start..end))
}

fn matches_prefix(path: &ObjectPath, prefix: &ObjectPath) -> bool {
    let path_text = path.as_str();
    let prefix_text = prefix.as_str();
    if path_text == prefix_text {
        return true;
    }
    path_text
        .strip_prefix(prefix_text)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn list_items(inner: &Inner, query: &BackendList) -> Vec<Result<ObjectInfo, Error>> {
    let map = match query.area {
        BackendArea::Quarantine => &inner.quarantine,
        BackendArea::Ready => &inner.ready,
    };
    let lower = match (&query.start_after, &query.prefix) {
        (Some(start), Some(prefix)) if start >= prefix => Bound::Excluded(start.clone()),
        (Some(start), None) => Bound::Excluded(start.clone()),
        (_, Some(prefix)) => Bound::Included(prefix.clone()),
        (None, None) => Bound::Unbounded,
    };
    let limit = usize::from(query.limit.get());
    let mut items = Vec::new();
    for (path, stored) in map.range((lower, Bound::Unbounded)) {
        if items.len() >= limit {
            break;
        }
        if query
            .prefix
            .as_ref()
            .is_some_and(|prefix| !matches_prefix(path, prefix))
        {
            continue;
        }
        if query
            .start_after
            .as_ref()
            .is_some_and(|start| path <= start)
        {
            continue;
        }
        let state = match query.area {
            BackendArea::Quarantine => ObjectState::Quarantined,
            BackendArea::Ready => ObjectState::Ready,
        };
        items.push(Ok(ObjectInfo {
            path: path.clone(),
            etag: stored.info.etag.clone(),
            size: stored.info.size,
            state,
            digest: stored.info.digest,
            last_modified: stored.info.last_modified,
            media_type: stored.info.media_type.clone(),
            metadata: stored.info.metadata.clone(),
        }));
    }
    items
}
