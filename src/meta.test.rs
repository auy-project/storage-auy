#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes com fixtures determinísticos"
)]

use std::collections::BTreeMap;

use super::{
    Etag, MAX_METADATA_ENTRIES, MAX_METADATA_KEY_BYTES, MAX_METADATA_TOTAL_BYTES,
    MAX_METADATA_VALUE_BYTES, MediaType, Metadata, Sha256, UnixTime,
};
use crate::error::Error;

fn map_of(key: &str, value: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert(key.to_owned(), value.to_owned());
    map
}

#[test]
fn digest_hex_roundtrip_and_validation() {
    let digest = Sha256::from_bytes([0xab; 32]);
    assert_eq!(digest.to_hex(), "ab".repeat(32));
    let parsed = Sha256::parse_hex(&digest.to_hex()).expect("hex válido");
    assert_eq!(parsed, digest);
    assert!(matches!(Sha256::parse_hex("zz"), Err(Error::ConfigInvalid)));
    assert!(matches!(
        Sha256::parse_hex(&"A".repeat(64)),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn etag_rejects_empty_control_and_long() {
    assert!(Etag::try_new(Box::from("sha256:abc")).is_ok());
    assert!(matches!(
        Etag::try_new(Box::from("")),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Etag::try_new(Box::from("a\nb")),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Etag::try_new("x".repeat(257).into_boxed_str()),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn media_type_rejects_non_syntactic() {
    for good in ["text/plain", "image/avif", "application/vnd.example+json"] {
        assert!(MediaType::try_new(good).is_ok());
    }
    for bad in [
        "",
        "text",
        "text/plain; charset=utf-8",
        "text /plain",
        "/plain",
        "text/",
        "text/plain/extra",
        "téxt/plain",
    ] {
        assert!(matches!(MediaType::try_new(bad), Err(Error::ConfigInvalid)));
    }
}

#[test]
fn metadata_rejects_control_and_overflow() {
    let metadata = Metadata::try_new(map_of("author", "Alice")).expect("metadata válida");
    assert_eq!(metadata.get("author"), Some("Alice"));
    assert!(Metadata::empty().is_empty());
    assert!(Metadata::try_new(map_of("Author", "x")).is_ok());
    assert!(matches!(
        Metadata::try_new(map_of("1author", "x")),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Metadata::try_new(map_of("bad key", "x")),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Metadata::try_new(map_of("autor", "bad\u{0}value")),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Metadata::try_new(map_of(
            "author",
            &"v".repeat(MAX_METADATA_VALUE_BYTES.saturating_add(1))
        )),
        Err(Error::ConfigInvalid)
    ));
    assert!(matches!(
        Metadata::try_new(map_of(
            &"k".repeat(MAX_METADATA_KEY_BYTES.saturating_add(1)),
            "v"
        )),
        Err(Error::ConfigInvalid)
    ));
    let mut many = BTreeMap::new();
    for index in 0..=MAX_METADATA_ENTRIES {
        many.insert(format!("key{index}"), "v".to_owned());
    }
    assert!(matches!(Metadata::try_new(many), Err(Error::ConfigInvalid)));
}

#[test]
fn metadata_total_over_budget_is_rejected() {
    let mut map = BTreeMap::new();
    let value = "v".repeat(MAX_METADATA_VALUE_BYTES);
    let count = MAX_METADATA_TOTAL_BYTES / MAX_METADATA_VALUE_BYTES + 1;
    for index in 0..count {
        map.insert(format!("key{index}"), value.clone());
    }
    assert!(matches!(Metadata::try_new(map), Err(Error::ConfigInvalid)));
}

#[test]
fn unix_time_add_is_checked() {
    assert_eq!(UnixTime::from_unix_seconds(10).seconds(), 10);
    assert_eq!(
        UnixTime::from_unix_seconds(10)
            .checked_add(5)
            .map(UnixTime::seconds),
        Some(15)
    );
    assert!(
        UnixTime::from_unix_seconds(u64::MAX)
            .checked_add(1)
            .is_none()
    );
}
