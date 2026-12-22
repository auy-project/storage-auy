//! Testes de URLs assinadas, claims e redação (etapa 3).
#![cfg(feature = "memory")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "testes determinísticos com fake codec/clock e backend em memória"
)]

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;
use storage_auy::{
    BackendGet, BackendInfo, BackendKey, BackendList, BackendPut, Body, BoxFuture, ByteRange,
    Capabilities, Error, Etag, ListStream, MediaType, MemoryBackend, Metadata, ObjectInfo,
    ObjectPath, PublicBaseUrl, Sha256, Storage, StorageBackend, StorageLimits, StorageLimitsInput,
    StorageUrls, TokenClaims, TokenCodec, Ttl, UnixTime, UploadOptions, UploadPrecondition,
    UrlPolicy, UrlPolicyParts, WallClock, WritePrecondition,
};

const BASE: &str = "https://media.example/_storage/";

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path válido")
}

fn limits_with(max_token_bytes: usize) -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes,
        max_ttl_seconds: 31_536_000,
    })
    .expect("limites válidos")
}

fn limits() -> StorageLimits {
    limits_with(8192)
}

fn metadata(entries: &[(&str, &str)]) -> Metadata {
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert((*key).to_owned(), (*value).to_owned());
    }
    Metadata::try_new(map).expect("metadata válida")
}

fn policy() -> UrlPolicy {
    let upload_ttl = Ttl::try_new(60).expect("ttl");
    let download_ttl = Ttl::try_new(120).expect("ttl");
    let max_ttl = Ttl::try_new(300).expect("ttl");
    let public_base = PublicBaseUrl::parse(BASE).expect("base");
    UrlPolicy::new(UrlPolicyParts {
        upload_ttl,
        download_ttl,
        max_ttl,
        public_base,
    })
    .expect("política")
}

fn upload_options() -> UploadOptions {
    UploadOptions {
        media_type: Some(MediaType::try_new("image/png").expect("media")),
        metadata: metadata(&[("author", "Alice")]),
        max_size: Some(256),
        precondition: UploadPrecondition::CreateOnly,
        expected_size: Some(10),
        expected_digest: Some(Sha256::from_bytes([1; 32])),
    }
}

fn token_of(url: &str) -> String {
    url.strip_prefix(BASE).expect("base").to_owned()
}

struct FakeClock {
    now: Mutex<UnixTime>,
    fail: AtomicBool,
}

impl FakeClock {
    fn at(seconds: u64) -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new(UnixTime::from_unix_seconds(seconds)),
            fail: AtomicBool::new(false),
        })
    }

    fn set(&self, seconds: u64) {
        *self.now.lock().expect("clock lock") = UnixTime::from_unix_seconds(seconds);
    }

    fn fail(&self) {
        self.fail.store(true, Ordering::SeqCst);
    }
}

impl WallClock for FakeClock {
    fn now_unix(&self) -> Result<UnixTime, Error> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(Error::io(std::io::Error::other("clock unavailable")));
        }
        Ok(*self.now.lock().expect("clock lock"))
    }
}

struct FakeState {
    next: usize,
    tokens: BTreeMap<String, TokenClaims>,
    seal_calls: usize,
    open_calls: usize,
}

struct FakeCodec {
    state: Mutex<FakeState>,
    long_token: Option<usize>,
}

impl FakeCodec {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState {
                next: 0,
                tokens: BTreeMap::new(),
                seal_calls: 0,
                open_calls: 0,
            }),
            long_token: None,
        })
    }

    fn long_token(len: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState {
                next: 0,
                tokens: BTreeMap::new(),
                seal_calls: 0,
                open_calls: 0,
            }),
            long_token: Some(len),
        })
    }

    fn calls(&self) -> (usize, usize) {
        let state = self.state.lock().expect("fake lock");
        (state.seal_calls, state.open_calls)
    }
}

impl TokenCodec for FakeCodec {
    fn seal(&self, claims: &TokenClaims) -> Result<String, Error> {
        let mut state = self.state.lock().expect("fake lock");
        state.seal_calls = state.seal_calls.saturating_add(1);
        if let Some(len) = self.long_token {
            drop(state);
            return Ok("x".repeat(len));
        }
        state.next = state.next.saturating_add(1);
        let token = format!("tok{}", state.next);
        state.tokens.insert(token.clone(), claims.clone());
        drop(state);
        Ok(token)
    }

    fn open(&self, token: &str) -> Result<TokenClaims, Error> {
        let mut state = self.state.lock().expect("fake lock");
        state.open_calls = state.open_calls.saturating_add(1);
        let result = state.tokens.get(token).cloned().ok_or(Error::TokenInvalid);
        drop(state);
        result
    }
}

struct NoIoBackend {
    calls: AtomicUsize,
}

impl NoIoBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn hit(&self) -> Error {
        let _ignored = self.calls.fetch_add(1, Ordering::SeqCst);
        Error::Timeout
    }
}

struct FailList;

impl Stream for FailList {
    type Item = Result<ObjectInfo, Error>;
    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(Some(Err(Error::Timeout)))
    }
}

impl StorageBackend for NoIoBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            range: true,
            digest: true,
            conditional_write: true,
        }
    }

    fn put<'a>(
        &'a self,
        _key: BackendKey,
        _body: Body<'a>,
        _opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async move { Err(self.hit()) })
    }

    fn get(&self, _key: BackendKey, _range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move { Err(self.hit()) })
    }

    fn head(&self, _key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move { Err(self.hit()) })
    }

    fn delete(&self, _key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move { Err(self.hit()) })
    }

    fn list(&self, _query: BackendList) -> ListStream<'_> {
        let _ignored = self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(FailList)
    }

    fn promote(
        &self,
        _from: BackendKey,
        _to: BackendKey,
        _observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move { Err(self.hit()) })
    }
}

fn no_io_storage() -> (Arc<NoIoBackend>, Storage) {
    let backend = NoIoBackend::new();
    let backend_trait: Arc<dyn StorageBackend> = backend.clone();
    let storage = Storage::new(backend_trait, limits());
    (backend, storage)
}

fn memory_storage() -> Storage {
    Storage::new(Arc::new(MemoryBackend::new()), limits())
}

fn make_urls<C, K>(storage: Storage, clock: Arc<C>, codec: Arc<K>) -> StorageUrls
where
    C: WallClock + 'static,
    K: TokenCodec + 'static,
{
    let clock: Arc<dyn WallClock> = clock;
    let codec: Arc<dyn TokenCodec> = codec;
    StorageUrls::new(storage, clock, codec, policy())
}

#[test]
fn upload_url_claims_roundtrip_all_fields_and_no_storage_call() {
    let (backend, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, Arc::clone(&clock), Arc::clone(&codec));
    let url = urls
        .upload_url(path("secret/dir/file.bin"), upload_options())
        .expect("upload url");
    assert!(url.as_str().starts_with(BASE));
    assert_eq!(backend.calls(), 0);
    let token = token_of(url.as_str());
    assert!(!token.contains("secret"));
    let claims = urls.verify_upload(&token).expect("verify");
    assert_eq!(claims.path().as_str(), "secret/dir/file.bin");
    assert_eq!(claims.exp().seconds(), 160);
    assert_eq!(claims.max_size(), 256);
    assert_eq!(
        claims.media_type().map(MediaType::as_str),
        Some("image/png")
    );
    assert_eq!(
        claims.metadata().and_then(|m| m.get("author")),
        Some("Alice")
    );
    assert_eq!(claims.precondition(), UploadPrecondition::CreateOnly);
    assert_eq!(claims.write_precondition(), WritePrecondition::CreateOnly);
    assert_eq!(claims.expected_size(), Some(10));
    assert_eq!(claims.expected_digest(), Some(&Sha256::from_bytes([1; 32])));
    assert_eq!(backend.calls(), 0);
    assert_eq!(codec.calls(), (1, 1));
}

#[test]
fn upload_url_unconditional_and_max_size_clamping() {
    let (_, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, clock, Arc::clone(&codec));
    let mut opts = upload_options();
    opts.precondition = UploadPrecondition::Unconditional;
    opts.max_size = None;
    opts.expected_size = None;
    let url = urls.upload_url(path("a.bin"), opts).expect("url");
    let claims = urls.verify_upload(&token_of(url.as_str())).expect("verify");
    assert_eq!(claims.precondition(), UploadPrecondition::Unconditional);
    assert_eq!(
        claims.write_precondition(),
        WritePrecondition::Unconditional
    );
    assert_eq!(claims.max_size(), 1024);

    let mut over = upload_options();
    over.max_size = Some(4096);
    over.expected_size = None;
    let url = urls.upload_url(path("b.bin"), over).expect("url");
    let claims = urls.verify_upload(&token_of(url.as_str())).expect("verify");
    assert_eq!(claims.max_size(), 1024);

    let mut expected_too_large = upload_options();
    expected_too_large.max_size = Some(100);
    expected_too_large.expected_size = Some(101);
    assert!(matches!(
        urls.upload_url(path("c.bin"), expected_too_large),
        Err(Error::TooLarge)
    ));
    let mut zero = upload_options();
    zero.max_size = Some(0);
    assert!(matches!(
        urls.upload_url(path("d.bin"), zero),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn upload_url_rejects_metadata_over_limit_and_token_over_limit() {
    let strict_limits = StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 1,
        max_metadata_key_bytes: 16,
        max_metadata_value_bytes: 16,
        max_metadata_total_bytes: 32,
        max_list_limit: 1000,
        max_token_bytes: 8,
        max_ttl_seconds: 300,
    })
    .expect("limits");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), strict_limits);
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage.clone(), Arc::clone(&clock), Arc::clone(&codec));
    let mut opts = upload_options();
    opts.metadata = metadata(&[("a", "1"), ("b", "2")]);
    assert!(matches!(
        urls.upload_url(path("m.bin"), opts),
        Err(Error::ConfigInvalid)
    ));

    let long_codec = FakeCodec::long_token(9);
    let urls_long = make_urls(storage, clock, Arc::clone(&long_codec));
    assert!(matches!(
        urls_long.upload_url(path("long.bin"), upload_options()),
        Err(Error::TooLarge)
    ));
}

#[test]
fn upload_url_exp_overflow_and_wall_clock_error() {
    let (_, storage) = no_io_storage();
    let codec = FakeCodec::new();
    let near_max = FakeClock::at(u64::MAX.saturating_sub(10));
    let urls = make_urls(storage.clone(), near_max, Arc::clone(&codec));
    assert!(matches!(
        urls.upload_url(path("overflow.bin"), upload_options()),
        Err(Error::ConfigInvalid)
    ));
    assert_eq!(codec.calls(), (0, 0));

    let failing = FakeClock::at(100);
    failing.fail();
    let urls = make_urls(storage, failing, codec);
    assert!(matches!(
        urls.upload_url(path("clock.bin"), upload_options()),
        Err(Error::Io { .. })
    ));
}

#[path = "urls/extra.rs"]
mod extra;
