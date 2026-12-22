//! Casos de uso `Storage::list` e `Storage::quarantine` com merge ordenado.

use std::cmp::Ordering;
use std::pin::Pin;
use std::task::{Context, Poll};

use commons_auy::auy_trace;
use futures_core::Stream;

use crate::contract::{Error, ListOptions, ObjectInfo, ObjectState};
use crate::port::{BackendArea, BackendList, ListStream, StorageBackend};
use crate::storage::Storage;

#[allow(
    clippy::struct_excessive_bools,
    reason = "estado de poll do merge precisa de done por lado e de término do limite"
)]
struct MergeList<'a> {
    left: ListStream<'a>,
    right: ListStream<'a>,
    left_next: Option<ObjectInfo>,
    right_next: Option<ObjectInfo>,
    left_done: bool,
    right_done: bool,
    remaining: u16,
    finished: bool,
}

impl<'a> MergeList<'a> {
    fn new(left: ListStream<'a>, right: ListStream<'a>, remaining: u16) -> Self {
        Self {
            left,
            right,
            left_next: None,
            right_next: None,
            left_done: false,
            right_done: false,
            remaining,
            finished: false,
        }
    }

    fn select_pair(&mut self, left: ObjectInfo, right: ObjectInfo) -> ObjectInfo {
        match left.path.cmp(&right.path) {
            Ordering::Equal => left,
            Ordering::Less => {
                self.right_next = Some(right);
                left
            }
            Ordering::Greater => {
                self.left_next = Some(left);
                right
            }
        }
    }
}

#[allow(
    clippy::excessive_nesting,
    clippy::too_many_lines,
    reason = "poll de merge de dois streams exige lookahead limitado e estado explícito"
)]
impl Stream for MergeList<'_> {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished || this.remaining == 0 {
            this.finished = true;
            return Poll::Ready(None);
        }
        if !this.left_done && this.left_next.is_none() {
            match this.left.as_mut().poll_next(cx) {
                Poll::Pending => {}
                Poll::Ready(None) => this.left_done = true,
                Poll::Ready(Some(Err(error))) => {
                    this.finished = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Poll::Ready(Some(Ok(info))) => this.left_next = Some(info),
            }
        }
        if !this.right_done && this.right_next.is_none() {
            match this.right.as_mut().poll_next(cx) {
                Poll::Pending => {}
                Poll::Ready(None) => this.right_done = true,
                Poll::Ready(Some(Err(error))) => {
                    this.finished = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Poll::Ready(Some(Ok(info))) => this.right_next = Some(info),
            }
        }
        let left_ready = this.left_next.is_some() || this.left_done;
        let right_ready = this.right_next.is_some() || this.right_done;
        if !left_ready || !right_ready {
            return Poll::Pending;
        }
        let selected = match (this.left_next.take(), this.right_next.take()) {
            (Some(left), Some(right)) => Some(this.select_pair(left, right)),
            (Some(left), None) => Some(left),
            (None, Some(right)) => Some(right),
            (None, None) => None,
        };
        let Some(item) = selected else {
            this.finished = true;
            return Poll::Ready(None);
        };
        let remaining = this.remaining.saturating_sub(1);
        this.remaining = remaining;
        if remaining == 0 {
            this.finished = true;
        }
        Poll::Ready(Some(Ok(item)))
    }
}

struct QuarantineList<'a> {
    inner: ListStream<'a>,
}

struct ErrorOnce {
    error: Option<Error>,
}

impl Stream for ErrorOnce {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().error.take().map(Err))
    }
}

impl Stream for QuarantineList<'_> {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(mut info))) => {
                info.state = ObjectState::Quarantined;
                Poll::Ready(Some(Ok(info)))
            }
            other => other,
        }
    }
}

fn list_page<'a>(
    backend: &'a dyn StorageBackend,
    area: BackendArea,
    opts: &ListOptions,
) -> ListStream<'a> {
    auy_trace!(internal, "storage", "storage.list.page", {
        backend.list(BackendList {
            area,
            prefix: opts.prefix.clone(),
            start_after: opts.start_after.clone(),
            limit: opts.limit,
        })
    })
}

impl Storage {
    /// Lista o namespace lógico com quarentena sombreando ready na mesma ordem lexical.
    pub fn list(&self, opts: ListOptions) -> ListStream<'_> {
        traced_value_sync!(public, "storage", "storage.list", {
            if let Err(error) = self.limits.validate_list_options(&opts) {
                let stream: ListStream<'_> = Box::pin(ErrorOnce { error: Some(error) });
                return stream;
            }
            let backend = self.backend.as_ref();
            let left = list_page(backend, BackendArea::Quarantine, &opts);
            let right = list_page(backend, BackendArea::Ready, &opts);
            let stream: ListStream<'_> = Box::pin(MergeList::new(left, right, opts.limit.get()));
            stream
        })
    }

    /// Lista apenas a área de quarentena, sem segundo estado lógico.
    pub fn quarantine(&self, opts: ListOptions) -> ListStream<'_> {
        traced_value_sync!(public, "storage", "storage.quarantine", {
            if let Err(error) = self.limits.validate_list_options(&opts) {
                let stream: ListStream<'_> = Box::pin(ErrorOnce { error: Some(error) });
                return stream;
            }
            let backend = self.backend.as_ref();
            let inner = list_page(backend, BackendArea::Quarantine, &opts);
            let stream: ListStream<'_> = Box::pin(QuarantineList { inner });
            stream
        })
    }
}
