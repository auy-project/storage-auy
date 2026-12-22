//! Provas do slice 5.7: allowlist, sanitização server-side/mXSS, limites, PDF e quarentena.
#![cfg(all(feature = "digest-docs", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "testes de integração com backend em memória, fakes e sandbox real"
)]

#[path = "digest_docs/cases_a.rs"]
mod cases_a;
#[path = "digest_docs/cases_b.rs"]
mod cases_b;
#[path = "digest_docs/support.rs"]
mod support;

#[tokio::test]
async fn docs_formats_allowlist_and_macro_policy() {
    cases_a::docs_formats_allowlist_and_macro_policy().await;
}

#[tokio::test]
async fn docs_html_sanitized_no_active_content() {
    cases_a::docs_html_sanitized_no_active_content().await;
}

#[tokio::test]
async fn docs_html_sanitizer_is_server_side_and_blocks_mxss() {
    cases_a::docs_html_sanitizer_is_server_side_and_blocks_mxss().await;
}

#[tokio::test]
async fn docs_html_has_title_lang_headings_and_alt_policy() {
    cases_a::docs_html_has_title_lang_headings_and_alt_policy().await;
}

#[tokio::test]
async fn docs_links_not_fetched_and_no_network() {
    cases_a::docs_links_not_fetched_and_no_network().await;
}

#[tokio::test]
async fn docs_limits_size_pages_timeout() {
    cases_b::docs_limits_size_pages_timeout().await;
}

#[tokio::test]
async fn docs_encrypted_input_explicit_policy() {
    cases_b::docs_encrypted_input_explicit_policy().await;
}

#[tokio::test]
async fn docs_markdown_escapes_untrusted() {
    cases_b::docs_markdown_escapes_untrusted().await;
}

#[tokio::test]
async fn docs_outputs_quarantined() {
    cases_b::docs_outputs_quarantined().await;
}

#[tokio::test]
async fn docs_pdf_reuses_pdf_validation() {
    cases_b::docs_pdf_reuses_pdf_validation().await;
}
