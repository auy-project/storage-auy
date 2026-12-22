// invariant: storage.config.explicit
// expected: E0063: campo conditional_write ausente
use storage_auy::Capabilities;

fn main() {
    let _caps = Capabilities {
        range: true,
        digest: true,
    };
}
