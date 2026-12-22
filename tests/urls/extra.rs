use super::*;

#[tokio::test]
async fn verify_wrong_operation_and_expiry_boundary() {
    let (_, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, Arc::clone(&clock), Arc::clone(&codec));
    let upload = urls
        .upload_url(path("op.bin"), upload_options())
        .expect("upload url");
    let upload_token = token_of(upload.as_str());
    assert!(matches!(
        urls.verify_download(&upload_token),
        Err(Error::WrongOperation)
    ));
    clock.set(159);
    assert!(urls.verify_upload(&upload_token).is_ok());
    clock.set(160);
    assert!(matches!(
        urls.verify_upload(&upload_token),
        Err(Error::TokenExpired)
    ));

    let memory = memory_storage();
    let p = path("ready.bin");
    let opts = storage_auy::PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    let info = memory
        .put(p.clone(), Body::from_bytes(Bytes::from_static(b"x")), opts)
        .await
        .expect("put");
    memory.promote(&p, &info.etag).await.expect("promote");
    let urls = make_urls(memory, clock, codec);
    let download = urls.download_url(&p).await.expect("download");
    let download_token = token_of(download.as_str());
    assert!(matches!(
        urls.verify_upload(&download_token),
        Err(Error::WrongOperation)
    ));
    let claims = urls
        .verify_download(&download_token)
        .expect("verify download");
    assert_eq!(claims.path().as_str(), "ready.bin");
}

#[tokio::test]
async fn download_url_only_ready_and_absent_or_quarantine_is_not_found() {
    let memory = memory_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(memory.clone(), Arc::clone(&clock), Arc::clone(&codec));
    let p = path("q.bin");
    assert!(matches!(urls.download_url(&p).await, Err(Error::NotFound)));
    let opts = storage_auy::PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    let info = memory
        .put(p.clone(), Body::from_bytes(Bytes::from_static(b"x")), opts)
        .await
        .expect("put");
    assert!(matches!(urls.download_url(&p).await, Err(Error::NotFound)));
    memory.promote(&p, &info.etag).await.expect("promote");
    let url = urls.download_url(&p).await.expect("download");
    assert!(url.as_str().starts_with(BASE));
    let claims = urls
        .verify_download(&token_of(url.as_str()))
        .expect("verify");
    assert_eq!(claims.exp().seconds(), 220);
    assert!(matches!(
        urls.download_url(&path("absent.bin")).await,
        Err(Error::NotFound)
    ));
}

#[test]
fn verify_token_over_max_length_does_not_invoke_codec() {
    let (_, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, clock, Arc::clone(&codec));
    let over = "x".repeat(8193);
    assert!(matches!(
        urls.verify_upload(&over),
        Err(Error::TokenInvalid)
    ));
    assert!(matches!(
        urls.verify_download(&over),
        Err(Error::TokenInvalid)
    ));
    assert!(matches!(urls.verify_upload(""), Err(Error::TokenInvalid)));
    assert_eq!(codec.calls(), (0, 0));
}

#[test]
fn verify_tampered_token_is_token_invalid_and_errors_are_redacted() {
    let (_, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, clock, codec);
    let upload = urls
        .upload_url(path("secret/file.bin"), upload_options())
        .expect("upload");
    let token = token_of(upload.as_str());
    let tampered = format!("{token}x");
    let error = urls.verify_upload(&tampered).expect_err("tampered");
    assert!(matches!(error, Error::TokenInvalid));
    assert!(!format!("{error:?}").contains(&token));
    assert!(!error.to_string().contains("secret"));
    assert!(!format!("{error:?}").contains("secret"));
}

#[tokio::test]
async fn upload_and_download_urls_and_claims_debug_are_redacted() {
    let (_, storage) = no_io_storage();
    let clock = FakeClock::at(100);
    let codec = FakeCodec::new();
    let urls = make_urls(storage, Arc::clone(&clock), Arc::clone(&codec));
    let upload = urls
        .upload_url(path("secret/file.bin"), upload_options())
        .expect("upload");
    let upload_token = token_of(upload.as_str());
    assert_eq!(format!("{upload:?}"), "<redacted:upload-url>");
    assert_eq!(upload.to_string(), "<redacted:upload-url>");
    assert!(!format!("{upload:?}").contains(&upload_token));
    let claims = urls.verify_upload(&upload_token).expect("verify");
    let debug = format!("{claims:?}");
    assert!(!debug.contains("secret/file.bin"));
    assert!(!debug.contains("Alice"));
    assert!(debug.contains("<redacted>"));

    let memory = memory_storage();
    let urls = make_urls(memory.clone(), clock, Arc::clone(&codec));
    let p = path("secret/download.bin");
    let opts = storage_auy::PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    let info = memory
        .put(p.clone(), Body::from_bytes(Bytes::from_static(b"x")), opts)
        .await
        .expect("put");
    memory.promote(&p, &info.etag).await.expect("promote");
    let download = urls.download_url(&p).await.expect("download");
    let download_token = token_of(download.as_str());
    assert_eq!(format!("{download:?}"), "<redacted:download-url>");
    assert_eq!(download.to_string(), "<redacted:download-url>");
    assert!(!format!("{download:?}").contains(&download_token));
    let claims = urls.verify_download(&download_token).expect("verify");
    let debug = format!("{claims:?}");
    assert!(!debug.contains("secret/download.bin"));
    assert!(debug.contains("<redacted>"));
}
