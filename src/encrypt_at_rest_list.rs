//! Listagem ordenada por path lógico decifrando cabeçalhos do backend interno.

use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;

use crate::contract::{Error, ListLimit, ObjectInfo, ObjectPath, ObjectState, UnixTime};
use crate::port::{BackendArea, BackendKey, BackendList, BoxFuture, ListStream, StorageBackend};

use super::EncryptedConfig;
use super::crypto;

pub(super) fn list_stream<'a>(
    inner: &'a dyn StorageBackend,
    config: &'a EncryptedConfig,
    query: BackendList,
) -> ListStream<'a> {
    commons_auy::auy_trace!(
        internal,
        "storage",
        "storage.encrypt_at_rest.list_stream",
        { list_stream_inner(inner, config, query) }
    )
}

fn list_stream_inner<'a>(
    inner: &'a dyn StorageBackend,
    config: &'a EncryptedConfig,
    query: BackendList,
) -> ListStream<'a> {
    let limit = usize::from(query.limit.get());
    Box::pin(EncryptedList {
        inner,
        config,
        area: query.area,
        prefix: query.prefix,
        start_after: query.start_after,
        limit,
        next_after: None,
        page: None,
        page_had_items: false,
        last_physical: None,
        pending: None,
        matched: BTreeMap::new(),
        emitting: None,
        done: false,
    })
}

fn area_state(area: BackendArea) -> ObjectState {
    match area {
        BackendArea::Quarantine => ObjectState::Quarantined,
        BackendArea::Ready => ObjectState::Ready,
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "fase de paginação e término do stream são estado explícito da máquina"
)]
struct EncryptedList<'a> {
    inner: &'a dyn StorageBackend,
    config: &'a EncryptedConfig,
    area: BackendArea,
    prefix: Option<ObjectPath>,
    start_after: Option<ObjectPath>,
    limit: usize,
    next_after: Option<ObjectPath>,
    page: Option<ListStream<'a>>,
    page_had_items: bool,
    last_physical: Option<ObjectPath>,
    pending: Option<BoxFuture<'a, Result<ObjectInfo, Error>>>,
    matched: BTreeMap<ObjectPath, ObjectInfo>,
    emitting: Option<VecDeque<ObjectInfo>>,
    done: bool,
}

impl EncryptedList<'_> {
    #[allow(
        clippy::excessive_nesting,
        reason = "filtro lógico inclui prefixo, cursor e teto de itens retidos"
    )]
    fn accept(&mut self, info: ObjectInfo) {
        if let Some(prefix) = &self.prefix
            && !matches_prefix(&info.path, prefix)
        {
            return;
        }
        if let Some(start) = &self.start_after
            && &info.path <= start
        {
            return;
        }
        self.matched.insert(info.path.clone(), info);
        while self.matched.len() > self.limit {
            if self.matched.pop_last().is_none() {
                break;
            }
        }
    }
}

fn matches_prefix(path: &ObjectPath, prefix: &ObjectPath) -> bool {
    let text = path.as_str();
    let prefix_text = prefix.as_str();
    text == prefix_text
        || text
            .strip_prefix(prefix_text)
            .is_some_and(|rest| rest.starts_with('/'))
}

async fn decode_entry<'a>(
    inner: &'a dyn StorageBackend,
    config: &'a EncryptedConfig,
    key: BackendKey,
    physical: ObjectPath,
    last_modified: Option<UnixTime>,
) -> Result<ObjectInfo, Error> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.encrypt_at_rest.list_decode",
        { decode_entry_inner(inner, config, key, physical, last_modified).await }
    )
}

async fn decode_entry_inner<'a>(
    inner: &'a dyn StorageBackend,
    config: &'a EncryptedConfig,
    key: BackendKey,
    physical: ObjectPath,
    last_modified: Option<UnixTime>,
) -> Result<ObjectInfo, Error> {
    let state = area_state(key.area());
    let (opened, _info) = crypto::read_opened_from_backend(
        inner,
        &key,
        config,
        &physical,
        crypto::ExpectedPath(None),
    )
    .await?;
    let expected = crypto::opaque_id(config, &opened.header.path)?;
    if expected != physical {
        return Err(Error::IntegrityMismatch);
    }
    let info = crypto::info_from_header(&opened.header, last_modified)?;
    Ok(ObjectInfo {
        path: opened.header.path,
        etag: info.etag,
        size: info.size,
        state,
        digest: info.digest,
        last_modified: info.last_modified,
        media_type: info.media_type,
        metadata: info.metadata,
    })
}

#[allow(
    clippy::too_many_lines,
    clippy::excessive_nesting,
    reason = "máquina de estados única da listagem paginada com decifração sequencial"
)]
impl Stream for EncryptedList<'_> {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if this.done {
                return Poll::Ready(None);
            }
            if let Some(future) = this.pending.as_mut() {
                match future.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Ok(info)) => {
                        this.pending = None;
                        this.accept(info);
                        continue;
                    }
                    Poll::Ready(Err(error)) => {
                        this.pending = None;
                        this.done = true;
                        return Poll::Ready(Some(Err(error)));
                    }
                }
            }
            if let Some(queue) = this.emitting.as_mut() {
                return if let Some(info) = queue.pop_front() {
                    Poll::Ready(Some(Ok(info)))
                } else {
                    this.done = true;
                    Poll::Ready(None)
                };
            }
            if this.page.is_none() {
                let page_limit = match ListLimit::try_new(ListLimit::MAX) {
                    Ok(limit) => limit,
                    Err(error) => {
                        this.done = true;
                        return Poll::Ready(Some(Err(error)));
                    }
                };
                let query = BackendList {
                    area: this.area,
                    prefix: None,
                    start_after: this.next_after.take(),
                    limit: page_limit,
                };
                this.page = Some(this.inner.list(query));
                this.page_had_items = false;
                this.last_physical = None;
            }
            let polled = match this.page.as_mut() {
                Some(page) => page.as_mut().poll_next(cx),
                None => continue,
            };
            match polled {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    this.page = None;
                    if this.page_had_items {
                        this.next_after = this.last_physical.take();
                        this.page_had_items = false;
                    } else {
                        let items: Vec<ObjectInfo> =
                            std::mem::take(&mut this.matched).into_values().collect();
                        this.emitting = Some(VecDeque::from(items));
                    }
                }
                Poll::Ready(Some(Err(error))) => {
                    this.page = None;
                    this.done = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Poll::Ready(Some(Ok(entry))) => {
                    this.page_had_items = true;
                    this.last_physical = Some(entry.path.clone());
                    let physical = entry.path;
                    let key = BackendKey::new(this.area, physical.clone());
                    this.pending = Some(Box::pin(decode_entry(
                        this.inner,
                        this.config,
                        key,
                        physical,
                        entry.last_modified,
                    )));
                }
            }
        }
    }
}
