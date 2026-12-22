//! Caso de uso `Storage::put`: limite de stream, precondição e quarentena.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::Bytes;
use commons_auy::auy_trace_result;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{
    Capabilities, Error, Etag, ObjectInfo, ObjectPath, ObjectState, PutOptions, Sha256,
    StorageLimits, WritePrecondition,
};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendInfo, BackendKey, BackendPut, Body, BodyStream,
};
use crate::storage::Storage;

#[derive(Clone, Copy)]
enum DigestMode {
    Compute,
    Skip,
}

struct LimitedBody<'a> {
    inner: Body<'a>,
    max: u64,
    count: u64,
    expected_size: Option<u64>,
    expected_digest: Option<Sha256>,
    hasher: Option<Sha256Hasher>,
    digest: Arc<Mutex<Option<Sha256>>>,
    finished: bool,
}

impl<'a> LimitedBody<'a> {
    fn new(
        inner: Body<'a>,
        max: u64,
        expected_size: Option<u64>,
        expected_digest: Option<Sha256>,
        mode: DigestMode,
    ) -> Result<Self, Error> {
        if max == 0 {
            return Err(Error::ConfigInvalid);
        }
        if expected_size.is_some_and(|size| size > max) {
            return Err(Error::TooLarge);
        }
        let hasher = match mode {
            DigestMode::Compute => Some(Sha256Hasher::new()),
            DigestMode::Skip => None,
        };
        Ok(Self {
            inner,
            max,
            count: 0,
            expected_size,
            expected_digest,
            hasher,
            digest: Arc::new(Mutex::new(None)),
            finished: false,
        })
    }

    fn poll_chunk(&mut self, chunk: Bytes) -> Result<Bytes, Error> {
        let chunk_len = u64::try_from(chunk.len()).map_err(|_| Error::TooLarge)?;
        let next = self.count.checked_add(chunk_len).ok_or(Error::TooLarge)?;
        if next > self.max {
            return Err(Error::TooLarge);
        }
        self.count = next;
        if let Some(hasher) = &mut self.hasher {
            hasher.update(&chunk);
        }
        Ok(chunk)
    }

    fn check_eof(&mut self) -> Result<(), Error> {
        if self
            .expected_size
            .is_some_and(|expected| expected != self.count)
        {
            return Err(Error::IntegrityMismatch);
        }
        let Some(hasher) = self.hasher.take() else {
            return Ok(());
        };
        let bytes: [u8; 32] = hasher.finalize().into();
        let digest = Sha256::from_bytes(bytes);
        if self
            .expected_digest
            .is_some_and(|expected| expected != digest)
        {
            return Err(Error::IntegrityMismatch);
        }
        if let Ok(mut slot) = self.digest.lock() {
            *slot = Some(digest);
        }
        Ok(())
    }
}

impl Stream for LimitedBody<'_> {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(None);
        }
        match Pin::new(&mut this.inner).poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => {
                this.finished = true;
                match this.check_eof() {
                    Ok(()) => Poll::Ready(None),
                    Err(error) => Poll::Ready(Some(Err(error))),
                }
            }
            Poll::Ready(Some(Err(error))) => {
                this.finished = true;
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(Some(Ok(chunk))) => match this.poll_chunk(chunk) {
                Ok(chunk) => Poll::Ready(Some(Ok(chunk))),
                Err(error) => {
                    this.finished = true;
                    Poll::Ready(Some(Err(error)))
                }
            },
        }
    }
}

fn translate_precondition(
    capabilities: Capabilities,
    precondition: &WritePrecondition,
) -> Result<(Option<Etag>, bool), Error> {
    match precondition {
        WritePrecondition::Unconditional => Ok((None, false)),
        WritePrecondition::CreateOnly => {
            if capabilities.conditional_write {
                Ok((None, true))
            } else {
                Err(Error::UnsupportedCapability)
            }
        }
        WritePrecondition::Match(etag) => {
            if capabilities.conditional_write {
                Ok((Some(etag.clone()), false))
            } else {
                Err(Error::UnsupportedCapability)
            }
        }
    }
}

fn effective_max(limits: &StorageLimits, requested: Option<u64>) -> Result<u64, Error> {
    let limit = limits.max_object_size();
    let value = requested.map_or(limit, |max| max.min(limit));
    if value == 0 {
        return Err(Error::ConfigInvalid);
    }
    Ok(value)
}

impl Storage {
    async fn stage_put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> Result<BackendInfo, Error> {
        auy_trace_result!(internal, "storage", "storage.put.stage", {
            self.backend.put(key, body, opts).await
        })
    }

    /// Grava o corpo em quarentena; nunca grava diretamente em ready.
    ///
    /// # Errors
    ///
    /// Devolve erro de limite, integridade, precondição, capacidade ou backend.
    pub async fn put(
        &self,
        path: ObjectPath,
        body: Body<'_>,
        opts: PutOptions,
    ) -> Result<ObjectInfo, Error> {
        auy_trace_result!(public, "storage", "storage.put", {
            self.limits.validate_path(&path)?;
            self.limits.validate_metadata_limits(&opts.metadata)?;
            let capabilities = self.backend.capabilities();
            let effective_max = effective_max(&self.limits, opts.max_size)?;
            let (if_match, if_none_match) =
                translate_precondition(capabilities, &opts.precondition)?;
            let mode = if capabilities.digest && opts.expected_digest.is_none() {
                DigestMode::Skip
            } else {
                DigestMode::Compute
            };
            let limited = auy_trace_result!(internal, "storage", "storage.put.stream_limit", {
                LimitedBody::new(
                    body,
                    effective_max,
                    opts.expected_size,
                    opts.expected_digest,
                    mode,
                )
            })?;
            let digest_slot = Arc::clone(&limited.digest);
            let wrapped: BodyStream<'_> = Box::pin(limited);
            let absence = if if_none_match {
                AbsencePrecondition::BothAreas
            } else {
                AbsencePrecondition::None
            };
            let backend_opts = BackendPut {
                media_type: opts.media_type.clone(),
                metadata: opts.metadata.clone(),
                if_match,
                absence,
                expected_size: opts.expected_size,
                expected_digest: opts.expected_digest,
            };
            let key = BackendKey::new(BackendArea::Quarantine, path.clone());
            let mut info = self
                .stage_put(key, Body::from_stream(wrapped), backend_opts)
                .await?;
            if info.digest.is_none()
                && let Ok(slot) = digest_slot.lock()
            {
                info.digest = *slot;
            }
            Ok(Self::object_info(path, ObjectState::Quarantined, info))
        })
    }
}
