//! Chaves, keyring e configuração explícita do backend cifrado em repouso.

use std::fmt;

use commons_auy::auy_trace_result;
use zeroize::Zeroize;

use crate::contract::Error;

use super::{MAX_CHUNK_BYTES, MAX_NAMESPACE_BYTES};

struct Secret([u8; 32]);

impl Clone for Secret {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Keyring explícito com chave ativa (`kid` 1..=255) e até quatro chaves anteriores.
#[derive(Clone)]
pub struct EncryptedKeyring {
    active_kid: u8,
    active: Secret,
    previous: Vec<(u8, Secret)>,
}

impl EncryptedKeyring {
    /// Cria o keyring com a chave ativa e seu `kid`.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para `kid == 0`.
    pub fn new(active_kid: u8, active: [u8; 32]) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.encrypt_at_rest.keyring.new", {
            if active_kid == 0 {
                return Err(Error::ConfigInvalid);
            }
            Ok(Self {
                active_kid,
                active: Secret(active),
                previous: Vec::new(),
            })
        })
    }

    /// Adiciona chave anterior para leitura/rotação; máximo de quatro, sem `kid` repetido.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para `kid` zero, repetido ou quinta chave.
    pub fn with_previous(mut self, kid: u8, key: [u8; 32]) -> Result<Self, Error> {
        traced_sync!(
            public,
            "storage",
            "storage.encrypt_at_rest.keyring.with_previous",
            {
                if kid == 0
                    || kid == self.active_kid
                    || self.previous.len() >= 4
                    || self.previous.iter().any(|(known, _)| *known == kid)
                {
                    return Err(Error::ConfigInvalid);
                }
                self.previous.push((kid, Secret(key)));
                Ok(self)
            }
        )
    }

    /// `kid` da chave ativa.
    #[must_use]
    pub const fn active_kid(&self) -> u8 {
        self.active_kid
    }

    pub(super) fn active(&self) -> (u8, &[u8; 32]) {
        (self.active_kid, &self.active.0)
    }

    pub(super) fn find(&self, kid: u8) -> Option<&[u8; 32]> {
        if kid == self.active_kid {
            return Some(&self.active.0);
        }
        self.previous
            .iter()
            .find_map(|(known, key)| (*known == kid).then_some(&key.0))
    }
}

impl fmt::Debug for EncryptedKeyring {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "EncryptedKeyring {{ active_kid: {}, keys: <redacted> }}",
            self.active_kid
        )
    }
}

/// Entrada explícita de configuração criptográfica; sem `Default` nem ambiente.
#[derive(Clone)]
pub struct EncryptedConfigInput {
    /// Keyring com chave ativa e chaves anteriores.
    pub keyring: EncryptedKeyring,
    /// Chave separada do PRF determinístico de id físico.
    pub layout_key: [u8; 32],
    /// Namespace físico que entra no PRF do id.
    pub namespace: Box<str>,
    /// Tamanho de chunk em bytes, não-zero e limitado.
    pub chunk_bytes: u32,
    /// Teto de plaintext por objeto, não-zero.
    pub max_object_size: u64,
}

impl fmt::Debug for EncryptedConfigInput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncryptedConfigInput")
            .field("keyring", &self.keyring)
            .field("layout_key", &"<redacted>")
            .field("namespace_len", &self.namespace.len())
            .field("chunk_bytes", &self.chunk_bytes)
            .field("max_object_size", &self.max_object_size)
            .finish()
    }
}

/// Configuração validada do backend cifrado; campos privados, sem `Default`.
#[derive(Clone)]
pub struct EncryptedConfig {
    pub(super) keyring: EncryptedKeyring,
    pub(super) layout_key: [u8; 32],
    pub(super) namespace: Box<str>,
    pub(super) chunk_bytes: u32,
    pub(super) max_object_size: u64,
}

impl EncryptedConfig {
    /// Valida keyring, namespace, chunk e limite máximo explicitamente.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para namespace vazio/controle, chunk fora da faixa
    /// ou `max_object_size == 0`.
    pub fn new(mut input: EncryptedConfigInput) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.encrypt_at_rest.config.new", {
            if let Err(error) =
                validate_parts(input.chunk_bytes, input.max_object_size, &input.namespace)
            {
                input.layout_key.zeroize();
                return Err(error);
            }
            let layout_key = input.layout_key;
            input.layout_key.zeroize();
            let config = Self {
                keyring: input.keyring,
                layout_key,
                namespace: input.namespace,
                chunk_bytes: input.chunk_bytes,
                max_object_size: input.max_object_size,
            };
            config.validate()?;
            Ok(config)
        })
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        auy_trace_result!(
            internal,
            "storage",
            "storage.encrypt_at_rest.config.validate",
            { validate_parts(self.chunk_bytes, self.max_object_size, &self.namespace) }
        )
    }
}

impl Drop for EncryptedConfig {
    fn drop(&mut self) {
        self.layout_key.zeroize();
    }
}

impl fmt::Debug for EncryptedConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncryptedConfig")
            .field("keyring", &self.keyring)
            .field("layout_key", &"<redacted>")
            .field("namespace_len", &self.namespace.len())
            .field("chunk_bytes", &self.chunk_bytes)
            .field("max_object_size", &self.max_object_size)
            .finish()
    }
}

fn validate_parts(chunk_bytes: u32, max_object_size: u64, namespace: &str) -> Result<(), Error> {
    let namespace_len = namespace.len();
    let valid_namespace = namespace_len > 0
        && namespace_len <= MAX_NAMESPACE_BYTES
        && !namespace
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_control());
    if chunk_bytes == 0 || chunk_bytes > MAX_CHUNK_BYTES || max_object_size == 0 || !valid_namespace
    {
        return Err(Error::ConfigInvalid);
    }
    Ok(())
}
