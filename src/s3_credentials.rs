//! Credenciais S3 explícitas com validação e `Debug` redigido.

use std::fmt;

use crate::contract::Error;

/// Credenciais explícitas fornecidas pelo root; `Debug` redigido.
#[derive(Clone, PartialEq, Eq)]
pub struct S3Credentials {
    access_key: String,
    secret_key: String,
    session_token: Option<String>,
}

impl S3Credentials {
    /// Constrói credenciais explícitas, sem ler ambiente.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para campos vazios ou controle.
    pub fn try_new(
        access_key: String,
        secret_key: String,
        session_token: Option<String>,
    ) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.s3.credentials.try_new", {
            if access_key.is_empty()
                || secret_key.is_empty()
                || access_key.chars().any(char::is_control)
                || secret_key.chars().any(char::is_control)
            {
                return Err(Error::ConfigInvalid);
            }
            Ok(Self {
                access_key,
                secret_key,
                session_token,
            })
        })
    }

    pub(crate) fn into_parts(self) -> (String, String, Option<String>) {
        (self.access_key, self.secret_key, self.session_token)
    }
}

impl fmt::Debug for S3Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:s3-credentials>")
    }
}
