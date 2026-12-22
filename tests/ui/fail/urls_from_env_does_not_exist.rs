// invariant: storage.config.explicit
// expected: E0599: StorageUrls não lê ambiente
use storage_auy::StorageUrls;

fn main() {
    let _ = StorageUrls::from_env();
}
