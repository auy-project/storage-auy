// invariant: storage.config.explicit
// expected: E0277 para tipos de URL/claims sem Default
use storage_auy::{
    DownloadClaims, DownloadUrl, StorageUrls, TokenClaims, UploadClaims, UploadOptions,
    UploadPrecondition, UploadUrl,
};

fn need<T: Default>() {}

fn main() {
    need::<UploadOptions>();
    need::<UploadPrecondition>();
    need::<UploadUrl>();
    need::<DownloadUrl>();
    need::<UploadClaims>();
    need::<DownloadClaims>();
    need::<TokenClaims>();
    need::<StorageUrls>();
}
