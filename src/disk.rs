//! Backend de disco confinado: arquivo-container atômico, lock por path e capacidades explícitas.

use std::future::poll_fn;
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;

use commons_auy::{auy_trace, auy_trace_result};
use futures_core::Stream;
use rustix::fs::{AtFlags, renameat, unlinkat};
use rustix::io::Errno;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{ByteRange, Capabilities, Error, Etag, Sha256};
use crate::disk_container::encode_header;
use crate::disk_fs::{
    DiskInner, FileStream, TempGuard, area_fd_inner, lock_path, map_fs_errno, object_name,
    open_inner, open_temp, temp_name,
};
use crate::disk_list::list_stream;
use crate::disk_object::{
    check_precondition, head_inner, header_info, info_from, open_object, read_header,
};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendGet, BackendInfo, BackendKey, BackendList, BackendPut,
    Body, BodyStream, BoxFuture, ListStream, StorageBackend,
};

const MAX_BUFFER_BYTES: usize = 1_048_576;

/// Configuração explícita do backend de disco; sem `Default`.
#[allow(
    clippy::struct_excessive_bools,
    reason = "opções binárias explícitas do contrato de disco"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskConfig {
    /// Raiz absoluta do armazenamento.
    pub root: PathBuf,
    /// Diretório absoluto de locks por path lógico.
    pub lock_dir: PathBuf,
    /// Cria `root`, `lock_dir` e subdiretórios quando ausentes.
    pub create_missing: bool,
    /// Executa `sync_all` antes do commit atômico.
    pub sync_on_commit: bool,
    /// Tamanho do buffer de leitura/escrita por chunk.
    pub buffer_bytes: usize,
}

/// Backend de disco com arquivos hash-flat e lock advisory por path.
#[derive(Clone)]
pub struct DiskBackend {
    inner: Arc<DiskInner>,
}

impl DiskBackend {
    /// Abre a raiz e prepara as áreas; sem `current_dir`, ambiente ou symlink.
    ///
    /// # Errors
    ///
    /// Devolve configuração inválida, symlink/escape ou falha de I/O.
    pub fn open(config: DiskConfig) -> Result<Self, Error> {
        auy_trace_result!(public, "storage", "storage.disk.open", {
            if !config.root.is_absolute()
                || !config.lock_dir.is_absolute()
                || config.buffer_bytes == 0
                || config.buffer_bytes > MAX_BUFFER_BYTES
            {
                return Err(Error::ConfigInvalid);
            }
            let inner = open_inner(&config)?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        })
    }
}

impl StorageBackend for DiskBackend {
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
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.disk.put", {
                put_inner(&inner, key, body, &opts).await
            })
        })
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.disk.get", {
                let (info, stream) = get_inner(&inner, &key, range)?;
                Ok((info, stream))
            })
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.disk.head", {
                head_inner(&inner, &key)
            })
        })
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.disk.delete", {
                delete_inner(&inner, &key)
            })
        })
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        auy_trace!(internal, "storage", "storage.disk.list", {
            list_stream(&self.inner, &query)
        })
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.disk.promote", {
                promote_inner(&inner, &from, &to, &observed)
            })
        })
    }
}

struct Prepared {
    guard: TempGuard,
    digest: Sha256,
    count: u64,
}

async fn write_payload(
    inner: &Arc<DiskInner>,
    key: &BackendKey,
    body: Body<'_>,
    opts: &BackendPut,
) -> Result<Prepared, Error> {
    let (mut temp, guard) = open_temp(inner)?;
    let placeholder = encode_header(
        0,
        &Sha256::from_bytes([0; 32]),
        key.path(),
        opts.media_type.as_ref(),
        &opts.metadata,
    )?;
    temp.write_all(&placeholder).map_err(Error::io)?;
    let mut pinned = Box::pin(body);
    let mut count = 0_u64;
    let mut hasher = Sha256Hasher::new();
    while let Some(next) = poll_fn(|cx| pinned.as_mut().poll_next(cx)).await {
        let chunk = next?;
        let len = u64::try_from(chunk.len()).map_err(|_| Error::TooLarge)?;
        count = count.checked_add(len).ok_or(Error::TooLarge)?;
        hasher.update(&chunk);
        temp.write_all(&chunk).map_err(Error::io)?;
    }
    let digest = finish_digest(&hasher, count, opts)?;
    let header = encode_header(
        count,
        &digest,
        key.path(),
        opts.media_type.as_ref(),
        &opts.metadata,
    )?;
    temp.seek(SeekFrom::Start(0)).map_err(Error::io)?;
    temp.write_all(&header).map_err(Error::io)?;
    temp.flush().map_err(Error::io)?;
    if inner.sync_on_commit {
        temp.sync_all().map_err(Error::io)?;
    }
    drop(temp);
    Ok(Prepared {
        guard,
        digest,
        count,
    })
}

fn finish_digest(hasher: &Sha256Hasher, count: u64, opts: &BackendPut) -> Result<Sha256, Error> {
    if opts.expected_size.is_some_and(|expected| expected != count) {
        return Err(Error::IntegrityMismatch);
    }
    let digest = Sha256::from_bytes(hasher.clone().finalize().into());
    if opts
        .expected_digest
        .is_some_and(|expected| expected != digest)
    {
        return Err(Error::IntegrityMismatch);
    }
    Ok(digest)
}

async fn put_inner(
    inner: &Arc<DiskInner>,
    key: BackendKey,
    body: Body<'_>,
    opts: &BackendPut,
) -> Result<BackendInfo, Error> {
    if opts.if_match.is_some() && opts.absence != AbsencePrecondition::None {
        return Err(Error::ConfigInvalid);
    }
    let prepared = write_payload(inner, &key, body, opts).await?;
    let _lock = lock_path(inner, key.path())?;
    check_precondition(inner, key.path(), opts)?;
    let name = object_name(key.path());
    renameat(
        &inner.staging_fd,
        temp_name(&prepared.guard),
        area_fd_inner(inner, key.area()),
        name.as_str(),
    )
    .map_err(map_fs_errno)?;
    prepared.guard.dismiss();
    info_from(
        &prepared.digest,
        prepared.count,
        opts.media_type.clone(),
        opts.metadata.clone(),
    )
}

fn get_inner(
    inner: &DiskInner,
    key: &BackendKey,
    range: Option<ByteRange>,
) -> Result<(BackendInfo, BodyStream<'static>), Error> {
    let mut file = open_object(inner, key)?;
    let header = read_header(&mut file)?;
    if header.path != *key.path() {
        return Err(Error::IntegrityMismatch);
    }
    let info = header_info(&header)?;
    let base = u64::try_from(header.header_len).map_err(|_| Error::IntegrityMismatch)?;
    let (offset, remaining) = match range {
        None => (base, header.payload_size),
        Some(range) => {
            if range.start() >= header.payload_size || range.end() > header.payload_size {
                return Err(Error::InvalidRange);
            }
            let offset = base.checked_add(range.start()).ok_or(Error::InvalidRange)?;
            (offset, range.len())
        }
    };
    file.seek(SeekFrom::Start(offset)).map_err(Error::io)?;
    let stream = FileStream::stream(file, remaining, inner.buffer_bytes);
    Ok((info, stream))
}

fn delete_inner(inner: &DiskInner, key: &BackendKey) -> Result<(), Error> {
    let name = object_name(key.path());
    match unlinkat(
        area_fd_inner(inner, key.area()),
        name.as_str(),
        AtFlags::empty(),
    ) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(error) => Err(map_fs_errno(error)),
    }
}

fn promote_inner(
    inner: &DiskInner,
    from: &BackendKey,
    to: &BackendKey,
    observed: &Etag,
) -> Result<BackendInfo, Error> {
    if from.area() != BackendArea::Quarantine
        || to.area() != BackendArea::Ready
        || from.path() != to.path()
    {
        return Err(Error::ConfigInvalid);
    }
    let _lock = lock_path(inner, from.path())?;
    match head_inner(inner, from) {
        Ok(info) if info.etag != *observed => Err(Error::StateConflict),
        Ok(info) => rename_promoted(inner, from, info),
        Err(Error::NotFound) => promote_existing(inner, to, observed),
        Err(error) => Err(error),
    }
}

fn rename_promoted(
    inner: &DiskInner,
    from: &BackendKey,
    info: BackendInfo,
) -> Result<BackendInfo, Error> {
    let name = object_name(from.path());
    renameat(
        &inner.quarantine_fd,
        name.as_str(),
        &inner.ready_fd,
        name.as_str(),
    )
    .map_err(map_fs_errno)?;
    Ok(info)
}

fn promote_existing(
    inner: &DiskInner,
    to: &BackendKey,
    observed: &Etag,
) -> Result<BackendInfo, Error> {
    match head_inner(inner, to) {
        Ok(info) if info.etag == *observed => Ok(info),
        Ok(_) => Err(Error::StateConflict),
        Err(error) => Err(error),
    }
}
