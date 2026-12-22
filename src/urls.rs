//! URLs assinadas opacas e verificação de claims sem I/O.

use std::fmt;
use std::sync::Arc;

use commons_auy::{auy_trace, auy_trace_result};

use crate::contract::{
    Error, MediaType, Metadata, ObjectPath, ObjectState, Sha256, StorageLimits, Ttl, UnixTime,
    UrlPolicy, WritePrecondition,
};
use crate::port::WallClock;
use crate::storage::Storage;
use crate::token::{TokenClaims, TokenCodec, TokenOp, UploadPrecondition};

/// Opções explícitas de emissão de URL de upload; sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadOptions {
    /// Dica de tipo de mídia declarada.
    pub media_type: Option<MediaType>,
    /// Metadata validada do objeto.
    pub metadata: Metadata,
    /// Teto específico de upload; o efetivo nunca excede o limite global.
    pub max_size: Option<u64>,
    /// Precondição de upload; sem `Match(Etag)`.
    pub precondition: UploadPrecondition,
    /// Tamanho esperado do stream.
    pub expected_size: Option<u64>,
    /// Digest forte esperado do stream.
    pub expected_digest: Option<Sha256>,
}

/// URL absoluta de upload selada; Debug/Display redigem o valor.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadUrl(String);

impl UploadUrl {
    /// Acesso explícito ao valor para envio; nunca chamado por log/span.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consome a URL entregando o texto opaco.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for UploadUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:upload-url>")
    }
}

impl fmt::Display for UploadUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:upload-url>")
    }
}

/// URL absoluta de download selada; tipo distinto de [`UploadUrl`].
#[derive(Clone, PartialEq, Eq)]
pub struct DownloadUrl(String);

impl DownloadUrl {
    /// Acesso explícito ao valor para envio; nunca chamado por log/span.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consome a URL entregando o texto opaco.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for DownloadUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:download-url>")
    }
}

impl fmt::Display for DownloadUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:download-url>")
    }
}

/// Claims validadas de upload, prontas para o root montar `PutOptions`.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadClaims {
    path: ObjectPath,
    exp: UnixTime,
    max_size: u64,
    media_type: Option<MediaType>,
    metadata: Option<Metadata>,
    precondition: UploadPrecondition,
    expected_size: Option<u64>,
    expected_digest: Option<Sha256>,
}

impl UploadClaims {
    /// Path lógico autorizado pelo token.
    #[must_use]
    pub const fn path(&self) -> &ObjectPath {
        &self.path
    }

    /// Expiração Unix exclusiva.
    #[must_use]
    pub const fn exp(&self) -> UnixTime {
        self.exp
    }

    /// Teto efetivo de upload, finito e não-zero.
    #[must_use]
    pub const fn max_size(&self) -> u64 {
        self.max_size
    }

    /// Dica de mídia declarada.
    #[must_use]
    pub const fn media_type(&self) -> Option<&MediaType> {
        self.media_type.as_ref()
    }

    /// Metadata declarada do upload.
    #[must_use]
    pub const fn metadata(&self) -> Option<&Metadata> {
        self.metadata.as_ref()
    }

    /// Precondição de upload; mapeie com [`WritePrecondition::from`].
    #[must_use]
    pub const fn precondition(&self) -> UploadPrecondition {
        self.precondition
    }

    /// Tamanho esperado do stream.
    #[must_use]
    pub const fn expected_size(&self) -> Option<u64> {
        self.expected_size
    }

    /// Digest forte esperado do stream.
    #[must_use]
    pub const fn expected_digest(&self) -> Option<&Sha256> {
        self.expected_digest.as_ref()
    }

    /// Converte a precondição de capability para a precondição do contrato.
    #[must_use]
    pub fn write_precondition(&self) -> WritePrecondition {
        WritePrecondition::from(self.precondition)
    }
}

impl fmt::Debug for UploadClaims {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UploadClaims")
            .field("path", &"<redacted>")
            .field("exp", &self.exp)
            .field("max_size", &self.max_size)
            .field("media_type", &self.media_type)
            .field("metadata", &"<redacted>")
            .field("precondition", &self.precondition)
            .field("expected_size", &self.expected_size)
            .field("expected_digest", &"<redacted>")
            .finish()
    }
}

/// Claims validadas de leitura: somente path e expiração.
#[derive(Clone, PartialEq, Eq)]
pub struct DownloadClaims {
    path: ObjectPath,
    exp: UnixTime,
}

impl DownloadClaims {
    /// Path lógico autorizado pelo token.
    #[must_use]
    pub const fn path(&self) -> &ObjectPath {
        &self.path
    }

    /// Expiração Unix exclusiva.
    #[must_use]
    pub const fn exp(&self) -> UnixTime {
        self.exp
    }
}

impl fmt::Debug for DownloadClaims {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DownloadClaims")
            .field("path", &"<redacted>")
            .field("exp", &self.exp)
            .finish()
    }
}

/// Emissor e verificador de URLs assinadas; relógio e codec são injetados pelo root.
#[derive(Clone)]
pub struct StorageUrls {
    storage: Storage,
    clock: Arc<dyn WallClock>,
    codec: Arc<dyn TokenCodec>,
    policy: UrlPolicy,
}

impl StorageUrls {
    /// Monta o emissor sem I/O, ambiente ou subscriber.
    #[must_use]
    pub fn new(
        storage: Storage,
        clock: Arc<dyn WallClock>,
        codec: Arc<dyn TokenCodec>,
        policy: UrlPolicy,
    ) -> Self {
        auy_trace!(public, "storage", "storage.urls.new", {
            Self {
                storage,
                clock,
                codec,
                policy,
            }
        })
    }

    /// Emite uma URL de upload curta e síncrona, sem consultar o storage.
    ///
    /// # Errors
    ///
    /// Devolve configuração/limite/relógio/codec inválido ou token acima do teto.
    pub fn upload_url(&self, path: ObjectPath, opts: UploadOptions) -> Result<UploadUrl, Error> {
        auy_trace_result!(public, "storage", "storage.urls.upload_url", {
            let limits = self.storage.limits();
            limits.validate_path(&path)?;
            let max_size = effective_max_size(limits, opts.max_size)?;
            if let Some(expected) = opts.expected_size
                && expected > max_size
            {
                return Err(Error::TooLarge);
            }
            limits
                .validate_metadata_limits(&opts.metadata)
                .map_err(|_| Error::ConfigInvalid)?;
            let now = self.clock.now_unix()?;
            let exp = checked_exp(now, self.policy.upload_ttl(), self.policy.max_ttl())?;
            let claims = TokenClaims {
                v: 1,
                op: TokenOp::Put,
                path,
                exp,
                max_size: Some(max_size),
                media_type: opts.media_type,
                metadata: Some(opts.metadata),
                precondition: opts.precondition,
                expected_size: opts.expected_size,
                expected_digest: opts.expected_digest,
            };
            let token = self.seal_checked(&claims, limits)?;
            Ok(UploadUrl(compose_url(
                self.policy.public_base().as_str(),
                &token,
            )))
        })
    }

    /// Emite uma URL de download apenas para objeto `Ready`.
    ///
    /// # Errors
    ///
    /// Devolve `NotFound` para ausência/quarentena, ou erro de relógio/codec.
    pub async fn download_url(&self, path: &ObjectPath) -> Result<DownloadUrl, Error> {
        auy_trace_result!(public, "storage", "storage.urls.download_url", {
            let info = self.storage.head(path).await?;
            if info.state != ObjectState::Ready {
                return Err(Error::NotFound);
            }
            let now = self.clock.now_unix()?;
            let exp = checked_exp(now, self.policy.download_ttl(), self.policy.max_ttl())?;
            let claims = TokenClaims {
                v: 1,
                op: TokenOp::Read,
                path: path.clone(),
                exp,
                max_size: None,
                media_type: None,
                metadata: None,
                precondition: UploadPrecondition::Unconditional,
                expected_size: None,
                expected_digest: None,
            };
            let limits = self.storage.limits();
            let token = self.seal_checked(&claims, limits)?;
            Ok(DownloadUrl(compose_url(
                self.policy.public_base().as_str(),
                &token,
            )))
        })
    }

    /// Verifica um token de upload sem I/O.
    ///
    /// # Errors
    ///
    /// Devolve token inválido/expirado, operação errada ou claims fora dos limites.
    pub fn verify_upload(&self, token: &str) -> Result<UploadClaims, Error> {
        auy_trace_result!(public, "storage", "storage.urls.verify_upload", {
            let claims = self.open_checked(token)?;
            if claims.op != TokenOp::Put {
                return Err(Error::WrongOperation);
            }
            self.verify_time(&claims)?;
            let limits = self.storage.limits();
            let max_size = claims.max_size.ok_or(Error::TokenInvalid)?;
            if max_size == 0 || max_size > limits.max_object_size() {
                return Err(Error::TokenInvalid);
            }
            if let Some(expected) = claims.expected_size
                && expected > max_size
            {
                return Err(Error::TokenInvalid);
            }
            if let Some(metadata) = &claims.metadata {
                limits
                    .validate_metadata_limits(metadata)
                    .map_err(|_| Error::TokenInvalid)?;
            }
            let path = parse_claim_path(&claims.path)?;
            limits
                .validate_path(&path)
                .map_err(|_| Error::TokenInvalid)?;
            Ok(UploadClaims {
                path,
                exp: claims.exp,
                max_size,
                media_type: claims.media_type,
                metadata: claims.metadata,
                precondition: claims.precondition,
                expected_size: claims.expected_size,
                expected_digest: claims.expected_digest,
            })
        })
    }

    /// Verifica um token de download sem I/O.
    ///
    /// # Errors
    ///
    /// Devolve token inválido/expirado, operação errada ou claims inconsistentes.
    pub fn verify_download(&self, token: &str) -> Result<DownloadClaims, Error> {
        auy_trace_result!(public, "storage", "storage.urls.verify_download", {
            let claims = self.open_checked(token)?;
            if claims.op != TokenOp::Read {
                return Err(Error::WrongOperation);
            }
            self.verify_time(&claims)?;
            let read_only = claims.precondition == UploadPrecondition::Unconditional
                && claims.max_size.is_none()
                && claims.expected_size.is_none()
                && claims.expected_digest.is_none()
                && claims.media_type.is_none()
                && claims.metadata.is_none();
            if !read_only {
                return Err(Error::TokenInvalid);
            }
            let path = parse_claim_path(&claims.path)?;
            self.storage
                .limits()
                .validate_path(&path)
                .map_err(|_| Error::TokenInvalid)?;
            Ok(DownloadClaims {
                path,
                exp: claims.exp,
            })
        })
    }

    fn seal_checked(&self, claims: &TokenClaims, limits: &StorageLimits) -> Result<String, Error> {
        let token = self.codec.seal(claims).map_err(|error| match error {
            Error::TooLarge => Error::TooLarge,
            _ => Error::TokenInvalid,
        })?;
        if token.is_empty() {
            return Err(Error::TokenInvalid);
        }
        if token.len() > limits.max_token_bytes() {
            return Err(Error::TooLarge);
        }
        Ok(token)
    }

    fn open_checked(&self, token: &str) -> Result<TokenClaims, Error> {
        let limits = self.storage.limits();
        if token.is_empty() || token.len() > limits.max_token_bytes() {
            return Err(Error::TokenInvalid);
        }
        let claims = self.codec.open(token).map_err(|_| Error::TokenInvalid)?;
        if claims.v != 1 {
            return Err(Error::TokenInvalid);
        }
        Ok(claims)
    }

    fn verify_time(&self, claims: &TokenClaims) -> Result<(), Error> {
        let now = self.clock.now_unix()?;
        let max_exp = now
            .seconds()
            .checked_add(self.policy.max_ttl().seconds())
            .ok_or(Error::TokenInvalid)?;
        if claims.exp.seconds() > max_exp {
            return Err(Error::TokenInvalid);
        }
        if now.seconds() >= claims.exp.seconds() {
            return Err(Error::TokenExpired);
        }
        Ok(())
    }
}

fn checked_exp(now: UnixTime, ttl: Ttl, max_ttl: Ttl) -> Result<UnixTime, Error> {
    let exp = now
        .seconds()
        .checked_add(ttl.seconds())
        .ok_or(Error::ConfigInvalid)?;
    let max = now
        .seconds()
        .checked_add(max_ttl.seconds())
        .ok_or(Error::ConfigInvalid)?;
    if exp > max {
        return Err(Error::ConfigInvalid);
    }
    Ok(UnixTime::from_unix_seconds(exp))
}

fn effective_max_size(limits: &StorageLimits, requested: Option<u64>) -> Result<u64, Error> {
    let global = limits.max_object_size();
    let value = requested.map_or(global, |max| max.min(global));
    if value == 0 {
        return Err(Error::ConfigInvalid);
    }
    Ok(value)
}

fn parse_claim_path(path: &ObjectPath) -> Result<ObjectPath, Error> {
    ObjectPath::parse(path.as_str()).map_err(|_| Error::TokenInvalid)
}

fn compose_url(base: &str, token: &str) -> String {
    let mut out = String::with_capacity(base.len().saturating_add(token.len()));
    out.push_str(base);
    out.push_str(token);
    out
}
