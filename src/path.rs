//! Caminho lógico canônico de objeto.
//!
//! `ObjectPath` é a única identidade pública do servidor: ASCII seguro por segmento, sem barra
//! inicial/final, sem `.`/`..`, sem segmento vazio e com limites fixos do contrato.

use std::fmt;

use commons_auy::auy_trace_result;

use crate::error::Error;

/// Máximo de bytes do caminho lógico canônico.
pub const MAX_PATH_BYTES: usize = 512;
/// Máximo de segmentos do caminho lógico canônico.
pub const MAX_PATH_SEGMENTS: usize = 64;

/// Chave lógica relativa validada; não é `std::path::Path`, URL nem caminho livre.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectPath(Box<str>);

impl ObjectPath {
    /// Valida `raw` pela gramática canônica e devolve o caminho opaco.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::InvalidPath`] sem ecoar o valor rejeitado.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        auy_trace_result!(public, "storage", "storage.object_path.parse", {
            validate_path(raw)
        })
    }

    /// Texto canônico do caminho.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Converte de volta para texto próprio sem perder a validação já feita.
    #[must_use]
    pub fn into_string(self) -> String {
        String::from(self.0)
    }
}

impl fmt::Display for ObjectPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn validate_path(raw: &str) -> Result<ObjectPath, Error> {
    auy_trace_result!(internal, "storage", "storage.object_path.validate", {
        if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
            return Err(Error::InvalidPath);
        }
        let mut segments = 0_usize;
        for segment in raw.split('/') {
            if !valid_segment(segment) {
                return Err(Error::InvalidPath);
            }
            segments = segments.saturating_add(1);
            if segments > MAX_PATH_SEGMENTS {
                return Err(Error::InvalidPath);
            }
        }
        Ok(ObjectPath(raw.into()))
    })
}

fn valid_segment(segment: &str) -> bool {
    if segment.is_empty() || segment == "." || segment == ".." {
        return false;
    }
    segment.bytes().all(valid_byte)
}

const fn valid_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

#[cfg(test)]
#[path = "path.test.rs"]
mod tests;
