#![allow(
    unreachable_pub,
    reason = "módulo de apoio interno do teste de integração"
)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::disallowed_macros,
    dead_code,
    reason = "suporte determinístico de testes com fixtures ZIP construídas localmente"
)]

use std::future::poll_fn;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::task::yield_now;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, System, ZipWriter};

use storage_auy::{ArchivePolicy, ArchiveRecipe, ArchiveSet};
use storage_auy::{
    BackendGet, BackendInfo, BackendKey, BackendList, BackendPut, Body, BodyStream, BoxFuture,
    ByteRange, Capabilities, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestOutcome, DigestRecipe, DigestWorker, Error, GetOptions, ListStream, MemoryBackend,
    Metadata, NetworkPolicy, ObjectPath, PresentationMetadata, PutOptions, SandboxConfig,
    SandboxConfigInput, Sha256, SourceRef, Storage, StorageBackend, StorageLimits,
    StorageLimitsInput, WritePrecondition,
};

pub const STORAGE_MAX: u64 = 4_194_304;

pub fn storage_limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: STORAGE_MAX,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    })
    .expect("limites de storage válidos")
}

pub fn limits_with(max_outputs: u32, max_output: u64, max_total_output: u64) -> DigestLimits {
    let workspace = max_total_output.max(max_output);
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: 2_097_152,
        max_output_bytes: max_output,
        max_total_output_bytes: max_total_output,
        max_outputs,
        max_workspace_bytes: workspace,
        max_depth: 4,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites de digestão válidos")
}

pub fn digest_limits() -> DigestLimits {
    limits_with(8, 1_048_576, 2_097_152)
}

pub fn sandbox(workspace_root: &Path) -> SandboxConfig {
    let wrapper = std::fs::read("/usr/bin/bwrap").expect("bwrap presente no host");
    let digest: [u8; 32] = Sha256Hasher::digest(&wrapper).into();
    SandboxConfig::new(SandboxConfigInput {
        wrapper: PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes(digest),
        workspace_root: workspace_root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox válido")
}

pub fn config(workspace_root: &Path) -> DigestConfig {
    config_with(workspace_root, digest_limits())
}

pub fn config_with(workspace_root: &Path, limits: DigestLimits) -> DigestConfig {
    DigestConfig::new(limits, sandbox(workspace_root), Vec::new()).expect("config válida")
}

pub fn build_worker(
    storage: &Storage,
    limits: DigestLimits,
    workspace_root: &Path,
) -> DigestWorker {
    DigestWorker::new(storage.clone(), config_with(workspace_root, limits)).expect("worker válido")
}

pub fn policy() -> ArchivePolicy {
    ArchivePolicy {
        max_entries: 32,
        max_total_bytes: 512 * 1024,
        max_compression_ratio: 1_000,
        max_name_bytes: 256,
        nested: ArchivePolicy::NESTED_REJECT,
        encrypted_entries: ArchivePolicy::ENCRYPTED_REJECT,
    }
}

pub fn recipe_with(policy: ArchivePolicy) -> ArchiveRecipe {
    ArchiveRecipe::new(policy).expect("policy válida")
}

pub fn recipe() -> ArchiveRecipe {
    recipe_with(policy())
}

pub async fn seed_source_at(storage: &Storage, raw_path: &str, bytes: &[u8]) -> SourceRef {
    let path = ObjectPath::parse(raw_path).expect("path válido");
    let info = storage
        .put(
            path,
            Body::from_bytes(Bytes::copy_from_slice(bytes)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::Unconditional,
                expected_size: Some(u64::try_from(bytes.len()).expect("tamanho")),
                expected_digest: None,
            },
        )
        .await
        .expect("origem gravada");
    SourceRef::new(info.path, info.etag, info.size, info.digest)
}

pub async fn drain(mut stream: BodyStream<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.extend_from_slice(&item.expect("chunk"));
    }
    out
}

pub struct Run {
    pub temp: tempfile::TempDir,
    pub storage: Storage,
    pub result: Result<DigestOutcome, DigestError>,
    pub workspace_root: PathBuf,
}

pub async fn execute_fixture_with(
    fixture: &[u8],
    archive_recipe: ArchiveRecipe,
    limits: DigestLimits,
) -> Run {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_root = temp.path().join("workspaces");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let worker = build_worker(&storage, limits, &workspace_root);
    let source = seed_source_at(&storage, "incoming/pacote-original.zip", fixture).await;
    let result = worker
        .execute(DigestJob::new(source, DigestRecipe::from(archive_recipe)))
        .await;
    Run {
        temp,
        storage,
        result,
        workspace_root,
    }
}

pub async fn execute_fixture(fixture: &[u8], archive_recipe: ArchiveRecipe) -> Run {
    execute_fixture_with(fixture, archive_recipe, digest_limits()).await
}

pub async fn read_output(storage: &Storage, outcome: &DigestOutcome, variant: &str) -> Vec<u8> {
    let output = outcome
        .outputs
        .iter()
        .find(|item| item.variant.as_ref() == variant)
        .expect("variante presente");
    let (_, stream) = storage
        .get(&output.path, GetOptions::full())
        .await
        .expect("get saída");
    drain(stream).await
}

pub fn archive_set(outcome: &DigestOutcome) -> &ArchiveSet {
    match &outcome.presentation {
        PresentationMetadata::Archive(set) => set,
        _ => panic!("apresentação deveria ser Archive"),
    }
}

pub fn entries(root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(root) else {
        return names;
    };
    for entry in read_dir.flatten() {
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names
}

pub async fn wait_for_workspace(root: &Path) {
    while entries(root).is_empty() {
        yield_now().await;
    }
}

#[derive(Clone, Copy)]
pub enum Compression {
    Stored,
    Deflated,
}

#[derive(Clone, Copy)]
pub struct EntrySpec<'a> {
    pub name: &'a str,
    pub data: &'a [u8],
    pub compression: Compression,
    pub unix_mode: Option<u32>,
    pub encrypted: bool,
}

impl<'a> EntrySpec<'a> {
    pub fn stored(name: &'a str, data: &'a [u8]) -> Self {
        Self {
            name,
            data,
            compression: Compression::Stored,
            unix_mode: None,
            encrypted: false,
        }
    }

    pub const fn deflated(mut self) -> Self {
        self.compression = Compression::Deflated;
        self
    }

    pub const fn with_unix_mode(mut self, mode: u32) -> Self {
        self.unix_mode = Some(mode);
        self
    }

    pub const fn encrypted(mut self) -> Self {
        self.encrypted = true;
        self
    }
}

pub fn zip_bytes(entries: &[EntrySpec<'_>]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for entry in entries {
        let mut options = SimpleFileOptions::default()
            .compression_method(match entry.compression {
                Compression::Stored => CompressionMethod::Stored,
                Compression::Deflated => CompressionMethod::Deflated,
            })
            .system(System::Unix);
        if let Some(mode) = entry.unix_mode {
            options = options.external_attributes(mode << 16);
        }
        if entry.encrypted {
            options = options.with_aes_encryption(AesMode::Aes256, "senha-fixture");
        }
        writer
            .start_file(entry.name, options)
            .expect("start_file da fixture");
        writer.write_all(entry.data).expect("conteúdo da fixture");
    }
    writer.finish().expect("finish da fixture").into_inner()
}

pub fn patch_duplicate_names(mut bytes: Vec<u8>) -> Vec<u8> {
    let from = b"dup-b.txt";
    let to = b"dup-a.txt";
    let mut cursor = 0_usize;
    while cursor < bytes.len() {
        let Some(relative) = bytes[cursor..].windows(from.len()).position(|w| w == from) else {
            break;
        };
        let start = cursor + relative;
        bytes[start..start + to.len()].copy_from_slice(to);
        cursor = start + to.len();
    }
    bytes
}

pub fn corrupt_entry_data(mut bytes: Vec<u8>, needle: &[u8]) -> Vec<u8> {
    let position = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("conteúdo da entrada presente");
    bytes[position] ^= 0x01;
    bytes
}

struct PendingStream;

impl Stream for PendingStream {
    type Item = Result<Bytes, Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

pub struct PendingGetBackend {
    inner: Arc<MemoryBackend>,
}

impl PendingGetBackend {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(MemoryBackend::new()),
        }
    }
}

impl StorageBackend for PendingGetBackend {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        StorageBackend::put(self.inner.as_ref(), key, body, opts)
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            let (info, stream) = StorageBackend::get(self.inner.as_ref(), key, range).await?;
            drop(stream);
            let pending: BodyStream<'_> = Box::pin(PendingStream);
            Ok((info, pending))
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        StorageBackend::head(self.inner.as_ref(), key)
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        StorageBackend::delete(self.inner.as_ref(), key)
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        StorageBackend::list(self.inner.as_ref(), query)
    }

    fn promote(
        &self,
        from: BackendKey,
        to: BackendKey,
        observed: storage_auy::Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        StorageBackend::promote(self.inner.as_ref(), from, to, observed)
    }
}
