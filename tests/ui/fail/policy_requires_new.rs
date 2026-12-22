// invariant: storage.config.explicit
// expected: E0061: exige UrlPolicyParts; sem Default/from_env
use storage_auy::{Ttl, UrlPolicy};

fn main() {
    let Ok(ttl) = Ttl::try_new(60) else {
        return;
    };
    let _policy = UrlPolicy::new(ttl, ttl);
}
