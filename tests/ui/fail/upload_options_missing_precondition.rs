// invariant: storage.config.explicit
// expected: E0063: campo precondition ausente
use storage_auy::{Metadata, UploadOptions};

fn main() {
    let _options = UploadOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        expected_size: None,
        expected_digest: None,
    };
}
