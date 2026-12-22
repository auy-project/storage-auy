//! Parser ZIP em processo com leitura limitada por entrada, razão e total.
//!
//! Nada é escrito com nome original: cada entrada extraída vira `entry-<n>.bin` ou
//! `nested-<profundidade>-<n>.bin` no workspace. Entradas hostis (traversal, absoluto/drive,
//! `\`, controle, symlink/tipo especial, duplicata ambígua) rejeitam o arquivo inteiro; falha de
//! leitura/CRC de uma entrada vira `Rejected` + `partial`; limites viram `LimitExceeded`.

#![allow(
    clippy::redundant_pub_crate,
    clippy::too_many_lines,
    clippy::excessive_nesting,
    clippy::cognitive_complexity,
    clippy::too_many_arguments,
    reason = "parser concentra a máquina de estados de limites, segurança, recursão e relatório parcial"
)]

use std::collections::BTreeSet;
use std::io::{Cursor, Read, Seek};

use sha2::{Digest, Sha256 as Sha256Hasher};
use zip::ZipArchive;
use zip::result::ZipError;

use super::{ArchivePolicy, EncryptedEntriesPolicy, NestedArchivePolicy};
use crate::contract::{MediaType, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_presentation::{ArchiveEntry, ArchiveEntryStatus, BuiltOutput};
use crate::digest_workspace::Workspace;

const READ_CHUNK: usize = 16_384;
const MAX_PREFILL: u64 = 65_536;
const ZIP_MAGIC_LOCAL: &[u8] = b"PK\x03\x04";
const ZIP_MAGIC_EMPTY: &[u8] = b"PK\x05\x06";
const UNIX_TYPE_MASK: u32 = 0o170_000;
const UNIX_REGULAR: u32 = 0o100_000;
const UNIX_DIRECTORY: u32 = 0o040_000;

pub(super) struct Extraction {
    pub(super) outputs: Vec<BuiltOutput>,
    pub(super) entries: Vec<ArchiveEntry>,
    pub(super) partial: bool,
}

pub(super) fn extract(
    policy: &ArchivePolicy,
    limits: &DigestLimits,
    workspace: &Workspace,
    media: &MediaType,
) -> Result<Extraction, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.zip.extract", {
        extract_inner(policy, limits, workspace, media)
    })
}

fn extract_inner(
    policy: &ArchivePolicy,
    limits: &DigestLimits,
    workspace: &Workspace,
    media: &MediaType,
) -> Result<Extraction, DigestError> {
    let file = workspace.open_input()?;
    let metadata = file.metadata().map_err(DigestError::io)?;
    if metadata.len() > limits.max_input_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    let mut archive = ZipArchive::new(file).map_err(map_open_error)?;
    let mut extractor = Extractor {
        policy,
        limits,
        workspace,
        media,
        outputs: Vec::new(),
        entries: Vec::new(),
        partial: false,
        total_entries: 0,
        total_bytes: 0,
    };
    extractor.run(&mut archive, 0)?;
    Ok(extractor.finish())
}

struct Extractor<'a> {
    policy: &'a ArchivePolicy,
    limits: &'a DigestLimits,
    workspace: &'a Workspace,
    media: &'a MediaType,
    outputs: Vec<BuiltOutput>,
    entries: Vec<ArchiveEntry>,
    partial: bool,
    total_entries: u32,
    total_bytes: u64,
}

impl Extractor<'_> {
    fn finish(self) -> Extraction {
        Extraction {
            outputs: self.outputs,
            entries: self.entries,
            partial: self.partial,
        }
    }

    fn run<R: Read + Seek>(
        &mut self,
        archive: &mut ZipArchive<R>,
        depth: u8,
    ) -> Result<(), DigestError> {
        if archive.is_empty() || archive.has_duplicate_names() {
            return Err(DigestError::InputInvalid);
        }
        if archive.has_overlapping_entries().map_err(map_read_error)? {
            return Err(DigestError::InputInvalid);
        }
        let len = archive.len();
        let mut seen_names = BTreeSet::new();
        for index in 0..len {
            self.total_entries = self
                .total_entries
                .checked_add(1)
                .ok_or(DigestError::LimitExceeded)?;
            if self.total_entries > self.policy.max_entries {
                return Err(DigestError::LimitExceeded);
            }
            self.process_entry(archive, index, depth, &mut seen_names)?;
        }
        Ok(())
    }

    fn process_entry<R: Read + Seek>(
        &mut self,
        archive: &mut ZipArchive<R>,
        index: usize,
        depth: u8,
        seen_names: &mut BTreeSet<String>,
    ) -> Result<(), DigestError> {
        let metadata = archive.by_index_data(index).map_err(map_read_error)?;
        let name = metadata
            .name()
            .map_err(|_| DigestError::InputInvalid)?
            .into_owned();
        let is_dir = metadata.is_dir();
        let encrypted = metadata.encrypted();
        let declared_size = metadata.size();
        let compressed_size = metadata.compressed_size();
        let unix_mode = metadata.unix_mode();
        drop(metadata);
        validate_name(&name, self.policy.max_name_bytes)?;
        if !seen_names.insert(normalized_name(&name)) {
            return Err(DigestError::InputInvalid);
        }
        if let Some(mode) = unix_mode
            && !valid_unix_kind(mode)
        {
            return Err(DigestError::InputInvalid);
        }
        if is_dir {
            return Ok(());
        }
        if encrypted {
            return self.handle_encrypted(declared_size);
        }
        let total_limit = self.total_limit();
        let entry_limit = self.limits.max_output_bytes().min(total_limit);
        let ratio_limit = self.policy.max_compression_ratio;
        if declared_size > entry_limit
            || ratio_exceeded(declared_size, compressed_size, ratio_limit)
        {
            return Err(DigestError::LimitExceeded);
        }
        let next_total = self
            .total_bytes
            .checked_add(declared_size)
            .ok_or(DigestError::LimitExceeded)?;
        if next_total > total_limit {
            return Err(DigestError::LimitExceeded);
        }
        let Ok(mut entry) = archive.by_index(index) else {
            return self.reject_entry(declared_size);
        };
        let remaining = total_limit
            .checked_sub(self.total_bytes)
            .ok_or(DigestError::LimitExceeded)?;
        let cap = entry_limit.min(remaining);
        let prefill = usize::try_from(declared_size.min(cap).min(MAX_PREFILL)).unwrap_or(0);
        let mut bytes = Vec::with_capacity(prefill);
        let mut buffer = vec![0_u8; READ_CHUNK];
        loop {
            let used = match entry.read(&mut buffer) {
                Ok(0) => break,
                Ok(used) => used,
                Err(_) => return self.reject_entry(declared_size),
            };
            let used_u64 = u64::try_from(used).map_err(|_| DigestError::LimitExceeded)?;
            let accumulated = u64::try_from(bytes.len()).map_err(|_| DigestError::LimitExceeded)?;
            let next_len = accumulated
                .checked_add(used_u64)
                .ok_or(DigestError::LimitExceeded)?;
            if next_len > cap {
                return Err(DigestError::LimitExceeded);
            }
            let chunk = buffer.get(..used).ok_or(DigestError::LimitExceeded)?;
            bytes.extend_from_slice(chunk);
        }
        let actual = u64::try_from(bytes.len()).map_err(|_| DigestError::LimitExceeded)?;
        if actual != declared_size {
            return self.reject_entry(declared_size);
        }
        if ratio_exceeded(actual, compressed_size, ratio_limit) {
            return Err(DigestError::LimitExceeded);
        }
        self.total_bytes = self
            .total_bytes
            .checked_add(actual)
            .ok_or(DigestError::LimitExceeded)?;
        if self.total_bytes > total_limit {
            return Err(DigestError::LimitExceeded);
        }
        if looks_like_zip(&bytes) {
            return self.handle_nested(bytes, depth, declared_size);
        }
        self.emit_entry(bytes, depth, actual)
    }

    fn total_limit(&self) -> u64 {
        let worker_limit = self
            .limits
            .max_total_output_bytes()
            .min(self.limits.max_workspace_bytes());
        self.policy.max_total_bytes.min(worker_limit)
    }

    fn handle_encrypted(&mut self, declared_size: u64) -> Result<(), DigestError> {
        match self.policy.encrypted_entries {
            EncryptedEntriesPolicy::Reject => Err(DigestError::InputInvalid),
            EncryptedEntriesPolicy::SkipWithReport => {
                self.partial = true;
                self.record_entry(ArchiveEntryStatus::Skipped, declared_size, None, None)
            }
        }
    }

    fn reject_entry(&mut self, declared_size: u64) -> Result<(), DigestError> {
        self.partial = true;
        self.record_entry(ArchiveEntryStatus::Rejected, declared_size, None, None)
    }

    fn handle_nested(
        &mut self,
        bytes: Vec<u8>,
        depth: u8,
        declared_size: u64,
    ) -> Result<(), DigestError> {
        match self.policy.nested {
            NestedArchivePolicy::Reject => Err(DigestError::InputInvalid),
            NestedArchivePolicy::Allow { max_depth } => {
                let next_depth = depth.checked_add(1).ok_or(DigestError::LimitExceeded)?;
                if depth >= max_depth || next_depth > self.limits.max_depth() {
                    return Err(DigestError::LimitExceeded);
                }
                let cursor = Cursor::new(bytes);
                let Ok(mut nested) = ZipArchive::new(cursor) else {
                    return self.reject_entry(declared_size);
                };
                self.run(&mut nested, next_depth)
            }
        }
    }

    fn emit_entry(&mut self, bytes: Vec<u8>, depth: u8, size: u64) -> Result<(), DigestError> {
        let output_count =
            u32::try_from(self.outputs.len()).map_err(|_| DigestError::LimitExceeded)?;
        if output_count >= self.limits.max_outputs() {
            return Err(DigestError::LimitExceeded);
        }
        let ordinal = u32::try_from(self.entries.len()).map_err(|_| DigestError::LimitExceeded)?;
        let variant = if depth == 0 {
            format!("entry-{ordinal}")
        } else {
            format!("nested-{depth}-{ordinal}")
        };
        let file_name = format!("{variant}.bin");
        self.workspace.write_output(&file_name, &bytes)?;
        let digest = sha256_bytes(&bytes);
        self.outputs.push(BuiltOutput {
            variant: variant.clone().into(),
            extension: "bin".into(),
            file_name: file_name.into(),
            media_type: self.media.clone(),
        });
        self.entries.push(ArchiveEntry {
            index: ordinal,
            size,
            digest: Some(digest),
            status: ArchiveEntryStatus::Extracted,
            variant: Some(variant.into()),
        });
        Ok(())
    }

    fn record_entry(
        &mut self,
        status: ArchiveEntryStatus,
        size: u64,
        digest: Option<Sha256>,
        variant: Option<String>,
    ) -> Result<(), DigestError> {
        let ordinal = u32::try_from(self.entries.len()).map_err(|_| DigestError::LimitExceeded)?;
        self.entries.push(ArchiveEntry {
            index: ordinal,
            size,
            digest,
            status,
            variant: variant.map(Into::into),
        });
        Ok(())
    }
}

fn validate_name(name: &str, max_name_bytes: u32) -> Result<(), DigestError> {
    let len = u64::try_from(name.len()).map_err(|_| DigestError::LimitExceeded)?;
    if len > u64::from(max_name_bytes) {
        return Err(DigestError::LimitExceeded);
    }
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.chars().any(char::is_control)
    {
        return Err(DigestError::InputInvalid);
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty() {
        return Err(DigestError::InputInvalid);
    }
    let mut first_segment = true;
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(DigestError::InputInvalid);
        }
        if first_segment {
            let mut chars = segment.chars();
            let first = chars.next();
            let second = chars.next();
            if first.is_some_and(|value| value.is_ascii_alphabetic()) && second == Some(':') {
                return Err(DigestError::InputInvalid);
            }
            first_segment = false;
        }
    }
    Ok(())
}

fn normalized_name(name: &str) -> String {
    name.trim_end_matches('/').to_ascii_lowercase()
}

fn valid_unix_kind(mode: u32) -> bool {
    let kind = mode & UNIX_TYPE_MASK;
    matches!(kind, 0 | UNIX_REGULAR | UNIX_DIRECTORY)
}

fn ratio_exceeded(uncompressed: u64, compressed: u64, max_ratio: u32) -> bool {
    if uncompressed == 0 {
        return false;
    }
    if compressed == 0 {
        return true;
    }
    compressed
        .checked_mul(u64::from(max_ratio))
        .is_some_and(|limit| uncompressed > limit)
}

fn looks_like_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_MAGIC_LOCAL) || bytes.starts_with(ZIP_MAGIC_EMPTY)
}

fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    let digest: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(digest)
}

fn map_open_error(error: ZipError) -> DigestError {
    match error {
        ZipError::Io(source) => DigestError::io(source),
        ZipError::CompressionMethodNotSupported(_) | ZipError::UnsupportedArchive(_) => {
            DigestError::UnsupportedInput
        }
        _ => DigestError::InputInvalid,
    }
}

fn map_read_error(error: ZipError) -> DigestError {
    match error {
        ZipError::Io(source) => DigestError::io(source),
        _ => DigestError::InputInvalid,
    }
}
