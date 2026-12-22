// invariant: storage.path.single_identity
// expected: E0423: campo/tupla privada; não constrói sem parse
use storage_auy::ObjectPath;

fn main() {
    let _value = ObjectPath(Box::from("a/b"));
}
