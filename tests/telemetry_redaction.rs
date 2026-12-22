//! Nenhum valor sensível aparece em spans/eventos de URLs assinadas.
#![cfg(all(feature = "memory", feature = "links"))]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "teste determinístico captura eventos em memória com relógio fixo"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use storage_auy::{
    AeadTokenCodec, Keyring, MemoryBackend, Metadata, ObjectPath, PublicBaseUrl, SigningKey,
    Storage, StorageBackend, StorageLimits, StorageLimitsInput, StorageUrls, Ttl, UnixTime,
    UploadOptions, UploadPrecondition, UrlPolicy, UrlPolicyParts, WallClock,
};
use tracing::dispatcher::with_default;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Record};
use tracing::{Dispatch, Event, Id, Level, Metadata as EventMetadata, Subscriber};

const BASE: &str = "https://media.example/_storage/";
const SECRET_PATH: &str = "private/segredo.bin";
const SECRET_METADATA: &str = "valor-super-sensivel";

struct FakeClock;

impl WallClock for FakeClock {
    fn now_unix(&self) -> Result<UnixTime, storage_auy::Error> {
        Ok(UnixTime::from_unix_seconds(1_000))
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

#[derive(Default)]
struct Fields {
    rendered: String,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        write!(self.rendered, "{}={value:?};", field.name()).expect("write em String");
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        write!(self.rendered, "{}={value};", field.name()).expect("write em String");
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        write!(self.rendered, "{}={value};", field.name()).expect("write em String");
    }
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &EventMetadata<'_>) -> bool {
        *metadata.level() <= Level::DEBUG
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        drop(self.0.lock().map(|mut list| list.push(fields.rendered)));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 86_400,
    })
    .expect("limites válidos")
}

fn policy() -> UrlPolicy {
    UrlPolicy::new(UrlPolicyParts {
        upload_ttl: Ttl::try_new(300).expect("ttl"),
        download_ttl: Ttl::try_new(60).expect("ttl"),
        max_ttl: Ttl::try_new(86_400).expect("ttl"),
        public_base: PublicBaseUrl::parse(BASE).expect("base"),
    })
    .expect("política")
}

#[test]
fn spans_and_urls_do_not_leak_path_metadata_or_token() {
    let backend: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::new());
    let storage = Storage::new(backend, limits());
    let keyring = Keyring::new(1, SigningKey::from_bytes([7; 32])).expect("keyring");
    let codec = Arc::new(AeadTokenCodec::new(keyring).expect("codec"));
    let urls = StorageUrls::new(storage, Arc::new(FakeClock), codec, policy());
    let path = ObjectPath::parse(SECRET_PATH).expect("path");
    let mut map = BTreeMap::new();
    map.insert("author".to_owned(), SECRET_METADATA.to_owned());
    let opts = UploadOptions {
        media_type: None,
        metadata: Metadata::try_new(map).expect("metadata"),
        max_size: Some(256),
        precondition: UploadPrecondition::CreateOnly,
        expected_size: None,
        expected_digest: None,
    };
    let capture = Capture::default();
    let dispatch = Dispatch::new(capture.clone());
    let mut upload_token = String::new();
    with_default(&dispatch, || {
        let url = urls.upload_url(path, opts).expect("upload url");
        upload_token = url
            .as_str()
            .strip_prefix(BASE)
            .unwrap_or(url.as_str())
            .to_owned();
        let debug = format!("{url:?}");
        assert!(!debug.contains(&upload_token));
    });
    assert!(!upload_token.is_empty());
    let events = capture.0.lock().expect("capture lock").clone();
    assert!(!events.is_empty());
    let rendered = events.join("\n");
    assert!(!rendered.contains(SECRET_PATH));
    assert!(!rendered.contains("segredo"));
    assert!(!rendered.contains(SECRET_METADATA));
    assert!(!rendered.contains(&upload_token));
    assert!(rendered.contains("op=storage.urls.upload_url;"));
}
