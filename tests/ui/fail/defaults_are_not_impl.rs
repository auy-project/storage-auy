// invariant: storage.config.explicit
// expected: E0277 para cada tipo sem Default
use storage_auy::{
    Capabilities, GetOptions, ListLimit, ListOptions, Metadata, ObjectPath, PublicBaseUrl,
    PutOptions, StorageLimits, Ttl, UrlPolicy, UrlPolicyParts, WritePrecondition,
};

fn need<T: Default>() {}

fn main() {
    need::<StorageLimits>();
    need::<PutOptions>();
    need::<ListOptions>();
    need::<GetOptions>();
    need::<ListLimit>();
    need::<Ttl>();
    need::<PublicBaseUrl>();
    need::<UrlPolicy>();
    need::<UrlPolicyParts>();
    need::<WritePrecondition>();
    need::<Capabilities>();
    need::<Metadata>();
    need::<ObjectPath>();
}
