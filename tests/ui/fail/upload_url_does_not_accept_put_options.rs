// invariant: storage.urls.upload_options
// expected: E0308: upload_url exige UploadOptions, não PutOptions
use storage_auy::{ObjectPath, PutOptions, StorageUrls};

fn build(urls: &StorageUrls, path: ObjectPath, opts: PutOptions) {
    let _ = urls.upload_url(path, opts);
}

fn main() {}
