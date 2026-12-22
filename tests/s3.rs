//! Testes de contrato do backend S3/RustFS (etapa 4), sem rede nos testes padrão.
#![cfg(feature = "s3")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes de S3 com configuração explícita e valores determinísticos"
)]

use std::future::poll_fn;
use std::time::Duration;

use bytes::Bytes;
use storage_auy::{
    AbsencePrecondition, BackendArea, BackendKey, BackendList, BackendPut, Body, Error, Etag,
    ListLimit, Metadata, ObjectInfo, ObjectPath, S3Backend, S3Config, S3Credentials, S3TlsMode,
    StorageBackend,
};

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path")
}

fn credentials() -> S3Credentials {
    S3Credentials::try_new("access".to_owned(), "secret".to_owned(), None).expect("credentials")
}

fn config(endpoint: &str, tls_mode: S3TlsMode) -> S3Config {
    S3Config {
        endpoint: endpoint.to_owned(),
        region: "us-east-1".to_owned(),
        bucket: "storage-test".to_owned(),
        quarantine_prefix: "quarantine/".to_owned(),
        ready_prefix: "ready/".to_owned(),
        path_style: true,
        credentials: credentials(),
        timeout: Duration::from_secs(5),
        tls_mode,
    }
}

fn backend() -> S3Backend {
    S3Backend::connect(config("https://s3.example.test", S3TlsMode::Https)).expect("connect")
}

fn put_opts(expected_size: Option<u64>) -> BackendPut {
    BackendPut {
        media_type: None,
        metadata: Metadata::empty(),
        if_match: None,
        absence: AbsencePrecondition::None,
        expected_size,
        expected_digest: None,
    }
}

#[test]
fn s3_endpoint_requires_https_or_explicit_loopback() {
    assert!(S3Backend::connect(config("https://s3.example.test", S3TlsMode::Https)).is_ok());
    assert!(
        S3Backend::connect(config("http://127.0.0.1:9000", S3TlsMode::LoopbackHttpOnly)).is_ok()
    );
    assert!(
        S3Backend::connect(config("http://localhost:9000", S3TlsMode::LoopbackHttpOnly)).is_ok()
    );
    assert_eq!(
        S3Backend::connect(config("http://127.0.0.1:9000", S3TlsMode::Https))
            .err()
            .map(|e| e.code()),
        Some("storage.config_invalid")
    );
    assert_eq!(
        S3Backend::connect(config(
            "http://s3.example.test",
            S3TlsMode::LoopbackHttpOnly
        ))
        .err()
        .map(|e| e.code()),
        Some("storage.config_invalid")
    );
    assert_eq!(
        S3Backend::connect(config("https://user@example.test", S3TlsMode::Https))
            .err()
            .map(|e| e.code()),
        Some("storage.config_invalid")
    );
    assert_eq!(
        S3Backend::connect(config("ftp://example.test", S3TlsMode::Https))
            .err()
            .map(|e| e.code()),
        Some("storage.config_invalid")
    );
}

#[test]
fn s3_config_rejects_invalid_fields_without_env() {
    let mut bad_bucket = config("https://s3.example.test", S3TlsMode::Https);
    bad_bucket.bucket = "Bad_Bucket".to_owned();
    assert!(S3Backend::connect(bad_bucket).is_err());

    let mut bad_region = config("https://s3.example.test", S3TlsMode::Https);
    bad_region.region = String::new();
    assert!(S3Backend::connect(bad_region).is_err());

    let mut bad_prefix = config("https://s3.example.test", S3TlsMode::Https);
    bad_prefix.quarantine_prefix = "quarantine".to_owned();
    assert!(S3Backend::connect(bad_prefix).is_err());

    let mut bad_timeout = config("https://s3.example.test", S3TlsMode::Https);
    bad_timeout.timeout = Duration::ZERO;
    assert!(S3Backend::connect(bad_timeout).is_err());

    assert!(S3Credentials::try_new(String::new(), "secret".to_owned(), None).is_err());
    assert!(S3Credentials::try_new("access".to_owned(), "secret\n".to_owned(), None).is_err());
}

#[test]
fn s3_capabilities_are_honest() {
    let caps = backend().capabilities();
    assert!(caps.range);
    assert!(!caps.digest);
    assert!(!caps.conditional_write);
}

#[test]
fn s3_debug_redacts_endpoint_and_credentials() {
    let config = config("https://s3.example.test:9443", S3TlsMode::Https);
    let debug = format!("{config:?}");
    assert!(!debug.contains("s3.example.test"));
    assert!(!debug.contains("9443"));
    assert!(!debug.contains("access"));
    assert!(!debug.contains("secret"));
    let creds_debug = format!("{:?}", config.credentials);
    assert!(!creds_debug.contains("access"));
    assert!(!creds_debug.contains("secret"));
}

#[tokio::test]
async fn s3_put_requires_expected_size_and_refuses_conditional_without_network() {
    let backend = backend();
    let key = BackendKey::new(BackendArea::Quarantine, path("a.bin"));
    let no_size = backend
        .put(
            key.clone(),
            Body::from_bytes(Bytes::from_static(b"abc")),
            put_opts(None),
        )
        .await;
    assert!(matches!(no_size, Err(Error::UnsupportedCapability)));
    let conditional = backend
        .put(
            key,
            Body::from_bytes(Bytes::from_static(b"abc")),
            BackendPut {
                absence: AbsencePrecondition::BothAreas,
                ..put_opts(Some(3))
            },
        )
        .await;
    assert!(matches!(conditional, Err(Error::UnsupportedCapability)));
}

#[tokio::test]
async fn s3_promote_is_unsupported_without_source_condition() {
    let backend = backend();
    let from = BackendKey::new(BackendArea::Quarantine, path("a.bin"));
    let to = BackendKey::new(BackendArea::Ready, path("a.bin"));
    let observed = Etag::try_new("etag".into()).expect("etag");
    let result = backend.promote(from, to, observed).await;
    assert!(matches!(result, Err(Error::UnsupportedCapability)));
}

async fn collect_list(mut stream: storage_auy::ListStream<'_>) -> Vec<Result<ObjectInfo, Error>> {
    let mut out = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        out.push(item);
    }
    out
}

#[tokio::test]
#[ignore = "requer serviço RustFS/S3 explícito; lê STORAGE_S3_TEST_* só no teste"]
#[allow(
    clippy::disallowed_methods,
    reason = "teste de integração ignorado lê configuração explícita do ambiente somente no teste"
)]
async fn s3_roundtrip_against_explicit_rustfs() {
    let endpoint = std::env::var("STORAGE_S3_TEST_ENDPOINT").expect("STORAGE_S3_TEST_ENDPOINT");
    let region = std::env::var("STORAGE_S3_TEST_REGION").expect("STORAGE_S3_TEST_REGION");
    let bucket = std::env::var("STORAGE_S3_TEST_BUCKET").expect("STORAGE_S3_TEST_BUCKET");
    let access = std::env::var("STORAGE_S3_TEST_ACCESS_KEY").expect("STORAGE_S3_TEST_ACCESS_KEY");
    let secret = std::env::var("STORAGE_S3_TEST_SECRET_KEY").expect("STORAGE_S3_TEST_SECRET_KEY");
    let tls_mode = if endpoint.starts_with("http://") {
        S3TlsMode::LoopbackHttpOnly
    } else {
        S3TlsMode::Https
    };
    let config = S3Config {
        endpoint,
        region,
        bucket,
        quarantine_prefix: "quarantine/".to_owned(),
        ready_prefix: "ready/".to_owned(),
        path_style: true,
        credentials: S3Credentials::try_new(access, secret, None).expect("credentials"),
        timeout: Duration::from_secs(10),
        tls_mode,
    };
    let backend = S3Backend::connect(config).expect("connect");
    let key = BackendKey::new(BackendArea::Quarantine, path("a.bin"));
    let info = backend
        .put(
            key.clone(),
            Body::from_bytes(Bytes::from_static(b"abc")),
            put_opts(Some(3)),
        )
        .await
        .expect("put");
    assert_eq!(info.size, 3);
    let head = backend.head(key.clone()).await.expect("head");
    assert_eq!(head.size, 3);
    let (get_info, mut stream) = backend.get(key.clone(), None).await.expect("get");
    assert_eq!(get_info.size, 3);
    let mut bytes = Vec::new();
    while let Some(chunk) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        bytes.extend_from_slice(&chunk.expect("chunk"));
    }
    assert_eq!(bytes, b"abc");
    let listed = collect_list(backend.list(BackendList {
        area: BackendArea::Quarantine,
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert!(
        listed
            .iter()
            .any(|item| item.as_ref().is_ok_and(|info| info.path == path("a.bin")))
    );
    backend.delete(key).await.expect("delete");
}
