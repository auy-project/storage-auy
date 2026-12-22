//! Exemplo mínimo: limites explícitos, backend em memória e consulta de capacidades.

use std::sync::Arc;

use storage_auy::{MemoryBackend, Storage, StorageBackend, StorageLimits, StorageLimitsInput};

fn main() -> Result<(), storage_auy::Error> {
    let limits = StorageLimits::new(StorageLimitsInput {
        max_object_size: 16 * 1024 * 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 4096,
        max_ttl_seconds: 86_400,
    })?;
    let backend: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::new());
    let storage = Storage::new(backend, limits);
    let _capabilities = storage.capabilities();
    Ok(())
}
