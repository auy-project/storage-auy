//! Hash canônico com prefixo de tamanho para fingerprints determinísticos.

#![allow(
    clippy::redundant_pub_crate,
    reason = "helper interno compartilhado entre módulos privados"
)]

use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::contract::Sha256;

/// Acumulador canônico: cada campo entra com tamanho explícito em big-endian.
pub(crate) struct Fingerprint {
    hasher: Sha256Hasher,
}

impl Fingerprint {
    /// Inicia o acumulador com domínio explícito.
    pub(crate) fn new(domain: &str) -> Self {
        let mut this = Self {
            hasher: Sha256Hasher::new(),
        };
        this.write_bytes(domain.as_bytes());
        this
    }

    /// Escreve bytes ligados ao campo anterior.
    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.hasher.update(len.to_be_bytes());
        self.hasher.update(bytes);
    }

    /// Escreve texto UTF-8.
    pub(crate) fn write_str(&mut self, value: &str) {
        self.write_bytes(value.as_bytes());
    }

    /// Escreve inteiro sem sinal fixo em big-endian.
    pub(crate) fn write_u64(&mut self, value: u64) {
        self.hasher.update(value.to_be_bytes());
    }

    /// Escreve inteiro de 32 bits fixo em big-endian.
    pub(crate) fn write_u32(&mut self, value: u32) {
        self.hasher.update(value.to_be_bytes());
    }

    /// Escreve booleano como byte 0/1.
    #[allow(
        dead_code,
        clippy::fn_params_excessive_bools,
        reason = "helper canônico compartilhado por receitas que têm flags booleanas"
    )]
    pub(crate) fn write_bool(&mut self, value: bool) {
        self.hasher.update([u8::from(value)]);
    }

    /// Finaliza em SHA-256 binário.
    pub(crate) fn finish(self) -> Sha256 {
        let bytes: [u8; 32] = self.hasher.finalize().into();
        Sha256::from_bytes(bytes)
    }
}
