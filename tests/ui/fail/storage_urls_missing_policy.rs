// invariant: storage.urls.explicit_args
// expected: E0061: StorageUrls::new exige os quatro argumentos
use std::sync::Arc;
use storage_auy::{Storage, StorageUrls, TokenCodec, WallClock};

fn build(storage: Storage, clock: Arc<dyn WallClock>, codec: Arc<dyn TokenCodec>) {
    let _ = StorageUrls::new(storage, clock, codec);
}

fn main() {}
