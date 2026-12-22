// invariant: storage.url.opaque
// expected: E0277: UploadUrl não tem From<String>/From<&str>
use storage_auy::UploadUrl;

fn main() {
    let _url: UploadUrl = String::from("https://media.example/x").into();
}
