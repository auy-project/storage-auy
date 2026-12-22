//! Listagem paginada S3 com prefixo de área, cursor e limite.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use aws_sdk_s3::operation::list_objects_v2::ListObjectsV2Output;
use aws_sdk_s3::operation::list_objects_v2::builders::ListObjectsV2FluentBuilder;
use aws_sdk_s3::primitives::DateTime;
use aws_sdk_s3::types::Object;
use commons_auy::auy_trace;
use futures_core::Stream;

use crate::contract::{Error, Metadata, ObjectInfo, ObjectPath, ObjectState, UnixTime};
use crate::port::{BackendArea, BackendList, ListStream};
use crate::s3::{S3Backend, etag_from_s3, map_sdk_error};

type ListFuture = Pin<
    Box<dyn Future<Output = Result<(Vec<ObjectInfo>, Option<String>), Error>> + Send + 'static>,
>;

pub(crate) fn list_stream(backend: S3Backend, query: BackendList) -> ListStream<'static> {
    auy_trace!(internal, "storage", "storage.s3.list_stream", {
        Box::pin(S3ListStream {
            inner: backend,
            query,
            done: false,
            continuation: None,
            received: Vec::new(),
            cursor: 0,
            pending: None,
        })
    })
}

struct S3ListStream {
    inner: S3Backend,
    query: BackendList,
    done: bool,
    continuation: Option<String>,
    received: Vec<ObjectInfo>,
    cursor: usize,
    pending: Option<ListFuture>,
}

impl Stream for S3ListStream {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.cursor < this.received.len() {
            let item = this.received.get(this.cursor).cloned();
            this.cursor = this.cursor.saturating_add(1);
            return Poll::Ready(item.map(Ok));
        }
        if this.done {
            return Poll::Ready(None);
        }
        if this.pending.is_none() {
            let backend = this.inner.clone();
            let query = this.query.clone();
            let continuation = this.continuation.clone();
            this.pending = Some(Box::pin(list_page(backend, query, continuation)));
        }
        let Some(future) = this.pending.as_mut() else {
            return Poll::Ready(None);
        };
        match future.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => {
                this.pending = None;
                this.done = true;
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(Ok((items, next))) => this.advance(items, next, cx),
        }
    }
}

impl S3ListStream {
    fn advance(
        &mut self,
        items: Vec<ObjectInfo>,
        next: Option<String>,
        cx: &Context<'_>,
    ) -> Poll<Option<Result<ObjectInfo, Error>>> {
        self.pending = None;
        self.continuation = next;
        self.done = self.continuation.is_none();
        self.received = items;
        self.cursor = 0;
        if let Some(item) = self.received.first().cloned() {
            self.cursor = 1;
            return Poll::Ready(Some(Ok(item)));
        }
        if self.done {
            return Poll::Ready(None);
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

async fn list_page(
    backend: S3Backend,
    query: BackendList,
    continuation: Option<String>,
) -> Result<(Vec<ObjectInfo>, Option<String>), Error> {
    traced_async!(internal, "storage", "storage.s3.list_page", {
        let request = build_request(&backend, &query, continuation);
        let output = request.send().await.map_err(map_sdk_error)?;
        let items = collect_items(&backend, &query, &output);
        let next = next_token(&output);
        Ok((items, next))
    })
}

fn build_request(
    backend: &S3Backend,
    query: &BackendList,
    continuation: Option<String>,
) -> ListObjectsV2FluentBuilder {
    let prefix = backend.area_prefix(query.area);
    let mut key_prefix = String::from(prefix);
    if let Some(path) = &query.prefix {
        key_prefix.push_str(path.as_str());
    }
    let mut request = backend
        .client()
        .list_objects_v2()
        .bucket(backend.bucket())
        .prefix(&key_prefix)
        .max_keys(i32::from(query.limit.get()));
    if let Some(token) = continuation {
        request = request.continuation_token(token);
    } else if let Some(after) = &query.start_after {
        request = request.start_after(format!("{prefix}{}", after.as_str()));
    }
    request
}

fn collect_items(
    backend: &S3Backend,
    query: &BackendList,
    output: &ListObjectsV2Output,
) -> Vec<ObjectInfo> {
    let prefix = backend.area_prefix(query.area);
    let limit = usize::from(query.limit.get());
    let mut items = Vec::new();
    for object in output.contents() {
        if items.len() >= limit {
            break;
        }
        let Some(item) = object_to_info(query.area, prefix, query, object) else {
            continue;
        };
        items.push(item);
    }
    items
}

fn object_to_info(
    area: BackendArea,
    prefix: &str,
    query: &BackendList,
    object: &Object,
) -> Option<ObjectInfo> {
    let raw_key = object.key()?;
    let rest = raw_key.strip_prefix(prefix)?;
    let path = ObjectPath::parse(rest).ok()?;
    if !matches_query(&path, query) {
        return None;
    }
    let size = object.size().and_then(|value| u64::try_from(value).ok())?;
    let etag = etag_from_s3(object.e_tag()).ok()?;
    Some(ObjectInfo {
        path,
        etag,
        size,
        state: area_state(area),
        digest: None,
        last_modified: datetime_to_unix(object.last_modified()),
        media_type: None,
        metadata: Metadata::empty(),
    })
}

fn matches_query(path: &ObjectPath, query: &BackendList) -> bool {
    if query
        .prefix
        .as_ref()
        .is_some_and(|prefix| !has_prefix(path, prefix))
    {
        return false;
    }
    query
        .start_after
        .as_ref()
        .is_none_or(|after| path.as_str() > after.as_str())
}

fn has_prefix(path: &ObjectPath, prefix: &ObjectPath) -> bool {
    let text = path.as_str();
    let prefix_text = prefix.as_str();
    text == prefix_text
        || text
            .strip_prefix(prefix_text)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn area_state(area: BackendArea) -> ObjectState {
    match area {
        BackendArea::Quarantine => ObjectState::Quarantined,
        BackendArea::Ready => ObjectState::Ready,
    }
}

fn datetime_to_unix(value: Option<&DateTime>) -> Option<UnixTime> {
    let seconds = value?.secs();
    u64::try_from(seconds).ok().map(UnixTime::from_unix_seconds)
}

fn next_token(output: &ListObjectsV2Output) -> Option<String> {
    if output.is_truncated().unwrap_or(false) {
        output.next_continuation_token().map(str::to_owned)
    } else {
        None
    }
}
