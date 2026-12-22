// invariant: storage.service.explicit_args
// expected: E0061: aridade errada; limits obrigatório
use std::sync::Arc;
use storage_auy::{Storage, StorageBackend};

fn build(backend: Arc<dyn StorageBackend>) {
    let _ = Storage::new(backend);
}

fn main() {}
