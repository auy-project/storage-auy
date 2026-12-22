use super::*;
use std::collections::BTreeMap;

#[tokio::test]
async fn service_limits_enforced_on_path_metadata_and_list() {
    let storage = Storage::new(
        Arc::new(MemoryBackend::new()),
        StorageLimits::new(StorageLimitsInput {
            max_object_size: 1024,
            max_path_bytes: 12,
            max_metadata_entries: 2,
            max_metadata_key_bytes: 4,
            max_metadata_value_bytes: 8,
            max_metadata_total_bytes: 10,
            max_list_limit: 2,
            max_token_bytes: 8192,
            max_ttl_seconds: 31_536_000,
        })
        .expect("limites válidos"),
    );
    let long_path = path("abcdefghijkl/m");
    assert!(matches!(
        storage.head(&long_path).await,
        Err(Error::TooLarge)
    ));
    assert!(matches!(
        storage.delete(&long_path).await,
        Err(Error::TooLarge)
    ));
    let body = || Body::from_bytes(Bytes::from_static(b"x"));
    let put_with_meta = |entries: &[(&str, &str)]| {
        let map = entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>();
        PutOptions {
            metadata: Metadata::try_new(map).expect("metadata do contrato válida"),
            ..put_options(WritePrecondition::Unconditional)
        }
    };
    assert!(matches!(
        storage.put(long_path, body(), put_with_meta(&[])).await,
        Err(Error::TooLarge)
    ));
    let short = path("ok.bin");
    for entries in [
        &[("a", "1"), ("b", "2"), ("c", "3")][..],
        &[("abcde", "1")][..],
        &[("a", "123456789")][..],
        &[("abcd", "1234"), ("efgh", "5678")][..],
    ] {
        assert!(
            matches!(
                storage
                    .put(short.clone(), body(), put_with_meta(entries))
                    .await,
                Err(Error::TooLarge)
            ),
            "metadata acima do teto do serviço deve falhar: {entries:?}"
        );
    }
    let too_many = ListOptions {
        prefix: None,
        start_after: None,
        limit: ListLimit::try_new(3).expect("limite de contrato"),
    };
    assert!(matches!(
        collect_list(storage.list(too_many.clone()))
            .await
            .as_slice(),
        [Err(Error::TooLarge)]
    ));
    assert!(matches!(
        collect_list(storage.quarantine(too_many)).await.as_slice(),
        [Err(Error::TooLarge)]
    ));
    let long_start = ListOptions {
        prefix: None,
        start_after: Some(path("abcdefghijklm")),
        limit: ListLimit::try_new(1).expect("limite de contrato"),
    };
    assert!(matches!(
        collect_list(storage.list(long_start)).await.as_slice(),
        [Err(Error::TooLarge)]
    ));
    let long_prefix = ListOptions {
        prefix: Some(path("abcdefghijklm")),
        start_after: None,
        limit: ListLimit::try_new(1).expect("limite de contrato"),
    };
    assert!(matches!(
        collect_list(storage.list(long_prefix)).await.as_slice(),
        [Err(Error::TooLarge)]
    ));
}
