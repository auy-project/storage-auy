//! Leitura e validação de objetos do backend de disco (cabeçalho, ETag e pré-condições).

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use std::fs::File;
use std::io::Read;

use commons_auy::auy_trace_result;
use rustix::fs::{Mode, OFlags, openat};
use rustix::io::Errno;

use crate::contract::{Error, Etag, MediaType, Metadata, ObjectPath, Sha256};
use crate::disk_container::{DecodedHeader, FIXED_HEADER, parse_prefix, parse_rest};
use crate::disk_fs::{DiskInner, area_fd_inner, map_open_errno, object_name};
use crate::port::{AbsencePrecondition, BackendArea, BackendInfo, BackendKey, BackendPut};

pub(crate) fn info_from(
    digest: &Sha256,
    size: u64,
    media_type: Option<MediaType>,
    metadata: Metadata,
) -> Result<BackendInfo, Error> {
    let mut etag_text = String::with_capacity(71);
    etag_text.push_str("sha256:");
    etag_text.push_str(&digest.to_hex());
    let etag = Etag::try_new(etag_text.into_boxed_str())?;
    Ok(BackendInfo {
        etag,
        size,
        digest: Some(*digest),
        last_modified: None,
        media_type,
        metadata,
    })
}

pub(crate) fn open_named(inner: &DiskInner, area: BackendArea, name: &str) -> Result<File, Error> {
    let fd = openat(
        area_fd_inner(inner, area),
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(map_open_errno)?;
    Ok(File::from(fd))
}

pub(crate) fn open_object(inner: &DiskInner, key: &BackendKey) -> Result<File, Error> {
    auy_trace_result!(internal, "storage", "storage.disk.object.open", {
        open_named(inner, key.area(), &object_name(key.path()))
    })
}

pub(crate) fn read_header(file: &mut File) -> Result<DecodedHeader, Error> {
    traced_sync!(internal, "storage", "storage.disk.object.header", {
        let file_size = file.metadata().map_err(Error::io)?.len();
        let fixed_len = u64::try_from(FIXED_HEADER).map_err(|_| Error::IntegrityMismatch)?;
        if file_size < fixed_len {
            return Err(Error::IntegrityMismatch);
        }
        let mut fixed = [0_u8; FIXED_HEADER];
        file.read_exact(&mut fixed).map_err(Error::io)?;
        let prefix = parse_prefix(&fixed)?;
        let rest_len = prefix
            .path_len
            .checked_add(prefix.media_len)
            .and_then(|value| value.checked_add(prefix.metadata_len))
            .ok_or(Error::IntegrityMismatch)?;
        let mut rest = vec![0_u8; rest_len];
        file.read_exact(&mut rest).map_err(Error::io)?;
        parse_rest(&prefix, &rest, file_size)
    })
}

pub(crate) fn header_info(header: &DecodedHeader) -> Result<BackendInfo, Error> {
    info_from(
        &header.digest,
        header.payload_size,
        header.media_type.clone(),
        header.metadata.clone(),
    )
}

pub(crate) fn head_inner(inner: &DiskInner, key: &BackendKey) -> Result<BackendInfo, Error> {
    traced_sync!(internal, "storage", "storage.disk.object.head", {
        let mut file = open_object(inner, key)?;
        let header = read_header(&mut file)?;
        if header.path != *key.path() {
            return Err(Error::IntegrityMismatch);
        }
        header_info(&header)
    })
}

pub(crate) fn exists(
    inner: &DiskInner,
    area: BackendArea,
    path: &ObjectPath,
) -> Result<bool, Error> {
    let name = object_name(path);
    match openat(
        area_fd_inner(inner, area),
        name.as_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(_fd) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(error) => Err(map_open_errno(error)),
    }
}

pub(crate) fn check_precondition(
    inner: &DiskInner,
    path: &ObjectPath,
    opts: &BackendPut,
) -> Result<(), Error> {
    traced_sync!(internal, "storage", "storage.disk.object.precondition", {
        match opts.absence {
            AbsencePrecondition::None => {}
            AbsencePrecondition::BothAreas => {
                if exists(inner, BackendArea::Quarantine, path)?
                    || exists(inner, BackendArea::Ready, path)?
                {
                    return Err(Error::PreconditionFailed);
                }
            }
            AbsencePrecondition::QuarantineOnly => {
                if exists(inner, BackendArea::Quarantine, path)? {
                    return Err(Error::PreconditionFailed);
                }
            }
        }
        let Some(observed) = &opts.if_match else {
            return Ok(());
        };
        match head_inner(
            inner,
            &BackendKey::new(BackendArea::Quarantine, path.clone()),
        ) {
            Ok(info) if info.etag == *observed => Ok(()),
            Ok(_) => Err(Error::PreconditionFailed),
            Err(Error::NotFound) => {
                if exists(inner, BackendArea::Ready, path)? {
                    Err(Error::StateConflict)
                } else {
                    Err(Error::PreconditionFailed)
                }
            }
            Err(error) => Err(error),
        }
    })
}

pub(crate) fn matches_prefix(path: &ObjectPath, prefix: &ObjectPath) -> bool {
    let text = path.as_str();
    let prefix_text = prefix.as_str();
    text == prefix_text
        || text
            .strip_prefix(prefix_text)
            .is_some_and(|rest| rest.starts_with('/'))
}
