// invariant: storage.token.op_typed
// expected: E0308: UploadClaims e DownloadClaims são tipos distintos
use storage_auy::{DownloadClaims, UploadClaims};

fn convert(claims: UploadClaims) -> DownloadClaims {
    claims
}

fn main() {}
