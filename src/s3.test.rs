#![allow(
    clippy::expect_used,
    reason = "teste unitário determinístico do validador de ETag S3"
)]

use super::etag_from_s3;
use crate::contract::Error;

#[test]
fn etag_from_s3_rejects_missing_and_invalid_values() {
    assert!(matches!(etag_from_s3(None), Err(Error::IntegrityMismatch)));
    assert!(matches!(
        etag_from_s3(Some("")),
        Err(Error::IntegrityMismatch)
    ));
    assert!(matches!(
        etag_from_s3(Some("bad\nvalue")),
        Err(Error::IntegrityMismatch)
    ));
    let long = "a".repeat(257);
    assert!(matches!(
        etag_from_s3(Some(&long)),
        Err(Error::IntegrityMismatch)
    ));
}

#[test]
fn etag_from_s3_accepts_opaque_valid_value() {
    let etag = etag_from_s3(Some("\"opaque-etag\"")).expect("etag S3 válido");
    assert_eq!(etag.as_str(), "\"opaque-etag\"");
}
