// invariant: storage.config.explicit
// expected: E0063: campo max_ttl ausente
use storage_auy::{PublicBaseUrl, Ttl, UrlPolicyParts};

fn main() {
    let Ok(ttl) = Ttl::try_new(60) else {
        return;
    };
    let Ok(base) = PublicBaseUrl::parse("https://media.example/") else {
        return;
    };
    let _parts = UrlPolicyParts {
        upload_ttl: ttl,
        download_ttl: ttl,
        public_base: base,
    };
}
