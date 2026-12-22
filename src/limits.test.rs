#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes com limites explícitos determinísticos"
)]

use super::{
    ByteRange, GetOptions, ListLimit, MAX_LIST_LIMIT, MAX_TOKEN_BYTES, MAX_TTL_SECONDS,
    PublicBaseUrl, StorageLimits, StorageLimitsInput, Ttl, UrlPolicy, UrlPolicyParts,
};
use crate::error::Error;

fn limits_input() -> StorageLimitsInput {
    StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: MAX_LIST_LIMIT,
        max_token_bytes: MAX_TOKEN_BYTES,
        max_ttl_seconds: MAX_TTL_SECONDS,
    }
}

fn base() -> PublicBaseUrl {
    PublicBaseUrl::parse("https://media.example/_storage/").expect("base válida")
}

fn ttl(seconds: u64) -> Ttl {
    Ttl::try_new(seconds).expect("ttl válido")
}

#[test]
fn limits_reject_zero_and_inverted() {
    let limits = StorageLimits::new(limits_input()).expect("limites válidos");
    assert_eq!(limits.max_object_size(), 1024);
    let mut zero_size = limits_input();
    zero_size.max_object_size = 0;
    assert!(matches!(
        StorageLimits::new(zero_size),
        Err(Error::ConfigInvalid)
    ));
    let mut zero_path = limits_input();
    zero_path.max_path_bytes = 0;
    assert!(matches!(
        StorageLimits::new(zero_path),
        Err(Error::ConfigInvalid)
    ));
    let mut inverted = limits_input();
    inverted.max_list_limit = MAX_LIST_LIMIT.saturating_add(1);
    assert!(matches!(
        StorageLimits::new(inverted),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn list_limit_and_ttl_bounds() {
    assert_eq!(ListLimit::try_new(1).expect("1 válido").get(), 1);
    assert_eq!(
        ListLimit::try_new(MAX_LIST_LIMIT)
            .expect("máximo válido")
            .get(),
        MAX_LIST_LIMIT
    );
    assert!(matches!(ListLimit::try_new(0), Err(Error::ConfigInvalid)));
    assert!(matches!(
        ListLimit::try_new(MAX_LIST_LIMIT.saturating_add(1)),
        Err(Error::ConfigInvalid)
    ));
    assert_eq!(ttl(1).seconds(), 1);
    assert_eq!(ttl(MAX_TTL_SECONDS).seconds(), MAX_TTL_SECONDS);
    assert!(matches!(Ttl::try_new(0), Err(Error::ConfigInvalid)));
    assert!(matches!(
        Ttl::try_new(MAX_TTL_SECONDS.saturating_add(1)),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn public_base_requires_https_and_no_userinfo_query_fragment() {
    assert_eq!(base().as_str(), "https://media.example/_storage/");
    assert_eq!(
        PublicBaseUrl::parse("https://media.example")
            .expect("base sem path")
            .as_str(),
        "https://media.example/"
    );
    for bad in [
        "http://media.example/",
        "https://user@media.example/",
        "https://media.example/?x=1",
        "https://media.example/#frag",
        "https://media.example/a b",
        "https:///",
        "https://media.example/../x",
    ] {
        assert!(matches!(
            PublicBaseUrl::parse(bad),
            Err(Error::ConfigInvalid)
        ));
    }
}

#[test]
fn url_policy_rejects_ttl_above_max() {
    let policy = UrlPolicy::new(UrlPolicyParts {
        upload_ttl: ttl(60),
        download_ttl: ttl(120),
        max_ttl: ttl(300),
        public_base: base(),
    })
    .expect("política válida");
    assert_eq!(policy.upload_ttl().seconds(), 60);
    assert_eq!(policy.max_ttl().seconds(), 300);
    assert!(matches!(
        UrlPolicy::new(UrlPolicyParts {
            upload_ttl: ttl(301),
            download_ttl: ttl(120),
            max_ttl: ttl(300),
            public_base: base(),
        }),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        UrlPolicy::new(UrlPolicyParts {
            upload_ttl: ttl(60),
            download_ttl: ttl(301),
            max_ttl: ttl(300),
            public_base: base(),
        }),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn byte_range_rejects_empty_and_overflow() {
    let range = ByteRange::new(10, 5).expect("faixa válida");
    assert_eq!(range.start(), 10);
    assert_eq!(range.len(), 5);
    assert_eq!(range.end(), 15);
    assert!(!range.is_empty());
    assert!(matches!(ByteRange::new(0, 0), Err(Error::InvalidRange)));
    assert!(matches!(
        ByteRange::new(u64::MAX, 1),
        Err(Error::InvalidRange)
    ));
    assert_eq!(GetOptions::full().range, None);
}
