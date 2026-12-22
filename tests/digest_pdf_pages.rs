//! Política de contagem de páginas PDF: tolerância, limitação honesta e falha fechada.
#![cfg(all(feature = "digest-pdf", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    dead_code,
    reason = "testes de integração com sandbox real e suporte compartilhado entre alvos"
)]

#[path = "digest_pdf/support.rs"]
mod support;

use storage_auy::{DigestError, PdfProfile, ValidationStatus};
use support::{FAKE_GS, base_pdf, document_set, fixture, recipe, run_recipe};

const FAKE_GS_NORMALIZES: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'GPL Ghostscript 10.07.1'
  exit 0
fi
if [ ! -f input.bin ]; then
  exit 9
fi
cat > out.pdf <<'PDF'
%PDF-1.7
1 0 obj << /Type /Catalog /Lang (pt-BR) /Title (Normalizado) >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R >> endobj
%%EOF
PDF
"#;

const FAKE_GS_NO_PAGES: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'GPL Ghostscript 10.07.1'
  exit 0
fi
printf '%%PDF-1.7\n1 0 obj << /Filter /FlateDecode >> stream\nx\nendstream\n%%%%EOF\n' > out.pdf
"#;

const FAKE_GS_FIVE_PAGES: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf '%s\n' 'GPL Ghostscript 10.07.1'
  exit 0
fi
cat > out.pdf <<'PDF'
%PDF-1.7
1 0 obj << /Type /Catalog >> endobj
2 0 obj << /Type /Pages /Count 5 >> endobj
3 0 obj << /Type /Page >> endobj
4 0 obj << /Type /Page >> endobj
5 0 obj << /Type /Page >> endobj
6 0 obj << /Type /Page >> endobj
7 0 obj << /Type /Page >> endobj
%%EOF
PDF
"#;

#[tokio::test]
async fn pdf_page_scan_tolerates_spacing_and_ignores_pages_and_lookalikes() {
    let input = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog >> endobj\n",
        "2 0 obj << /Type /Pages /Count 3 >> endobj\n",
        "3 0 obj << /Type /Page >> endobj\n",
        "4 0 obj << /Type/Page >> endobj\n",
        "5 0 obj << /Type\r\n/Page >> endobj\n",
        "6 0 obj << /Type /PageExtra >> endobj\n",
        "7 0 obj << /Type /Page2 >> endobj\n",
        "%%EOF\n"
    );
    let fx = fixture(input.as_bytes(), FAKE_GS, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .expect("pdf com três páginas observáveis");
    let set = document_set(&outcome).expect("DocumentSet");
    assert_eq!(set.page_count, Some(3));
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
}

#[tokio::test]
async fn pdf_unobservable_input_uses_output_count_and_records_limitation() {
    let compressed = b"%PDF-1.7\n1 0 obj << /Filter /FlateDecode >> stream\nx\nendstream\n%%EOF\n";
    let fx = fixture(compressed, FAKE_GS_NORMALIZES, None).await;
    let outcome = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .expect("saída normalizada observável");
    let set = document_set(&outcome).expect("DocumentSet");
    assert_eq!(set.page_count, Some(1));
    let joined = outcome
        .validation
        .limitations
        .iter()
        .map(Box::as_ref)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(joined.contains("não observada"), "{joined}");
}

#[tokio::test]
async fn pdf_unobservable_output_fails_closed_for_max_pages() {
    let fx = fixture(&base_pdf(""), FAKE_GS_NO_PAGES, None).await;
    let error = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .expect_err("contagem ausente na saída não pode passar");
    assert!(matches!(error, DigestError::LimitExceeded), "{error}");
}

#[tokio::test]
async fn pdf_output_over_max_pages_is_rejected() {
    let fx = fixture(&base_pdf(""), FAKE_GS_FIVE_PAGES, None).await;
    let error = run_recipe(&fx, recipe(PdfProfile::PdfA2b), false)
        .await
        .expect_err("saída com cinco páginas excede max_pages=4");
    assert!(matches!(error, DigestError::LimitExceeded), "{error}");
}
