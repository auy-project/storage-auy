#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "testes criptográficos com vetores determinísticos"
)]

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::XNonce;
use chacha20poly1305::aead::{Aead, Payload};

use super::{AAD, AeadTokenCodec, Keyring, SigningKey, WireClaims, cipher_for};
use crate::contract::{
    Error, MediaType, Metadata, ObjectPath, Sha256, TokenClaims, TokenOp, UnixTime,
    UploadPrecondition,
};
use crate::token::TokenCodec;

fn path(raw: &str) -> ObjectPath {
    ObjectPath::parse(raw).expect("path")
}

fn upload_claims() -> TokenClaims {
    let mut map = BTreeMap::new();
    map.insert("author".to_owned(), "Alice".to_owned());
    TokenClaims {
        v: 1,
        op: TokenOp::Put,
        path: path("dir/file.bin"),
        exp: UnixTime::from_unix_seconds(1_000),
        max_size: Some(1024),
        media_type: Some(MediaType::try_new("image/avif").expect("media")),
        metadata: Some(Metadata::try_new(map).expect("metadata")),
        precondition: UploadPrecondition::CreateOnly,
        expected_size: Some(42),
        expected_digest: Some(Sha256::from_bytes([9; 32])),
    }
}

fn read_claims() -> TokenClaims {
    TokenClaims {
        v: 1,
        op: TokenOp::Read,
        path: path("dir/file.bin"),
        exp: UnixTime::from_unix_seconds(1_000),
        max_size: None,
        media_type: None,
        metadata: None,
        precondition: UploadPrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    }
}

fn codec(kid: u8, byte: u8) -> AeadTokenCodec {
    let keyring = Keyring::new(kid, SigningKey::from_bytes([byte; 32])).expect("keyring");
    AeadTokenCodec::new(keyring).expect("codec")
}

fn decode(token: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(token).expect("base64url válido")
}

fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

#[test]
fn aead_seal_open_roundtrip_all_fields() {
    let codec = codec(1, 7);
    for claims in [upload_claims(), read_claims()] {
        let token = codec.seal(&claims).expect("seal");
        assert!(!token.contains("dir/file.bin"));
        assert_eq!(codec.open(&token).expect("open"), claims);
    }
    let token = codec.seal(&upload_claims()).expect("seal");
    assert!(!token.contains("Alice"));
}

#[test]
fn aead_two_seals_have_distinct_tokens_and_nonce_is_explicit_in_unit() {
    let codec = codec(1, 7);
    let claims = upload_claims();
    let first = codec.seal(&claims).expect("seal");
    let second = codec.seal(&claims).expect("seal");
    assert_ne!(first, second);
    let same_a = codec.seal_with_nonce(&claims, [3; 24]).expect("nonce");
    let same_b = codec.seal_with_nonce(&claims, [3; 24]).expect("nonce");
    assert_eq!(same_a, same_b);
}

#[test]
fn aead_rejects_version_kid_tag_truncation_trailing_and_padding() {
    let codec = codec(1, 7);
    let token = codec.seal(&upload_claims()).expect("seal");
    let raw = decode(&token);

    let mut wrong_version = raw.clone();
    if let Some(first) = wrong_version.first_mut() {
        *first = 2;
    }
    assert!(matches!(
        codec.open(&encode(&wrong_version)),
        Err(Error::TokenInvalid)
    ));

    let mut wrong_kid = raw.clone();
    if let Some(kid) = wrong_kid.get_mut(1) {
        *kid = 99;
    }
    assert!(matches!(
        codec.open(&encode(&wrong_kid)),
        Err(Error::TokenInvalid)
    ));

    let mut tag_flip = raw.clone();
    if let Some(last) = tag_flip.last_mut() {
        *last ^= 1;
    }
    assert!(matches!(
        codec.open(&encode(&tag_flip)),
        Err(Error::TokenInvalid)
    ));

    let truncated = raw.get(..raw.len().saturating_sub(1)).expect("truncado");
    assert!(matches!(
        codec.open(&encode(truncated)),
        Err(Error::TokenInvalid)
    ));

    let mut trailing = raw.clone();
    trailing.push(0);
    assert!(matches!(
        codec.open(&encode(&trailing)),
        Err(Error::TokenInvalid)
    ));

    let padded = format!("{token}=");
    assert!(matches!(codec.open(&padded), Err(Error::TokenInvalid)));
    let whitespace = format!("{token} ");
    assert!(matches!(codec.open(&whitespace), Err(Error::TokenInvalid)));
}

#[test]
fn aead_rejects_sampled_envelope_bit_flips() {
    let codec = codec(1, 7);
    let raw = decode(&codec.seal(&upload_claims()).expect("seal"));
    let step = (raw.len() / 16).max(1);
    let mut positions = Vec::new();
    let mut index = 0_usize;
    while index < raw.len() {
        positions.push(index);
        index = index.saturating_add(step);
    }
    for position in positions {
        let mut flipped = raw.clone();
        if let Some(byte) = flipped.get_mut(position) {
            *byte ^= 0x01;
        }
        assert!(
            matches!(codec.open(&encode(&flipped)), Err(Error::TokenInvalid)),
            "posição {position} deveria falhar"
        );
    }
}

#[test]
fn aead_rejects_wrong_aad_and_trailing_plaintext() {
    let key = SigningKey::from_bytes([7; 32]);
    let cipher = cipher_for(&key);
    let nonce = [5; 24];
    let claims = upload_claims();
    let wire = WireClaims::from_claims(&claims).expect("wire");
    let plaintext = postcard::to_allocvec(&wire).expect("plaintext");

    let wrong_aad = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plaintext,
                aad: b"storage.token.v0",
            },
        )
        .expect("encrypt");
    let mut envelope = vec![1_u8, 1];
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&wrong_aad);
    let codec = codec(1, 7);
    assert!(matches!(
        codec.open(&encode(&envelope)),
        Err(Error::TokenInvalid)
    ));

    let mut with_trailing = plaintext;
    with_trailing.push(0);
    let encrypted = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &with_trailing,
                aad: AAD,
            },
        )
        .expect("encrypt");
    let mut envelope = vec![1_u8, 1];
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&encrypted);
    assert!(matches!(
        codec.open(&encode(&envelope)),
        Err(Error::TokenInvalid)
    ));
}

#[test]
fn aead_keyring_rotates_previous_and_rejects_unknown_or_invalid() {
    let old = codec(1, 11);
    let old_token = old.seal(&upload_claims()).expect("seal");
    let rotated_keyring = Keyring::new(2, SigningKey::from_bytes([22; 32]))
        .expect("keyring")
        .with_previous(1, SigningKey::from_bytes([11; 32]))
        .expect("previous");
    let rotated = AeadTokenCodec::new(rotated_keyring).expect("codec");
    assert_eq!(rotated.open(&old_token).expect("open old"), upload_claims());
    let new_token = rotated.seal(&upload_claims()).expect("seal new");
    assert_eq!(rotated.open(&new_token).expect("open new"), upload_claims());
    assert!(matches!(old.open(&new_token), Err(Error::TokenInvalid)));

    let fresh = codec(3, 33);
    assert!(matches!(fresh.open(&old_token), Err(Error::TokenInvalid)));
    assert!(matches!(
        Keyring::new(0, SigningKey::from_bytes([1; 32])),
        Err(Error::ConfigInvalid)
    ));
    let keyring = Keyring::new(1, SigningKey::from_bytes([1; 32])).expect("keyring");
    assert!(matches!(
        keyring.with_previous(1, SigningKey::from_bytes([2; 32])),
        Err(Error::ConfigInvalid)
    ));
    let mut limited = Keyring::new(1, SigningKey::from_bytes([1; 32])).expect("keyring");
    for kid in 2..=5_u8 {
        limited = limited
            .with_previous(kid, SigningKey::from_bytes([kid; 32]))
            .expect("previous");
    }
    assert!(matches!(
        limited.with_previous(6, SigningKey::from_bytes([6; 32])),
        Err(Error::ConfigInvalid)
    ));
}

#[test]
fn aead_debug_hides_key_token_and_rejects_oversize_and_bad_version() {
    let key = SigningKey::from_bytes([0xab; 32]);
    assert_eq!(format!("{key:?}"), "<redacted:signing-key>");
    let keyring = Keyring::new(1, SigningKey::from_bytes([0xab; 32])).expect("keyring");
    let codec = AeadTokenCodec::new(keyring).expect("codec");
    let token = codec.seal(&upload_claims()).expect("seal");
    let debug = format!("{codec:?}");
    assert!(!debug.contains(&token));
    assert!(!debug.contains("171"));
    assert!(!format!("{key:?}").contains("ab"));

    assert!(matches!(
        codec.open(&"A".repeat(8193)),
        Err(Error::TokenInvalid)
    ));
    let mut claims = upload_claims();
    claims.v = 2;
    assert!(matches!(codec.seal(&claims), Err(Error::TokenInvalid)));
}
