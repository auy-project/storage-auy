// invariant: storage.config.explicit
// expected: E0451: campo privado; só UrlPolicy::new(parts)
use storage_auy::{PublicBaseUrl, Ttl, UrlPolicy};

fn main() {
    let Ok(ttl) = Ttl::try_new(60) else {
        return;
    };
    let Ok(base) = PublicBaseUrl::parse("https://media.example/") else {
        return;
    };
    let _policy = UrlPolicy {
        upload_ttl: ttl,
        download_ttl: ttl,
        max_ttl: ttl,
        public_base: base,
    };
}
