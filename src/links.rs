//! Codec concreto de tokens: XChaCha20-Poly1305 + postcard + base64url, feature `links`.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::contract::{
    Error, MediaType, Metadata, ObjectPath, Sha256, TokenClaims, TokenOp, UnixTime,
    UploadPrecondition,
};
use crate::token::TokenCodec;

/// Versão do envelope e do payload selados.
const TOKEN_VERSION: u8 = 1;
/// Nonce XChaCha20-Poly1305 em bytes.
const NONCE_BYTES: usize = 24;
/// Tag Poly1305 em bytes.
const TAG_BYTES: usize = 16;
/// Tamanho máximo absoluto do token textual.
const MAX_TOKEN_TEXT_BYTES: usize = 8192;
/// AAD fixo da versão 1; mudar formato exige nova versão/AAD.
const AAD: &[u8] = b"storage.token.v1";
/// Máximo de chaves anteriores aceitas na rotação.
const MAX_PREVIOUS_KEYS: usize = 4;

/// Chave de 32 bytes do XChaCha20-Poly1305; Debug redigido e Drop zeroiza.
#[derive(PartialEq, Eq)]
pub struct SigningKey([u8; 32]);

impl SigningKey {
    /// Constrói a chave a partir de bytes explícitos fornecidos pelo root.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:signing-key>")
    }
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Conjunto de chaves com uma ativa e até quatro anteriores para rotação.
#[derive(Debug)]
pub struct Keyring {
    active_kid: u8,
    active: SigningKey,
    previous: Vec<(u8, SigningKey)>,
}

impl Keyring {
    /// Cria o keyring com a chave ativa e seu `kid` (1..=255).
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para `kid == 0`.
    pub fn new(active_kid: u8, active: SigningKey) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.links.keyring.new", {
            if active_kid == 0 {
                return Err(Error::ConfigInvalid);
            }
            Ok(Self {
                active_kid,
                active,
                previous: Vec::new(),
            })
        })
    }

    /// Adiciona uma chave anterior para abertura; limite de quatro e sem `kid` repetido.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para `kid` zero, repetido ou acima do limite.
    pub fn with_previous(mut self, kid: u8, key: SigningKey) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.links.keyring.with_previous", {
            if kid == 0
                || kid == self.active_kid
                || self.previous.len() >= MAX_PREVIOUS_KEYS
                || self.previous.iter().any(|(known, _)| *known == kid)
            {
                return Err(Error::ConfigInvalid);
            }
            self.previous.push((kid, key));
            Ok(self)
        })
    }

    const fn active(&self) -> (u8, &SigningKey) {
        (self.active_kid, &self.active)
    }

    fn find(&self, kid: u8) -> Option<&SigningKey> {
        if kid == self.active_kid {
            return Some(&self.active);
        }
        self.previous
            .iter()
            .find_map(|(known, key)| (*known == kid).then_some(key))
    }
}

/// Codec concreto com envelope versionado, AEAD e rotação por `kid`.
#[derive(Debug)]
pub struct AeadTokenCodec {
    keyring: Keyring,
}

impl AeadTokenCodec {
    /// Monta o codec com keyring válido; sem ambiente nem `Default`.
    ///
    /// # Errors
    ///
    /// Reservado para validações futuras de keyring; hoje aceita keyring já validado.
    pub const fn new(keyring: Keyring) -> Result<Self, Error> {
        Ok(Self { keyring })
    }

    fn seal_with_nonce(
        &self,
        claims: &TokenClaims,
        nonce: [u8; NONCE_BYTES],
    ) -> Result<String, Error> {
        let wire = WireClaims::from_claims(claims)?;
        let plaintext = postcard::to_allocvec(&wire).map_err(|_| Error::TokenInvalid)?;
        let (kid, key) = self.keyring.active();
        let cipher = cipher_for(key);
        let encrypted = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plaintext,
                    aad: AAD,
                },
            )
            .map_err(|_| Error::TokenInvalid)?;
        let capacity = encrypted
            .len()
            .checked_add(2)
            .and_then(|value| value.checked_add(NONCE_BYTES))
            .ok_or(Error::TooLarge)?;
        let mut envelope = Vec::with_capacity(capacity);
        envelope.push(TOKEN_VERSION);
        envelope.push(kid);
        envelope.extend_from_slice(&nonce);
        envelope.extend_from_slice(&encrypted);
        let token = URL_SAFE_NO_PAD.encode(envelope);
        if token.len() > MAX_TOKEN_TEXT_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(token)
    }
}

impl TokenCodec for AeadTokenCodec {
    fn seal(&self, claims: &TokenClaims) -> Result<String, Error> {
        traced_sync!(internal, "storage", "storage.crypto.seal", {
            let mut nonce = [0_u8; NONCE_BYTES];
            getrandom::fill(&mut nonce)
                .map_err(|_| Error::io(std::io::Error::other("entropy source unavailable")))?;
            self.seal_with_nonce(claims, nonce)
        })
    }

    fn open(&self, token: &str) -> Result<TokenClaims, Error> {
        traced_sync!(internal, "storage", "storage.crypto.open", {
            if token.is_empty() || token.len() > MAX_TOKEN_TEXT_BYTES {
                return Err(Error::TokenInvalid);
            }
            let envelope = URL_SAFE_NO_PAD
                .decode(token)
                .map_err(|_| Error::TokenInvalid)?;
            let (&version, rest) = envelope.split_first().ok_or(Error::TokenInvalid)?;
            if version != TOKEN_VERSION {
                return Err(Error::TokenInvalid);
            }
            let (&kid, rest) = rest.split_first().ok_or(Error::TokenInvalid)?;
            if rest.len() < NONCE_BYTES + TAG_BYTES {
                return Err(Error::TokenInvalid);
            }
            let (nonce_bytes, ciphertext) = rest.split_at(NONCE_BYTES);
            let nonce = XNonce::from_slice(nonce_bytes);
            let key = self.keyring.find(kid).ok_or(Error::TokenInvalid)?;
            let cipher = cipher_for(key);
            let plaintext = cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: ciphertext,
                        aad: AAD,
                    },
                )
                .map_err(|_| Error::TokenInvalid)?;
            let (wire, trailing) = postcard::take_from_bytes::<WireClaims>(&plaintext)
                .map_err(|_| Error::TokenInvalid)?;
            if !trailing.is_empty() {
                return Err(Error::TokenInvalid);
            }
            wire.into_claims()
        })
    }
}

fn cipher_for(key: &SigningKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(Key::from_slice(&key.0))
}

#[derive(Serialize, Deserialize)]
struct WireClaims {
    v: u8,
    op: u8,
    path: String,
    exp: u64,
    max_size: Option<u64>,
    media_type: Option<String>,
    metadata: Option<BTreeMap<String, String>>,
    precondition: u8,
    expected_size: Option<u64>,
    expected_digest: Option<String>,
}

impl WireClaims {
    fn from_claims(claims: &TokenClaims) -> Result<Self, Error> {
        if claims.v != TOKEN_VERSION {
            return Err(Error::TokenInvalid);
        }
        let op = match claims.op {
            TokenOp::Put => 0,
            TokenOp::Read => 1,
        };
        let precondition = match claims.precondition {
            UploadPrecondition::Unconditional => 0,
            UploadPrecondition::CreateOnly => 1,
        };
        Ok(Self {
            v: claims.v,
            op,
            path: claims.path.as_str().to_owned(),
            exp: claims.exp.seconds(),
            max_size: claims.max_size,
            media_type: claims
                .media_type
                .as_ref()
                .map(|value| value.as_str().to_owned()),
            metadata: claims
                .metadata
                .as_ref()
                .map(|metadata| metadata.entries().clone()),
            precondition,
            expected_size: claims.expected_size,
            expected_digest: claims.expected_digest.map(|digest| digest.to_hex()),
        })
    }

    fn into_claims(self) -> Result<TokenClaims, Error> {
        if self.v != TOKEN_VERSION {
            return Err(Error::TokenInvalid);
        }
        let op = match self.op {
            0 => TokenOp::Put,
            1 => TokenOp::Read,
            _ => return Err(Error::TokenInvalid),
        };
        let precondition = match self.precondition {
            0 => UploadPrecondition::Unconditional,
            1 => UploadPrecondition::CreateOnly,
            _ => return Err(Error::TokenInvalid),
        };
        let path = ObjectPath::parse(&self.path).map_err(|_| Error::TokenInvalid)?;
        let media_type = self
            .media_type
            .as_deref()
            .map(MediaType::try_new)
            .transpose()
            .map_err(|_| Error::TokenInvalid)?;
        let metadata = self
            .metadata
            .map(Metadata::try_new)
            .transpose()
            .map_err(|_| Error::TokenInvalid)?;
        let expected_digest = self
            .expected_digest
            .as_deref()
            .map(Sha256::parse_hex)
            .transpose()
            .map_err(|_| Error::TokenInvalid)?;
        Ok(TokenClaims {
            v: self.v,
            op,
            path,
            exp: UnixTime::from_unix_seconds(self.exp),
            max_size: self.max_size,
            media_type,
            metadata,
            precondition,
            expected_size: self.expected_size,
            expected_digest,
        })
    }
}

#[cfg(test)]
#[path = "links.test.rs"]
mod tests;
