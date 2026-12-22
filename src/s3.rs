//! Backend S3/RustFS: streaming sem multipart, capabilities honestas e erros sanitizados.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::time::Duration;

use aws_sdk_s3::Client;
use aws_sdk_s3::config::http::HttpResponse;
use aws_sdk_s3::config::timeout::TimeoutConfig;
use aws_sdk_s3::config::{Credentials, Region};
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::operation::get_object::GetObjectError;
use aws_sdk_s3::operation::head_object::HeadObjectError;
use aws_sdk_s3::primitives::{ByteStream, DateTime, SdkBody};
use commons_auy::{auy_trace, auy_trace_result};
use tokio::sync::mpsc;

use crate::contract::{
    ByteRange, Capabilities, Error, Etag, MediaType, Metadata, ObjectPath, UnixTime,
};
use crate::port::{
    AbsencePrecondition, BackendArea, BackendGet, BackendInfo, BackendKey, BackendList, BackendPut,
    Body, BoxFuture, ListStream, StorageBackend,
};
use crate::s3_list::list_stream;
use crate::s3_stream::{
    AsyncReadStream, UploadBody, map_put_result, parse_content_range_total, pump_upload,
};

const MAX_TIMEOUT_SECONDS: u64 = 300;
const CHANNEL_CHUNKS: usize = 8;

/// Modo TLS explícito do endpoint S3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S3TlsMode {
    /// HTTPS obrigatório.
    Https,
    /// HTTP permitido somente para host loopback explícito.
    LoopbackHttpOnly,
}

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
    }
}

impl fmt::Debug for S3Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted:s3-credentials>")
    }
}

/// Configuração explícita do backend S3; sem `Default` e sem leitura de ambiente.
pub struct S3Config {
    /// Endpoint absoluto HTTPS (ou HTTP loopback com `LoopbackHttpOnly`).
    pub endpoint: String,
    /// Região `SigV4` explícita.
    pub region: String,
    /// Bucket privado.
    pub bucket: String,
    /// Prefixo explícito da área de quarentena, terminado em `/`.
    pub quarantine_prefix: String,
    /// Prefixo explícito da área ready, terminado em `/`.
    pub ready_prefix: String,
    /// Estilo path-style explícito.
    pub path_style: bool,
    /// Credenciais explícitas do root.
    pub credentials: S3Credentials,
    /// Timeout por operação.
    pub timeout: Duration,
    /// Modo TLS explícito.
    pub tls_mode: S3TlsMode,
}

impl fmt::Debug for S3Config {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("S3Config")
            .field("endpoint", &"<redacted>")
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("quarantine_prefix", &self.quarantine_prefix)
            .field("ready_prefix", &self.ready_prefix)
            .field("path_style", &self.path_style)
            .field("credentials", &"<redacted>")
            .field("timeout", &self.timeout)
            .field("tls_mode", &self.tls_mode)
            .finish()
    }
}

/// Backend S3/RustFS com streaming de upload conhecido e capabilities declaradas.
#[derive(Clone)]
pub struct S3Backend {
    client: Client,
    bucket: String,
    quarantine_prefix: String,
    ready_prefix: String,
}

impl S3Backend {
    /// Valida a configuração e constrói o cliente; não lê `.env`, `AWS_*` nem faz rede.
    ///
    /// # Errors
    ///
    /// Devolve configuração inválida para endpoint, bucket, prefixo, credencial ou timeout.
    pub fn connect(config: S3Config) -> Result<Self, Error> {
        auy_trace_result!(public, "storage", "storage.s3.connect", {
            validate_endpoint(&config.endpoint, config.tls_mode)?;
            validate_region(&config.region)?;
            validate_bucket(&config.bucket)?;
            validate_prefix(&config.quarantine_prefix)?;
            validate_prefix(&config.ready_prefix)?;
            if config.timeout.as_secs() == 0 || config.timeout.as_secs() > MAX_TIMEOUT_SECONDS {
                return Err(Error::ConfigInvalid);
            }
            let credentials = Credentials::new(
                config.credentials.access_key,
                config.credentials.secret_key,
                config.credentials.session_token,
                None,
                "auy-storage",
            );
            let timeout_config = TimeoutConfig::builder()
                .operation_timeout(config.timeout)
                .build();
            let sdk_config = aws_sdk_s3::Config::builder()
                .behavior_version_latest()
                .region(Region::new(config.region))
                .endpoint_url(config.endpoint)
                .credentials_provider(credentials)
                .force_path_style(config.path_style)
                .timeout_config(timeout_config)
                .build();
            Ok(Self {
                client: Client::from_conf(sdk_config),
                bucket: config.bucket,
                quarantine_prefix: config.quarantine_prefix,
                ready_prefix: config.ready_prefix,
            })
        })
    }

    pub(crate) fn area_prefix(&self, area: BackendArea) -> &str {
        match area {
            BackendArea::Quarantine => &self.quarantine_prefix,
            BackendArea::Ready => &self.ready_prefix,
        }
    }

    pub(crate) fn client(&self) -> &Client {
        &self.client
    }

    pub(crate) fn bucket(&self) -> &str {
        &self.bucket
    }

    fn key_for(&self, key: &BackendKey) -> String {
        let prefix = self.area_prefix(key.area());
        let mut out = String::with_capacity(prefix.len().saturating_add(key.path().as_str().len()));
        out.push_str(prefix);
        out.push_str(key.path().as_str());
        out
    }
}

impl StorageBackend for S3Backend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            range: true,
            digest: false,
            conditional_write: false,
        }
    }

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.s3.put", {
                Box::pin(self.put_object(key, body, opts)).await
            })
        })
    }

    fn get(&self, key: BackendKey, range: Option<ByteRange>) -> BoxFuture<'_, BackendGet<'_>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.s3.get", {
                self.get_object(key, range).await
            })
        })
    }

    fn head(&self, key: BackendKey) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.s3.head", {
                self.head_object(key).await
            })
        })
    }

    fn delete(&self, key: BackendKey) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            auy_trace_result!(internal, "storage", "storage.s3.delete", {
                self.delete_object(key).await
            })
        })
    }

    fn list(&self, query: BackendList) -> ListStream<'_> {
        auy_trace!(internal, "storage", "storage.s3.list", {
            list_stream(self.clone(), query)
        })
    }

    fn promote(
        &self,
        _from: BackendKey,
        _to: BackendKey,
        _observed: Etag,
    ) -> BoxFuture<'_, Result<BackendInfo, Error>> {
        Box::pin(async {
            auy_trace_result!(internal, "storage", "storage.s3.promote", {
                Err(Error::UnsupportedCapability)
            })
        })
    }
}

impl S3Backend {
    async fn put_object(
        &self,
        key: BackendKey,
        body: Body<'_>,
        opts: BackendPut,
    ) -> Result<BackendInfo, Error> {
        if opts.if_match.is_some() || opts.absence != AbsencePrecondition::None {
            return Err(Error::UnsupportedCapability);
        }
        let expected = opts.expected_size.ok_or(Error::UnsupportedCapability)?;
        let content_length = i64::try_from(expected).map_err(|_| Error::TooLarge)?;
        let (sender, receiver) = mpsc::channel::<Result<bytes::Bytes, Error>>(CHANNEL_CHUNKS);
        let stream = ByteStream::new(SdkBody::from_body_1_x(UploadBody::new(receiver)));
        let mut builder = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(self.key_for(&key))
            .content_length(content_length);
        if let Some(media_type) = &opts.media_type {
            builder = builder.content_type(media_type.as_str());
        }
        for (key, value) in opts.metadata.entries() {
            builder = builder.metadata(key.clone(), value.clone());
        }
        let request = builder.body(stream).send();
        let (result, count) = Box::pin(pump_upload(request, body, sender, expected)).await?;
        map_put_result(result, count, &opts)
    }

    async fn get_object(&self, key: BackendKey, range: Option<ByteRange>) -> BackendGet<'_> {
        let mut request = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(self.key_for(&key));
        if let Some(range) = range {
            let end = range.end().saturating_sub(1);
            request = request.range(format!("bytes={}-{end}", range.start()));
        }
        let output = request.send().await.map_err(map_get_error)?;
        let size = match range {
            None => output
                .content_length()
                .and_then(|value| u64::try_from(value).ok())
                .ok_or(Error::IntegrityMismatch)?,
            Some(_) => {
                parse_content_range_total(output.content_range()).ok_or(Error::IntegrityMismatch)?
            }
        };
        let info = BackendInfo {
            etag: etag_from_s3(output.e_tag())?,
            size,
            digest: None,
            last_modified: datetime_to_unix(output.last_modified()),
            media_type: media_from_s3(output.content_type())?,
            metadata: metadata_from_s3(output.metadata())?,
        };
        let stream = AsyncReadStream::body_stream(output.body);
        Ok((info, stream))
    }

    async fn head_object(&self, key: BackendKey) -> Result<BackendInfo, Error> {
        let output = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(self.key_for(&key))
            .send()
            .await
            .map_err(map_head_error)?;
        let size = output
            .content_length()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or(Error::IntegrityMismatch)?;
        Ok(BackendInfo {
            etag: etag_from_s3(output.e_tag())?,
            size,
            digest: None,
            last_modified: datetime_to_unix(output.last_modified()),
            media_type: media_from_s3(output.content_type())?,
            metadata: metadata_from_s3(output.metadata())?,
        })
    }

    async fn delete_object(&self, key: BackendKey) -> Result<(), Error> {
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(self.key_for(&key))
            .send()
            .await
            .map_err(map_sdk_error)?;
        Ok(())
    }
}

fn validate_region(region: &str) -> Result<(), Error> {
    if region.is_empty()
        || region.len() > 64
        || !region
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(Error::ConfigInvalid);
    }
    Ok(())
}

fn validate_bucket(bucket: &str) -> Result<(), Error> {
    if bucket.len() < 3
        || bucket.len() > 63
        || !bucket.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
        })
    {
        return Err(Error::ConfigInvalid);
    }
    Ok(())
}

fn validate_endpoint(endpoint: &str, tls_mode: S3TlsMode) -> Result<(), Error> {
    if endpoint.is_empty()
        || endpoint.len() > 2048
        || endpoint.contains(['@', '?', '#', '\\'])
        || endpoint
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(Error::ConfigInvalid);
    }
    let (scheme, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err(Error::ConfigInvalid);
    };
    if scheme == "http" {
        if tls_mode != S3TlsMode::LoopbackHttpOnly {
            return Err(Error::ConfigInvalid);
        }
        let authority = rest.split('/').next().unwrap_or("");
        let host = authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host);
        if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
            return Err(Error::ConfigInvalid);
        }
    }
    Ok(())
}

fn validate_prefix(prefix: &str) -> Result<(), Error> {
    if !prefix.ends_with('/') || prefix.len() <= 1 {
        return Err(Error::ConfigInvalid);
    }
    let trimmed = prefix.trim_end_matches('/');
    ObjectPath::parse(trimmed).map_err(|_| Error::ConfigInvalid)?;
    Ok(())
}

pub(crate) fn map_sdk_error<E, R>(error: SdkError<E, R>) -> Error {
    match error {
        SdkError::TimeoutError(_) => Error::Timeout,
        _ => Error::Io {
            source: Box::new(std::io::Error::other("s3 operation failed")),
        },
    }
}

fn map_get_error(error: SdkError<GetObjectError, HttpResponse>) -> Error {
    if let SdkError::ServiceError(context) = &error
        && context.err().is_no_such_key()
    {
        return Error::NotFound;
    }
    map_sdk_error(error)
}

fn map_head_error(error: SdkError<HeadObjectError, HttpResponse>) -> Error {
    if let SdkError::ServiceError(context) = &error
        && context.err().is_not_found()
    {
        return Error::NotFound;
    }
    map_sdk_error(error)
}

fn media_from_s3(raw: Option<&str>) -> Result<Option<MediaType>, Error> {
    raw.map_or_else(
        || Ok(None),
        |value| {
            MediaType::try_new(value)
                .map(Some)
                .map_err(|_| Error::IntegrityMismatch)
        },
    )
}

#[allow(
    clippy::disallowed_types,
    reason = "tipo de metadata retornado pelo SDK S3; convertido imediatamente para BTreeMap"
)]
fn metadata_from_s3(raw: Option<&HashMap<String, String>>) -> Result<Metadata, Error> {
    let mut map = BTreeMap::new();
    if let Some(entries) = raw {
        for (key, value) in entries {
            map.insert(key.clone(), value.clone());
        }
    }
    Metadata::try_new(map).map_err(|_| Error::IntegrityMismatch)
}

fn datetime_to_unix(value: Option<&DateTime>) -> Option<UnixTime> {
    let seconds = value?.secs();
    u64::try_from(seconds).ok().map(UnixTime::from_unix_seconds)
}

pub(crate) fn etag_from_s3(raw: Option<&str>) -> Result<Etag, Error> {
    let text = raw
        .filter(|value| {
            !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
        })
        .ok_or(Error::IntegrityMismatch)?;
    Etag::try_new(text.to_owned().into_boxed_str()).map_err(|_| Error::IntegrityMismatch)
}

#[cfg(test)]
#[path = "s3.test.rs"]
mod tests;
