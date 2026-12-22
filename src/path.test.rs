#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "testes com entradas canônicas determinísticas"
)]

use super::{MAX_PATH_BYTES, MAX_PATH_SEGMENTS, ObjectPath};
use crate::error::Error;

#[test]
fn path_parse_accepts_canonical() {
    for raw in ["a", "a/b/c.png", "A-Z_0.9/file", "one/two"] {
        let path = ObjectPath::parse(raw).expect("caminho canônico deve validar");
        assert_eq!(path.as_str(), raw);
        assert_eq!(path.to_string(), raw);
    }
}

#[test]
fn path_parse_rejects_traversal() {
    let bad = [
        "../x", "/abs", "a//b", "a\0b", "a/%2e", ".", "..", "a/./b", "a/../b", "", "a/", "a\\b",
        "a b", "a?b", "a#b", "a%20b", "á",
    ];
    for raw in bad {
        let error = ObjectPath::parse(raw).expect_err("entrada não canônica deve falhar");
        assert!(matches!(error, Error::InvalidPath));
    }
}

#[test]
fn path_parse_enforces_length_and_segment_limits() {
    let max_len = "a".repeat(MAX_PATH_BYTES);
    assert!(ObjectPath::parse(&max_len).is_ok());
    let too_long = "a".repeat(MAX_PATH_BYTES.saturating_add(1));
    assert!(matches!(
        ObjectPath::parse(&too_long),
        Err(Error::InvalidPath)
    ));

    let segments = (0..MAX_PATH_SEGMENTS)
        .map(|_| "a")
        .collect::<Vec<_>>()
        .join("/");
    assert!(ObjectPath::parse(&segments).is_ok());
    let extra = format!("{segments}/a");
    assert!(matches!(ObjectPath::parse(&extra), Err(Error::InvalidPath)));
}

#[test]
fn freeze_path_canonical() {
    let path = ObjectPath::parse("a/b").expect("caminho válido");
    assert_eq!(path.into_string(), "a/b");
    assert!(matches!(
        ObjectPath::parse("a/./b"),
        Err(Error::InvalidPath)
    ));
}
