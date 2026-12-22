// invariant: storage.config.explicit
// expected: E0560: campos antigos não existem
use storage_auy::{Metadata, PutOptions, WritePrecondition};

fn main() {
    let _options = PutOptions {
        media_type: None,
        metadata: Metadata::empty(),
        max_size: None,
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
        if_match: None,
        if_none_match: false,
    };
}
