// invariant: storage.config.explicit
// expected: E0063: campo precondition ausente
use storage_auy::{Metadata, PutOptions};

fn main() {
    let _options = PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        expected_size: None,
        expected_digest: None,
    };
}
