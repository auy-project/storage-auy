use std::collections::BTreeMap;

use storage_auy::{
    Capabilities, GetOptions, ListLimit, ListOptions, Metadata, ObjectPath, PublicBaseUrl,
    PutOptions, StorageLimits, StorageLimitsInput, Ttl, UrlPolicy, UrlPolicyParts,
    WritePrecondition,
};

fn main() {
    let Ok(path) = ObjectPath::parse("a/b.png") else {
        return;
    };
    let Ok(base) = PublicBaseUrl::parse("https://media.example/_storage") else {
        return;
    };
    let Ok(upload_ttl) = Ttl::try_new(60) else {
        return;
    };
    let Ok(download_ttl) = Ttl::try_new(120) else {
        return;
    };
    let Ok(max_ttl) = Ttl::try_new(300) else {
        return;
    };
    let Ok(policy) = UrlPolicy::new(UrlPolicyParts {
        upload_ttl,
        download_ttl,
        max_ttl,
        public_base: base,
    }) else {
        return;
    };
    let Ok(limits) = StorageLimits::new(StorageLimitsInput {
        max_object_size: 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    }) else {
        return;
    };
    let mut map = BTreeMap::new();
    map.insert("author".to_owned(), "Alice".to_owned());
    let Ok(metadata) = Metadata::try_new(map) else {
        return;
    };
    let Ok(limit) = ListLimit::try_new(10) else {
        return;
    };
    let put = PutOptions {
        media_type: None,
        metadata,
        max_size: Some(1024),
        precondition: WritePrecondition::Unconditional,
        expected_size: None,
        expected_digest: None,
    };
    let list = ListOptions {
        prefix: Some(path),
        start_after: None,
        limit,
    };
    let get = GetOptions::full();
    let caps = Capabilities {
        range: true,
        digest: true,
        conditional_write: false,
    };
    drop((limits, policy, put, list, get, caps));
}
