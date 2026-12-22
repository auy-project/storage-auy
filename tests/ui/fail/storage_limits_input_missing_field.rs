// invariant: storage.config.explicit
// expected: E0063: campo obrigatório ausente
use storage_auy::StorageLimitsInput;

fn main() {
    let _input = StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
    };
}
