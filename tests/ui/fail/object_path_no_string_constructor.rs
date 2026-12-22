// invariant: storage.path.single_identity
// expected: E0277: ObjectPath: From<String> não satisfeito
use storage_auy::ObjectPath;

fn main() {
    let _value: ObjectPath = String::from("a/b").into();
}
