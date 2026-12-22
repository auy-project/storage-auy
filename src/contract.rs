//! Superfície pública de tipos do contrato de `storage`.

pub use crate::error::Error;
pub use crate::limits::{
    ByteRange, GetOptions, ListLimit, ListOptions, MAX_LIST_LIMIT, MAX_TOKEN_BYTES,
    MAX_TTL_SECONDS, PublicBaseUrl, PutOptions, StorageLimits, StorageLimitsInput, Ttl, UrlPolicy,
    UrlPolicyParts, WritePrecondition,
};
pub use crate::meta::{
    Capabilities, Etag, MAX_METADATA_ENTRIES, MAX_METADATA_KEY_BYTES, MAX_METADATA_TOTAL_BYTES,
    MAX_METADATA_VALUE_BYTES, MediaType, Metadata, ObjectInfo, ObjectState, Sha256, UnixTime,
};
pub use crate::path::{MAX_PATH_BYTES, MAX_PATH_SEGMENTS, ObjectPath};
pub use crate::token::{TokenClaims, TokenCodec, TokenOp, UploadPrecondition};
pub use crate::urls::{
    DownloadClaims, DownloadUrl, StorageUrls, UploadClaims, UploadOptions, UploadUrl,
};
