use super::*;
use storage_auy::MediaType;

#[tokio::test]
async fn list_merges_areas_with_precedence_and_limits() {
    let storage = memory_storage();
    for name in ["a", "a/1", "a/2", "ab", "b"] {
        storage
            .put(
                path(name),
                Body::from_bytes(Bytes::from_static(b"x")),
                put_options(WritePrecondition::Unconditional),
            )
            .await
            .expect("put");
    }
    let listed = collect_list(storage.list(ListOptions {
        prefix: Some(path("a")),
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    let paths = listed
        .into_iter()
        .map(|item| item.expect("item").path.into_string())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a", "a/1", "a/2"]);

    let after = collect_list(storage.list(ListOptions {
        prefix: Some(path("a")),
        start_after: Some(path("a/1")),
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(after.len(), 1);
    assert_eq!(
        after
            .first()
            .and_then(|item| item.as_ref().ok())
            .map(|info| info.path.as_str()),
        Some("a/2")
    );

    let limited = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(2).expect("limit"),
    }))
    .await;
    assert_eq!(limited.len(), 2);
    assert!(
        limited
            .windows(2)
            .all(|pair| match (pair.first(), pair.get(1)) {
                (Some(Ok(a)), Some(Ok(b))) => a.path <= b.path,
                _ => false,
            })
    );

    let pending = collect_list(storage.quarantine(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(pending.len(), 5);
    assert!(pending.iter().all(|item| {
        item.as_ref()
            .is_ok_and(|info| info.state == ObjectState::Quarantined)
    }));
}

#[tokio::test]
async fn list_uses_quarantine_over_ready_for_same_path() {
    let storage = memory_storage();
    let p = path("same.bin");
    let first = storage
        .put(
            p.clone(),
            Body::from_bytes(Bytes::from_static(b"old")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("put");
    storage.promote(&p, &first.etag).await.expect("promote");
    storage
        .put(
            p,
            Body::from_bytes(Bytes::from_static(b"new")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
        .expect("new");
    let listed = collect_list(storage.list(ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(10).expect("limit"),
    }))
    .await;
    assert_eq!(listed.len(), 1);
    let info = listed
        .first()
        .and_then(|item| item.as_ref().ok())
        .expect("item");
    assert_eq!(info.state, ObjectState::Quarantined);
    assert_eq!(info.size, 3);
}

async fn concurrent_put(storage: Arc<Storage>, index: u32) -> Result<ObjectInfo, Error> {
    let name = format!("c/{index}");
    storage
        .put(
            path(&name),
            Body::from_bytes(Bytes::from_static(b"x")),
            put_options(WritePrecondition::Unconditional),
        )
        .await
}

#[tokio::test]
async fn concurrent_puts_and_conditional_create_are_atomic() {
    let storage = Arc::new(memory_storage());
    let mut handles = Vec::new();
    for index in 0..8_u32 {
        handles.push(tokio::spawn(concurrent_put(Arc::clone(&storage), index)));
    }
    for handle in handles {
        handle.await.expect("task join").expect("put");
    }
    let p = path("race.bin");
    let first = storage.put(
        p.clone(),
        Body::from_bytes(Bytes::from_static(b"a")),
        put_options(WritePrecondition::CreateOnly),
    );
    let second = storage.put(
        p,
        Body::from_bytes(Bytes::from_static(b"b")),
        put_options(WritePrecondition::CreateOnly),
    );
    let (a, b) = tokio::join!(first, second);
    assert!(matches!(
        (a.is_ok(), b.is_ok()),
        (true, false) | (false, true)
    ));
    assert!(matches!(
        (
            matches!(&a, Err(Error::PreconditionFailed)),
            matches!(&b, Err(Error::PreconditionFailed))
        ),
        (true, false) | (false, true)
    ));
}

#[tokio::test]
async fn errors_do_not_contain_path_or_metadata() {
    let storage = memory_storage();
    let p = path("secret-path.bin");
    let error = storage.head(&p).await.expect_err("ausente");
    assert!(!error.to_string().contains("secret-path"));
    let metadata = Metadata::try_new(
        std::iter::once(("secret".to_owned(), "top-secret-value".to_owned())).collect(),
    )
    .expect("metadata");
    let opts = PutOptions {
        metadata,
        max_size: Some(1),
        ..put_options(WritePrecondition::Unconditional)
    };
    let error = storage
        .put(p, Body::from_bytes(Bytes::from_static(b"too-big")), opts)
        .await
        .expect_err("too large");
    assert!(!format!("{error:?}").contains("top-secret"));
}

#[tokio::test]
async fn content_type_from_upload_is_not_response() {
    let storage = memory_storage();
    let p = path("hint.html");
    let mut opts = put_options(WritePrecondition::Unconditional);
    opts.media_type = Some(MediaType::try_new("text/html").expect("media type"));
    let info = storage
        .put(p, Body::from_bytes(Bytes::from_static(b"<p>ok</p>")), opts)
        .await
        .expect("put");
    assert_eq!(info.state, ObjectState::Quarantined);
    assert_eq!(
        info.media_type.as_ref().map(MediaType::as_str),
        Some("text/html")
    );
}
