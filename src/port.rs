//! Portas de I/O neutras do contrato: backend, relógio e streams.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;

use crate::contract::{
    ByteRange, Capabilities, Error, Etag, ListLimit, MediaType, Metadata, ObjectInfo, ObjectPath,
    Sha256, UnixTime,
};

/// Futuro boxed usado na fronteira `dyn` do backend.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Stream de corpo entregue por upload/download sem coletar no núcleo.
pub type BodyStream<'a> = Pin<Box<dyn Stream<Item = Result<Bytes, Error>> + Send + 'a>>;
/// Stream ordenado de itens de listagem.
pub type ListStream<'a> = Pin<Box<dyn Stream<Item = Result<ObjectInfo, Error>> + Send + 'a>>;

/// Corpo de upload; bytes ou stream, sem `Clone` e sem `From` implícito.
pub struct Body<'a> {
    inner: BodyInner<'a>,
}

enum BodyInner<'a> {
    Bytes(Option<Bytes>),
    Stream(BodyStream<'a>),
}

impl<'a> Body<'a> {
    /// Corpo a partir de bytes já em memória.
    #[must_use]
    pub const fn from_bytes(bytes: Bytes) -> Self {
        Self {
            inner: BodyInner::Bytes(Some(bytes)),
        }
    }

    /// Corpo a partir de stream de chunks; o backend lê com backpressure.
    #[must_use]
    pub fn from_stream(stream: BodyStream<'a>) -> Self {
        Self {
            inner: BodyInner::Stream(stream),
        }
    }
}

impl Stream for Body<'_> {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match &mut this.inner {
            BodyInner::Bytes(bytes) => Poll::Ready(bytes.take().map(Ok)),
            BodyInner::Stream(stream) => stream.as_mut().poll_next(cx),
        }
    }
}

/// Relógio de parede para expiração de URLs; não mede spans.
pub trait WallClock: Send + Sync {
    /// Tempo Unix atual; falha de sistema vira `Error::Io`.
    fn now_unix(&self) -> Result<UnixTime, Error>;
}

/// Área física do namespace lógico.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackendArea {
    /// Objetos aguardando veredito; sombreiam ready com o mesmo path.
    Quarantine,
    /// Objetos liberados para entrega.
    Ready,
}

/// Chave física de backend: área + path já validado.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BackendKey {
    area: BackendArea,
    path: ObjectPath,
}

impl BackendKey {
    /// Constrói a chave física a partir de área e path canônico.
    #[must_use]
    pub const fn new(area: BackendArea, path: ObjectPath) -> Self {
        Self { area, path }
    }

    /// Área física da chave.
    #[must_use]
    pub const fn area(&self) -> BackendArea {
        self.area
    }

    /// Path lógico da chave.
    #[must_use]
    pub const fn path(&self) -> &ObjectPath {
        &self.path
    }
}

/// Precondição de ausência exigida antes de gravar uma chave física.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbsencePrecondition {
    /// Nenhuma exigência de ausência.
    None,
    /// Exige ausência tanto na quarentena quanto em ready.
    BothAreas,
    /// Exige ausência apenas na quarentena, reservado ao preparo de troca em ready.
    QuarantineOnly,
}

/// Opções já traduzidas para o backend mecânico; no máximo uma precondição ativa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendPut {
    /// Dica de mídia.
    pub media_type: Option<MediaType>,
    /// Metadata validada.
    pub metadata: Metadata,
    /// ETag esperado para CAS na quarentena.
    pub if_match: Option<Etag>,
    /// Ausência exigida no namespace físico; exclusiva com `if_match`.
    pub absence: AbsencePrecondition,
    /// Tamanho esperado do stream.
    pub expected_size: Option<u64>,
    /// Digest forte esperado do stream.
    pub expected_digest: Option<Sha256>,
}

/// Observação devolvida pelo backend para um objeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendInfo {
    /// ETag opaco observado.
    pub etag: Etag,
    /// Tamanho real em bytes.
    pub size: u64,
    /// Digest forte quando o backend calcula.
    pub digest: Option<Sha256>,
    /// Última modificação observável, quando existe.
    pub last_modified: Option<UnixTime>,
    /// Dica de mídia persistida.
    pub media_type: Option<MediaType>,
    /// Metadata persistida.
    pub metadata: Metadata,
}

/// Entrada física de listagem; reservada para adaptadores que precisam da chave explícita.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendEntry {
    /// Chave física.
    pub key: BackendKey,
    /// Observação do objeto.
    pub info: BackendInfo,
}

/// Consulta mecânica de listagem de uma área.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendList {
    /// Área consultada.
    pub area: BackendArea,
    /// Prefixo segment-aware.
    pub prefix: Option<ObjectPath>,
    /// Cursor exclusivo.
    pub start_after: Option<ObjectPath>,
    /// Teto de itens devolvidos.
    pub limit: ListLimit,
}

/// Resultado de leitura de backend: observação e stream do payload/faixa.
pub type BackendGet<'a> = Result<(BackendInfo, BodyStream<'a>), Error>;

/// Porta de I/O mecânico; não contém regra de quarentena, estado ou autorização.
pub trait StorageBackend: Send + Sync {
    /// Recursos declarados pelo backend, nunca inferidos.
    fn capabilities(&self) -> Capabilities;
    /// Grava o corpo na área da chave e comita apenas no EOF válido.
    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>>;
    /// Lê o objeto ou faixa, sem decidir estado lógico.
    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>>;
    /// Observa metadados sem ler o payload.
    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>>;
    /// Remove o objeto físico; ausente é sucesso idempotente.
    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>>;
    /// Lista uma área em ordem lexicográfica de path.
    fn list(&self, query: BackendList) -> ListStream<'_>;
    /// Move/copia a quarentena para ready sob ETag observado.
    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>>;
}

#[cfg(feature = "memory")]
struct VecStream<T> {
    items: std::vec::IntoIter<Result<T, Error>>,
}

#[cfg(feature = "memory")]
impl<T: Unpin> Stream for VecStream<T> {
    type Item = Result<T, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().items.next())
    }
}

#[cfg(feature = "memory")]
pub(crate) fn bytes_stream<'a>(bytes: Bytes) -> BodyStream<'a> {
    let items: Vec<Result<Bytes, Error>> = vec![Ok(bytes)];
    Box::pin(VecStream {
        items: items.into_iter(),
    })
}

#[cfg(feature = "memory")]
pub(crate) fn list_stream<'a>(items: Vec<Result<ObjectInfo, Error>>) -> ListStream<'a> {
    Box::pin(VecStream {
        items: items.into_iter(),
    })
}
