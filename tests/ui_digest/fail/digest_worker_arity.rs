use std::sync::Arc;
use storage_auy::{
    DigestWorker, MemoryBackend, Storage, StorageLimits, StorageLimitsInput,
};

fn main() {
    let limits = StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 100,
        max_token_bytes: 1024,
        max_ttl_seconds: 60,
    })
    .expect("limites");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), limits);
    let _worker = DigestWorker::new(storage);
}
