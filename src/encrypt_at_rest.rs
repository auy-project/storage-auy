//! Backend cifrado em repouso: envelope XChaCha20-Poly1305 + HMAC-SHA-256 sob `StorageBackend`.

use std::fmt;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use commons_auy::{auy_trace, auy_trace_result};
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{ByteRange, Capabilities, Error, Etag, Metadata, ObjectPath, Sha256};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendGet, BackendInfo, BackendKey, BackendList, BackendPut,
    Body, BodyStream, BoxFuture, ListStream, StorageBackend,
};

const MAX_CHUNK_BYTES: u32 = 67_108_864;
const MAX_NAMESPACE_BYTES: usize = 256;

#[path = "encrypt_at_rest_config.rs"]
mod config;
pub use config::{EncryptedConfig, EncryptedConfigInput, EncryptedKeyring};

#[path = "encrypt_at_rest_crypto.rs"]
mod crypto;
#[path = "encrypt_at_rest_list.rs"]
mod list;
#[path = "encrypt_at_rest_rotate.rs"]
mod rotate;
#[path = "encrypt_at_rest_stream.rs"]
mod stream;
/// Backend que cifra cada objeto e delega I/O ao backend interno.
#[derive(Clone)]
pub struct EncryptedBackend {
    inner: Arc<dyn StorageBackend>,
    config: EncryptedConfig,
}

impl fmt::Debug for EncryptedBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("EncryptedBackend(<redacted>)")
    }
}

impl EncryptedBackend {
    /// Monta o wrapper sobre o backend interno e configuração já validada.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] se a configuração não passar na validação explícita.
    pub fn new(inner: Arc<dyn StorageBackend>, config: EncryptedConfig) -> Result<Self, Error> {
        auy_trace_result!(public, "storage", "storage.encrypt_at_rest.new", {
            config.validate()?;
            Ok(Self { inner, config })
        })
    }

    async fn put_inner(
        &self,
        key: BackendKey,
        body: Body<'_>,
        opts: BackendPut,
    ) -> Result<BackendInfo, Error> {
        if opts.if_match.is_some() && opts.absence != AbsencePrecondition::None {
            return Err(Error::ConfigInvalid);
        }
        let requires_conditional =
            opts.if_match.is_some() || opts.absence != AbsencePrecondition::None;
        if requires_conditional && !self.inner.capabilities().conditional_write {
            return Err(Error::UnsupportedCapability);
        }
        let opaque = crypto::opaque_id(&self.config, key.path())?;
        let inner_if_match = self.translate_if_match(key.path(), &opaque, &opts).await?;
        let (plain, digest) = read_plain_body(body, &self.config, &opts).await?;
        let size = u64::try_from(plain.len()).map_err(|_| Error::IntegrityMismatch)?;
        let header = crypto::Header {
            path: key.path().clone(),
            size,
            chunk_bytes: self.config.chunk_bytes,
            digest,
            media_type: opts.media_type.clone(),
            metadata: opts.metadata.clone(),
        };
        let container = crypto::encrypt_container(&self.config.keyring, &opaque, &header, &plain)?;
        let container_len = u64::try_from(container.len()).map_err(|_| Error::TooLarge)?;
        let inner_opts = BackendPut {
            media_type: None,
            metadata: Metadata::empty(),
            if_match: inner_if_match,
            absence: opts.absence,
            expected_size: Some(container_len),
            expected_digest: None,
        };
        let inner_key = BackendKey::new(key.area(), opaque);
        let inner_info = self
            .inner
            .put(
                inner_key,
                Body::from_bytes(Bytes::from(container)),
                inner_opts,
            )
            .await?;
        crypto::info_from_header(&header, inner_info.last_modified)
    }

    #[allow(
        clippy::excessive_nesting,
        reason = "tradução de ETag lógico para físico combina leitura autenticada e estado da área"
    )]
    async fn translate_if_match(
        &self,
        path: &ObjectPath,
        opaque: &ObjectPath,
        opts: &BackendPut,
    ) -> Result<Option<Etag>, Error> {
        let Some(observed) = &opts.if_match else {
            return Ok(None);
        };
        let quarantine_key = BackendKey::new(BackendArea::Quarantine, opaque.clone());
        let expected = crypto::ExpectedPath(Some(path));
        match crypto::read_opened_from_backend(
            self.inner.as_ref(),
            &quarantine_key,
            &self.config,
            opaque,
            expected,
        )
        .await
        {
            Ok((opened, info)) => {
                if crypto::plaintext_etag(&opened.header.digest)? != *observed {
                    return Err(Error::PreconditionFailed);
                }
                Ok(Some(info.etag))
            }
            Err(Error::NotFound) => {
                let ready_key = BackendKey::new(BackendArea::Ready, opaque.clone());
                match self.inner.head(ready_key).await {
                    Ok(_) => Err(Error::StateConflict),
                    Err(Error::NotFound) => Err(Error::PreconditionFailed),
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "leitura completa, range por range interno e fallback de stream compartilham formato"
    )]
    async fn get_inner(
        &self,
        key: BackendKey,
        range: Option<ByteRange>,
    ) -> Result<(BackendInfo, Vec<u8>), Error> {
        let opaque = crypto::opaque_id(&self.config, key.path())?;
        let inner_key = BackendKey::new(key.area(), opaque.clone());
        let expected = crypto::ExpectedPath(Some(key.path()));
        match range {
            None => {
                let (inner_info, stream) = self.inner.get(inner_key, None).await?;
                let mut reader = stream::StreamReader::new(stream);
                let opened =
                    crypto::open_from_reader(&mut reader, &self.config, &opaque, expected).await?;
                let plain =
                    stream::decrypt_all_from_reader(&mut reader, &opened, &self.config).await?;
                let info = crypto::info_from_header(&opened.header, inner_info.last_modified)?;
                Ok((info, plain))
            }
            Some(range) if self.inner.capabilities().range => {
                let (opened, inner_info) = crypto::read_opened_from_backend(
                    self.inner.as_ref(),
                    &inner_key,
                    &self.config,
                    &opaque,
                    expected,
                )
                .await?;
                let covering = stream::covering_range(&opened, range)?;
                let span_range = ByteRange::new(covering.start, covering.len)
                    .map_err(|_| Error::IntegrityMismatch)?;
                let (chunk_info, stream) = self
                    .inner
                    .get(inner_key, Some(span_range))
                    .await
                    .map_err(map_range_corruption)?;
                let mut reader = stream::StreamReader::new(stream);
                let plain_cover = stream::decrypt_span_from_reader(
                    &mut reader,
                    &opened,
                    covering.first,
                    covering.last,
                )
                .await?;
                let plain = stream::slice_covering(&plain_cover, &opened, covering.first, range)?;
                let modified = chunk_info.last_modified.or(inner_info.last_modified);
                let info = crypto::info_from_header(&opened.header, modified)?;
                Ok((info, plain))
            }
            Some(range) => {
                let (inner_info, stream) = self.inner.get(inner_key, None).await?;
                let mut reader = stream::StreamReader::new(stream);
                let opened =
                    crypto::open_from_reader(&mut reader, &self.config, &opaque, expected).await?;
                let covering = stream::covering_range(&opened, range)?;
                let skip = stream::chunks_prefix_len(&opened, covering.first)?;
                let skip_usize = usize::try_from(skip).map_err(|_| Error::IntegrityMismatch)?;
                reader.discard_exact(skip_usize).await?;
                let plain_cover = stream::decrypt_span_from_reader(
                    &mut reader,
                    &opened,
                    covering.first,
                    covering.last,
                )
                .await?;
                let plain = stream::slice_covering(&plain_cover, &opened, covering.first, range)?;
                let info = crypto::info_from_header(&opened.header, inner_info.last_modified)?;
                Ok((info, plain))
            }
        }
    }

    async fn head_inner(&self, key: BackendKey) -> Result<BackendInfo, Error> {
        let opaque = crypto::opaque_id(&self.config, key.path())?;
        let inner_key = BackendKey::new(key.area(), opaque.clone());
        let expected = crypto::ExpectedPath(Some(key.path()));
        let (opened, info) = crypto::read_opened_from_backend(
            self.inner.as_ref(),
            &inner_key,
            &self.config,
            &opaque,
            expected,
        )
        .await?;
        crypto::info_from_header(&opened.header, info.last_modified)
    }

    #[allow(
        clippy::excessive_nesting,
        reason = "promoção idempotente precisa distinguir quarentena, ready e conflitos"
    )]
    async fn promote_inner(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: Etag,
    ) -> Result<BackendInfo, Error> {
        if from.area() != BackendArea::Quarantine
            || to.area() != BackendArea::Ready
            || from.path() != to.path()
        {
            return Err(Error::ConfigInvalid);
        }
        if !self.inner.capabilities().conditional_write {
            return Err(Error::UnsupportedCapability);
        }
        let path = from.path();
        let opaque = crypto::opaque_id(&self.config, path)?;
        let inner_from = BackendKey::new(BackendArea::Quarantine, opaque.clone());
        let inner_to = BackendKey::new(BackendArea::Ready, opaque.clone());
        let expected = crypto::ExpectedPath(Some(path));
        let (opened, info) = match crypto::read_opened_from_backend(
            self.inner.as_ref(),
            &inner_from,
            &self.config,
            &opaque,
            expected,
        )
        .await
        {
            Ok(found) => found,
            Err(Error::NotFound) => {
                let (opened, ready_info) = crypto::read_opened_from_backend(
                    self.inner.as_ref(),
                    &inner_to,
                    &self.config,
                    &opaque,
                    expected,
                )
                .await?;
                if crypto::plaintext_etag(&opened.header.digest)? != observed {
                    return Err(Error::StateConflict);
                }
                let promoted = self
                    .inner
                    .promote(inner_from, inner_to, ready_info.etag)
                    .await?;
                let modified = promoted.last_modified.or(ready_info.last_modified);
                return crypto::info_from_header(&opened.header, modified);
            }
            Err(error) => return Err(error),
        };
        if crypto::plaintext_etag(&opened.header.digest)? != observed {
            return Err(Error::StateConflict);
        }
        let promoted = self.inner.promote(inner_from, inner_to, info.etag).await?;
        let modified = promoted.last_modified.or(info.last_modified);
        crypto::info_from_header(&opened.header, modified)
    }
}

fn map_range_corruption(error: Error) -> Error {
    match error {
        Error::InvalidRange => Error::IntegrityMismatch,
        other => other,
    }
}

#[allow(
    clippy::excessive_nesting,
    reason = "limite e digest do corpo são conferidos no laço de poll do stream"
)]
async fn read_plain_body(
    mut body: Body<'_>,
    config: &EncryptedConfig,
    opts: &BackendPut,
) -> Result<(Vec<u8>, Sha256), Error> {
    config.validate()?;
    let max = config.max_object_size;
    if opts.expected_size.is_some_and(|size| size > max) {
        return Err(Error::TooLarge);
    }
    let mut data = Vec::new();
    let mut count = 0_u64;
    let mut hasher = Sha256Hasher::new();
    loop {
        let next = poll_fn(|cx| Pin::new(&mut body).poll_next(cx)).await;
        match next {
            None => break,
            Some(Err(error)) => return Err(error),
            Some(Ok(chunk)) => {
                let len = u64::try_from(chunk.len()).map_err(|_| Error::TooLarge)?;
                let next_count = count.checked_add(len).ok_or(Error::TooLarge)?;
                if next_count > max {
                    return Err(Error::TooLarge);
                }
                data.try_reserve(chunk.len()).map_err(|_| Error::TooLarge)?;
                data.extend_from_slice(&chunk);
                hasher.update(&chunk);
                count = next_count;
            }
        }
    }
    if opts.expected_size.is_some_and(|expected| expected != count) {
        return Err(Error::IntegrityMismatch);
    }
    let digest = Sha256::from_bytes(hasher.finalize().into());
    if opts
        .expected_digest
        .is_some_and(|expected| expected != digest)
    {
        return Err(Error::IntegrityMismatch);
    }
    Ok((data, digest))
}

struct OwnedStream {
    bytes: Option<Bytes>,
}

impl OwnedStream {
    fn new(bytes: Bytes) -> Self {
        Self { bytes: Some(bytes) }
    }
}

impl Stream for OwnedStream {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().bytes.take().map(Ok))
    }
}

impl StorageBackend for EncryptedBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            range: true,
            digest: true,
            conditional_write: self.inner.capabilities().conditional_write,
        }
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.put", {
                self.put_inner(key, body, opts).await
            })
        })
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.get", {
                let (info, plain) = self.get_inner(key, range).await?;
                let stream: BodyStream<'_> = Box::pin(OwnedStream::new(Bytes::from(plain)));
                Ok((info, stream))
            })
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.head", {
                self.head_inner(key).await
            })
        })
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.delete", {
                let opaque = crypto::opaque_id(&self.config, key.path())?;
                let inner_key = BackendKey::new(key.area(), opaque);
                self.inner.delete(inner_key).await
            })
        })
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        auy_trace!(internal, "storage", "storage.encrypt_at_rest.list", {
            list::list_stream(self.inner.as_ref(), &self.config, query)
        })
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.promote", {
                self.promote_inner(from, to, observed).await
            })
        })
    }
}
