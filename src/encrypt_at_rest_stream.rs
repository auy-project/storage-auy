//! Leitura/decifração em stream, geometria de chunks e ranges.

use std::future::poll_fn;
use std::pin::Pin;

use bytes::Bytes;
use futures_core::Stream;

use crate::contract::{ByteRange, Error};
use crate::port::BodyStream;

use super::EncryptedConfig;
use super::crypto::{Header, Opened, PREFIX_LEN, TAG_BYTES, decrypt_chunk};

/// Leitor assíncrono sobre `BodyStream` com sobra de chunk preservada.
pub(super) struct StreamReader<'a> {
    stream: BodyStream<'a>,
    carry: Bytes,
}

#[allow(
    clippy::excessive_nesting,
    reason = "leitura exata de stream em chunks exige controle de sobra e EOF"
)]
impl<'a> StreamReader<'a> {
    pub(super) fn new(stream: BodyStream<'a>) -> Self {
        Self {
            stream,
            carry: Bytes::new(),
        }
    }

    pub(super) async fn read_exact(&mut self, len: usize) -> Result<Vec<u8>, Error> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        out.try_reserve(len).map_err(|_| Error::TooLarge)?;
        while out.len() < len {
            if !self.carry.is_empty() {
                let remaining = len.checked_sub(out.len()).ok_or(Error::IntegrityMismatch)?;
                let take = remaining.min(self.carry.len());
                let part = self.carry.split_to(take);
                out.extend_from_slice(&part);
                continue;
            }
            match poll_fn(|cx| Pin::new(&mut self.stream).poll_next(cx)).await {
                None => return Err(Error::IntegrityMismatch),
                Some(Err(error)) => return Err(error),
                Some(Ok(bytes)) => {
                    if !bytes.is_empty() {
                        self.carry = bytes;
                    }
                }
            }
        }
        Ok(out)
    }

    pub(super) async fn discard_exact(&mut self, len: usize) -> Result<(), Error> {
        let mut remaining = len;
        while remaining > 0 {
            if !self.carry.is_empty() {
                let take = remaining.min(self.carry.len());
                let dropped = self.carry.split_to(take);
                drop(dropped);
                remaining = remaining
                    .checked_sub(take)
                    .ok_or(Error::IntegrityMismatch)?;
                continue;
            }
            match poll_fn(|cx| Pin::new(&mut self.stream).poll_next(cx)).await {
                None => return Err(Error::IntegrityMismatch),
                Some(Err(error)) => return Err(error),
                Some(Ok(bytes)) => {
                    if !bytes.is_empty() {
                        self.carry = bytes;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) async fn ensure_eof(&mut self) -> Result<(), Error> {
        if !self.carry.is_empty() {
            return Err(Error::IntegrityMismatch);
        }
        loop {
            match poll_fn(|cx| Pin::new(&mut self.stream).poll_next(cx)).await {
                None => return Ok(()),
                Some(Err(error)) => return Err(error),
                Some(Ok(bytes)) => {
                    if !bytes.is_empty() {
                        return Err(Error::IntegrityMismatch);
                    }
                }
            }
        }
    }
}

pub(super) fn chunk_count(size: u64, chunk_bytes: u64) -> Result<u64, Error> {
    if chunk_bytes == 0 {
        return Err(Error::ConfigInvalid);
    }
    if size == 0 {
        return Ok(0);
    }
    let one = chunk_bytes.checked_sub(1).ok_or(Error::ConfigInvalid)?;
    let adjusted = size.checked_add(one).ok_or(Error::TooLarge)?;
    adjusted.checked_div(chunk_bytes).ok_or(Error::TooLarge)
}

pub(super) fn chunk_plain_len(header: &Header, index: u64) -> Result<u64, Error> {
    let chunk_bytes = u64::from(header.chunk_bytes);
    let count = chunk_count(header.size, chunk_bytes)?;
    if index >= count {
        return Err(Error::IntegrityMismatch);
    }
    let start = index
        .checked_mul(chunk_bytes)
        .ok_or(Error::IntegrityMismatch)?;
    let remaining = header
        .size
        .checked_sub(start)
        .ok_or(Error::IntegrityMismatch)?;
    Ok(remaining.min(chunk_bytes))
}

pub(super) fn chunk_cipher_len(header: &Header, index: u64) -> Result<usize, Error> {
    let plain = chunk_plain_len(header, index)?;
    let total = plain
        .checked_add(u64::try_from(TAG_BYTES).map_err(|_| Error::IntegrityMismatch)?)
        .ok_or(Error::IntegrityMismatch)?;
    usize::try_from(total).map_err(|_| Error::IntegrityMismatch)
}

pub(super) fn content_base(opened: &Opened) -> Result<u64, Error> {
    let prefix = u64::try_from(PREFIX_LEN).map_err(|_| Error::IntegrityMismatch)?;
    let header = u64::try_from(opened.header_cipher_len).map_err(|_| Error::IntegrityMismatch)?;
    prefix.checked_add(header).ok_or(Error::IntegrityMismatch)
}

pub(super) fn chunk_offset(opened: &Opened, index: u64) -> Result<u64, Error> {
    let chunk_bytes = u64::from(opened.header.chunk_bytes);
    let tag = u64::try_from(TAG_BYTES).map_err(|_| Error::IntegrityMismatch)?;
    let stride = chunk_bytes
        .checked_add(tag)
        .ok_or(Error::IntegrityMismatch)?;
    let delta = index.checked_mul(stride).ok_or(Error::IntegrityMismatch)?;
    content_base(opened)?
        .checked_add(delta)
        .ok_or(Error::IntegrityMismatch)
}

pub(super) fn covering_span(opened: &Opened, first: u64, last: u64) -> Result<(u64, u64), Error> {
    if last < first {
        return Err(Error::IntegrityMismatch);
    }
    let start = chunk_offset(opened, first)?;
    let span_count = last
        .checked_sub(first)
        .and_then(|v| v.checked_add(1))
        .ok_or(Error::IntegrityMismatch)?;
    let tag = u64::try_from(TAG_BYTES).map_err(|_| Error::IntegrityMismatch)?;
    let stride = u64::from(opened.header.chunk_bytes)
        .checked_add(tag)
        .ok_or(Error::IntegrityMismatch)?;
    let full = span_count
        .checked_mul(stride)
        .ok_or(Error::IntegrityMismatch)?;
    let last_plain = chunk_plain_len(&opened.header, last)?;
    let len = full
        .checked_sub(stride)
        .and_then(|v| v.checked_add(last_plain))
        .and_then(|v| v.checked_add(tag))
        .ok_or(Error::IntegrityMismatch)?;
    Ok((start, len))
}

pub(super) struct CoveringRange {
    pub(super) first: u64,
    pub(super) last: u64,
    pub(super) start: u64,
    pub(super) len: u64,
}

pub(super) fn covering_range(opened: &Opened, range: ByteRange) -> Result<CoveringRange, Error> {
    let chunk_bytes = u64::from(opened.header.chunk_bytes);
    if chunk_bytes == 0 {
        return Err(Error::IntegrityMismatch);
    }
    if range.start() >= opened.header.size || range.end() > opened.header.size {
        return Err(Error::InvalidRange);
    }
    let first = range
        .start()
        .checked_div(chunk_bytes)
        .ok_or(Error::InvalidRange)?;
    let end_minus = range.end().checked_sub(1).ok_or(Error::InvalidRange)?;
    let last = end_minus
        .checked_div(chunk_bytes)
        .ok_or(Error::InvalidRange)?;
    let (start, len) = covering_span(opened, first, last)?;
    Ok(CoveringRange {
        first,
        last,
        start,
        len,
    })
}

pub(super) fn chunks_prefix_len(opened: &Opened, first_chunk: u64) -> Result<u64, Error> {
    let tag = u64::try_from(TAG_BYTES).map_err(|_| Error::IntegrityMismatch)?;
    let stride = u64::from(opened.header.chunk_bytes)
        .checked_add(tag)
        .ok_or(Error::IntegrityMismatch)?;
    first_chunk
        .checked_mul(stride)
        .ok_or(Error::IntegrityMismatch)
}

pub(super) fn slice_covering(
    plain: &[u8],
    opened: &Opened,
    first: u64,
    range: ByteRange,
) -> Result<Vec<u8>, Error> {
    let chunk_bytes = u64::from(opened.header.chunk_bytes);
    let base = first
        .checked_mul(chunk_bytes)
        .ok_or(Error::IntegrityMismatch)?;
    let start = range
        .start()
        .checked_sub(base)
        .ok_or(Error::IntegrityMismatch)?;
    let end = start
        .checked_add(range.len())
        .ok_or(Error::IntegrityMismatch)?;
    let start_usize = usize::try_from(start).map_err(|_| Error::IntegrityMismatch)?;
    let end_usize = usize::try_from(end).map_err(|_| Error::IntegrityMismatch)?;
    let slice = plain
        .get(start_usize..end_usize)
        .ok_or(Error::IntegrityMismatch)?;
    Ok(slice.to_vec())
}

/// Decifra todos os chunks restantes do stream e exige EOF exato.
pub(super) async fn decrypt_all_from_reader(
    reader: &mut StreamReader<'_>,
    opened: &Opened,
    config: &EncryptedConfig,
) -> Result<Vec<u8>, Error> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.encrypt_at_rest.stream_decrypt_all",
        { decrypt_all_from_reader_inner(reader, opened, config).await }
    )
}

async fn decrypt_all_from_reader_inner(
    reader: &mut StreamReader<'_>,
    opened: &Opened,
    config: &EncryptedConfig,
) -> Result<Vec<u8>, Error> {
    let header = &opened.header;
    if header.size > config.max_object_size {
        return Err(Error::TooLarge);
    }
    let chunk_count = chunk_count(header.size, u64::from(header.chunk_bytes))?;
    let total_usize = usize::try_from(header.size).map_err(|_| Error::TooLarge)?;
    let mut out = Vec::new();
    out.try_reserve(total_usize).map_err(|_| Error::TooLarge)?;
    for index in 0..chunk_count {
        let plain_len = chunk_plain_len(header, index)?;
        let cipher_len = chunk_cipher_len(header, index)?;
        let cipher = reader.read_exact(cipher_len).await?;
        let plain = decrypt_chunk(opened, index, &cipher)?;
        if u64::try_from(plain.len()).map_err(|_| Error::IntegrityMismatch)? != plain_len {
            return Err(Error::IntegrityMismatch);
        }
        out.extend_from_slice(&plain);
    }
    reader.ensure_eof().await?;
    Ok(out)
}

/// Decifra os chunks `[first, last]` do stream já posicionado no primeiro chunk.
pub(super) async fn decrypt_span_from_reader(
    reader: &mut StreamReader<'_>,
    opened: &Opened,
    first: u64,
    last: u64,
) -> Result<Vec<u8>, Error> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.encrypt_at_rest.stream_decrypt_span",
        { decrypt_span_from_reader_inner(reader, opened, first, last).await }
    )
}

async fn decrypt_span_from_reader_inner(
    reader: &mut StreamReader<'_>,
    opened: &Opened,
    first: u64,
    last: u64,
) -> Result<Vec<u8>, Error> {
    let header = &opened.header;
    let total_chunks = chunk_count(header.size, u64::from(header.chunk_bytes))?;
    if last >= total_chunks || last < first {
        return Err(Error::IntegrityMismatch);
    }
    let mut out = Vec::new();
    let mut index = first;
    while index <= last {
        let cipher_len = chunk_cipher_len(header, index)?;
        let cipher = reader.read_exact(cipher_len).await?;
        let plain = decrypt_chunk(opened, index, &cipher)?;
        out.extend_from_slice(&plain);
        if index == last {
            break;
        }
        index = index.checked_add(1).ok_or(Error::IntegrityMismatch)?;
    }
    Ok(out)
}
