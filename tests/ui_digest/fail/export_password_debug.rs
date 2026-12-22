use storage_auy::ExportPassword;

fn main() {
    let password = ExportPassword::try_new("x").expect("ok");
    let _text = format!("{password:?}");
}
