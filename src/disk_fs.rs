//! Auxiliares de capacidade, locks, temporários e streams do backend de disco.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use bytes::Bytes;
use fs2::FileExt;
use futures_core::Stream;
use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, open, openat, unlinkat};
use rustix::io::Errno;
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::{Error, ObjectPath};
use crate::disk::DiskConfig;
use crate::port::BackendArea;
use crate::port::BodyStream;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

pub(crate) struct DiskInner {
    pub(crate) quarantine_fd: OwnedFd,
    pub(crate) ready_fd: OwnedFd,
    pub(crate) staging_fd: OwnedFd,
    pub(crate) locks_fd: OwnedFd,
    pub(crate) sync_on_commit: bool,
    pub(crate) buffer_bytes: usize,
}

#[derive(Clone, Copy)]
enum MissingDir {
    Create,
    Deny,
}

pub(crate) fn open_inner(config: &DiskConfig) -> Result<DiskInner, Error> {
    traced_sync!(internal, "storage", "storage.disk.fs.open_inner", {
        let missing = if config.create_missing {
            MissingDir::Create
        } else {
            MissingDir::Deny
        };
        prepare_dir(&config.root, missing)?;
        prepare_dir(&config.lock_dir, missing)?;
        let root_fd = open_dir_path(&config.root)?;
        let quarantine_fd = ensure_subdir(&root_fd, "quarantine", missing)?;
        let ready_fd = ensure_subdir(&root_fd, "ready", missing)?;
        let staging_fd = ensure_subdir(&root_fd, ".staging", missing)?;
        let locks_fd = open_dir_path(&config.lock_dir)?;
        Ok(DiskInner {
            quarantine_fd,
            ready_fd,
            staging_fd,
            locks_fd,
            sync_on_commit: config.sync_on_commit,
            buffer_bytes: config.buffer_bytes,
        })
    })
}

fn prepare_dir(path: &Path, missing: MissingDir) -> Result<(), Error> {
    if !path.exists() {
        if matches!(missing, MissingDir::Deny) {
            return Err(Error::ConfigInvalid);
        }
        std::fs::create_dir_all(path).map_err(Error::io)?;
    }
    if std::fs::symlink_metadata(path)
        .map_err(Error::io)?
        .file_type()
        .is_symlink()
    {
        return Err(Error::InvalidPath);
    }
    Ok(())
}

fn open_dir_path(path: &Path) -> Result<OwnedFd, Error> {
    open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(map_open_errno)
}

fn ensure_subdir(parent: &OwnedFd, name: &str, missing: MissingDir) -> Result<OwnedFd, Error> {
    if matches!(missing, MissingDir::Create) {
        match mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(map_fs_errno(error)),
        }
    }
    openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| {
        if error == Errno::NOENT && matches!(missing, MissingDir::Deny) {
            Error::ConfigInvalid
        } else {
            map_open_errno(error)
        }
    })
}

pub(crate) fn map_fs_errno(error: Errno) -> Error {
    Error::io(std::io::Error::from(error))
}

pub(crate) fn map_open_errno(error: Errno) -> Error {
    if error == Errno::NOENT {
        Error::NotFound
    } else if error == Errno::LOOP {
        Error::InvalidPath
    } else {
        map_fs_errno(error)
    }
}

pub(crate) const fn area_fd_inner(inner: &DiskInner, area: BackendArea) -> &OwnedFd {
    match area {
        BackendArea::Quarantine => &inner.quarantine_fd,
        BackendArea::Ready => &inner.ready_fd,
    }
}

pub(crate) fn object_name(path: &ObjectPath) -> String {
    let digest = Sha256Hasher::digest(path.as_str().as_bytes());
    let mut name = hex_bytes(&digest);
    name.push_str(".obj");
    name
}

pub(crate) fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let high = usize::from(byte >> 4);
        let low = usize::from(byte & 0x0f);
        if let Some(ch) = HEX.get(high) {
            out.push(char::from(*ch));
        }
        if let Some(ch) = HEX.get(low) {
            out.push(char::from(*ch));
        }
    }
    out
}

pub(crate) fn lock_path(inner: &DiskInner, path: &ObjectPath) -> Result<File, Error> {
    traced_sync!(internal, "storage", "storage.disk.fs.lock", {
        let digest = Sha256Hasher::digest(path.as_str().as_bytes());
        let mut name = String::with_capacity(69);
        name.push_str(&hex_bytes(&digest));
        name.push_str(".lock");
        let fd = openat(
            &inner.locks_fd,
            name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(map_fs_errno)?;
        let file = File::from(fd);
        FileExt::lock_exclusive(&file).map_err(Error::io)?;
        Ok(file)
    })
}

pub(crate) struct TempGuard {
    inner: Arc<DiskInner>,
    name: String,
    dismissed: bool,
}

impl TempGuard {
    pub(crate) fn dismiss(mut self) {
        self.dismissed = true;
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if !self.dismissed {
            let _cleanup = unlinkat(&self.inner.staging_fd, self.name.as_str(), AtFlags::empty());
        }
    }
}

pub(crate) fn open_temp(inner: &Arc<DiskInner>) -> Result<(File, TempGuard), Error> {
    traced_sync!(internal, "storage", "storage.disk.fs.open_temp", {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let name = format!("tmp-{}-{sequence}", std::process::id());
        let fd = openat(
            &inner.staging_fd,
            name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(map_fs_errno)?;
        let guard = TempGuard {
            inner: Arc::clone(inner),
            name,
            dismissed: false,
        };
        Ok((File::from(fd), guard))
    })
}

pub(crate) fn temp_name(guard: &TempGuard) -> &str {
    &guard.name
}

pub(crate) struct FileStream {
    file: File,
    remaining: u64,
    buffer_bytes: usize,
}

impl FileStream {
    pub(crate) fn stream(file: File, remaining: u64, buffer_bytes: usize) -> BodyStream<'static> {
        Box::pin(Self {
            file,
            remaining,
            buffer_bytes,
        })
    }
}

impl Stream for FileStream {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.remaining == 0 {
            return Poll::Ready(None);
        }
        let buffer_u64 = u64::try_from(this.buffer_bytes).unwrap_or(1);
        let wanted = usize::try_from(this.remaining.min(buffer_u64)).unwrap_or(1);
        let mut buffer = vec![0_u8; wanted];
        match this.file.read(&mut buffer) {
            Ok(0) => {
                this.remaining = 0;
                Poll::Ready(Some(Err(Error::io(std::io::Error::from(
                    std::io::ErrorKind::UnexpectedEof,
                )))))
            }
            Ok(read) => {
                buffer.truncate(read);
                let read_u64 = u64::try_from(read).unwrap_or(0);
                this.remaining = this.remaining.saturating_sub(read_u64);
                Poll::Ready(Some(Ok(Bytes::from(buffer))))
            }
            Err(error) => {
                this.remaining = 0;
                Poll::Ready(Some(Err(Error::io(error))))
            }
        }
    }
}
