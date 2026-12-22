//! Listagem paginada por prefixo do backend de disco.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use std::pin::Pin;
use std::task::{Context, Poll};

use commons_auy::auy_trace;
use futures_core::Stream;
use rustix::fs::{Dir, FileType};

use crate::contract::{Error, ObjectInfo, ObjectPath, ObjectState};
use crate::disk_fs::{DiskInner, area_fd_inner, map_fs_errno, object_name};
use crate::disk_object::{header_info, matches_prefix, open_named, read_header};
use crate::port::{BackendArea, BackendInfo, BackendList, ListStream};

struct VecList {
    items: std::vec::IntoIter<Result<ObjectInfo, Error>>,
}

impl Stream for VecList {
    type Item = Result<ObjectInfo, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.get_mut().items.next())
    }
}

pub(crate) fn list_stream(inner: &DiskInner, query: &BackendList) -> ListStream<'static> {
    auy_trace!(internal, "storage", "storage.disk.list_stream", {
        let items = list_inner(inner, query);
        Box::pin(VecList {
            items: items.into_iter(),
        })
    })
}

fn read_entry(
    inner: &DiskInner,
    area: BackendArea,
    name: &str,
) -> Result<(ObjectPath, BackendInfo), Error> {
    let mut file = open_named(inner, area, name)?;
    let header = read_header(&mut file)?;
    if object_name(&header.path) != name {
        return Err(Error::IntegrityMismatch);
    }
    let info = header_info(&header)?;
    Ok((header.path, info))
}

fn list_inner(inner: &DiskInner, query: &BackendList) -> Vec<Result<ObjectInfo, Error>> {
    let base = area_fd_inner(inner, query.area);
    let entries = match Dir::read_from(base) {
        Ok(entries) => entries,
        Err(error) => return vec![Err(map_fs_errno(error))],
    };
    let mut found: Vec<(ObjectPath, BackendInfo)> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return vec![Err(map_fs_errno(error))],
        };
        let name_bytes = entry.file_name().to_bytes();
        if name_bytes == b"." || name_bytes == b".." {
            continue;
        }
        if !matches!(entry.file_type(), FileType::RegularFile) {
            continue;
        }
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            continue;
        };
        match read_entry(inner, query.area, name) {
            Ok(found_entry) => found.push(found_entry),
            Err(error) => return vec![Err(error)],
        }
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
        .into_iter()
        .filter(|(path, _)| matches_query(path, query))
        .take(usize::from(query.limit.get()))
        .map(|(path, info)| Ok(to_object_info(query.area, path, info)))
        .collect()
}

fn matches_query(path: &ObjectPath, query: &BackendList) -> bool {
    if query
        .prefix
        .as_ref()
        .is_some_and(|prefix| !matches_prefix(path, prefix))
    {
        return false;
    }
    query
        .start_after
        .as_ref()
        .is_none_or(|after| path.as_str() > after.as_str())
}

fn to_object_info(area: BackendArea, path: ObjectPath, info: BackendInfo) -> ObjectInfo {
    ObjectInfo {
        path,
        etag: info.etag,
        size: info.size,
        state: match area {
            BackendArea::Quarantine => ObjectState::Quarantined,
            BackendArea::Ready => ObjectState::Ready,
        },
        digest: info.digest,
        last_modified: info.last_modified,
        media_type: info.media_type,
        metadata: info.metadata,
    }
}
