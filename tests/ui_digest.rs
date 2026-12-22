//! Provas de compilação da superfície de digestão (pass e compile-fail).
#![cfg(feature = "digest")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness trybuild compila fixtures externas; o arquivo apenas dispara o teste"
)]

#[test]
fn ui_digest() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui_digest/pass/*.rs");
    cases.compile_fail("tests/ui_digest/fail/*.rs");
}
