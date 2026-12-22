//! Casos de limites, Markdown, saídas e validação PDF do slice `digest-docs`.

#![allow(
    clippy::redundant_pub_crate,
    reason = "funções de caso compartilhadas apenas com o crate de teste pai"
)]

use std::fs;
use std::time::Duration;

use storage_auy::{
    DigestJob, DigestRecipe, DocumentInputFormat, DocumentOutput, PdfProfile, PresentationMetadata,
    ValidationStatus,
};

use super::support::{
    Env, FAKE_LO_SLOW, FAKE_LO_VERSION, FAKE_VERAPDF_FAIL, FAKE_VERAPDF_PASS, FAKE_VERAPDF_VERSION,
    digest_limits, html_recipe, limits_with, recipe,
};

pub(super) async fn docs_limits_size_pages_timeout() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let mut small = recipe(DocumentInputFormat::Txt, vec![DocumentOutput::Html]);
    small.max_bytes = 16;
    let error = env
        .run(&worker, small, "src/big.txt", &[b'x'; 64])
        .await
        .expect_err("entrada acima de max_bytes");
    assert_eq!(error.code(), "digest.limit_exceeded");

    let tight_worker = env.worker(limits_with(32, 8, Duration::from_secs(10)), Vec::new());
    let error = env
        .run(
            &tight_worker,
            recipe(DocumentInputFormat::Txt, vec![DocumentOutput::Html]),
            "src/out.txt",
            &[b'y'; 64],
        )
        .await
        .expect_err("saída acima do limite do worker");
    assert_eq!(error.code(), "digest.limit_exceeded");

    let mut pages = recipe(DocumentInputFormat::Txt, vec![DocumentOutput::Html]);
    pages.max_pages = 1;
    let long = "a".repeat(4000);
    let error = env
        .run(&worker, pages, "src/pages.txt", long.as_bytes())
        .await
        .expect_err("páginas demais");
    assert_eq!(error.code(), "digest.limit_exceeded");

    let slow_env = Env::new();
    let slow_tool = slow_env.tool(
        "libreoffice",
        "fake-lo-slow",
        FAKE_LO_SLOW,
        FAKE_LO_VERSION,
        "-version",
        Duration::from_secs(1),
    );
    let worker = slow_env.worker(digest_limits(), vec![slow_tool]);
    let mut to_pdf = recipe(
        DocumentInputFormat::Txt,
        vec![DocumentOutput::Pdf(PdfProfile::PdfA2b)],
    );
    to_pdf.max_pages = 10;
    let error = slow_env
        .run(&worker, to_pdf, "src/slow.txt", b"texto")
        .await
        .expect_err("timeout de ferramenta");
    assert_eq!(error.code(), "digest.tool_timeout");
    let remaining = fs::read_dir(slow_env.workspace_root()).map_or(0, Iterator::count);
    assert_eq!(remaining, 0, "workspace temporário deve ser limpo");

    let no_tool_worker = slow_env.worker(digest_limits(), Vec::new());
    let error = slow_env
        .run(
            &no_tool_worker,
            recipe(
                DocumentInputFormat::Txt,
                vec![DocumentOutput::Pdf(PdfProfile::PdfA2b)],
            ),
            "src/missing.txt",
            b"texto",
        )
        .await
        .expect_err("ferramenta ausente");
    assert_eq!(error.code(), "digest.config_invalid");
}

pub(super) async fn docs_encrypted_input_explicit_policy() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let ole_encrypted = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1resto cifrado";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Docx, vec![DocumentOutput::Html]),
            "src/cifrado.docx",
            ole_encrypted,
        )
        .await
        .expect_err("DOCX cifrado/OLE rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let epub_rights = b"PK\x03\x04META-INF/rights.xml";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Epub, vec![DocumentOutput::Html]),
            "src/drm.epub",
            epub_rights,
        )
        .await
        .expect_err("EPUB DRM rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let invalid_utf8 = [0xff_u8, 0xfe, 0xfd];
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Txt, vec![DocumentOutput::Html]),
            "src/bin.txt",
            &invalid_utf8,
        )
        .await
        .expect_err("texto não UTF-8 rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let nul_html = b"<p>a\0b</p>";
    let error = env
        .run(
            &worker,
            html_recipe(vec![DocumentOutput::Html]),
            "src/nul.html",
            nul_html,
        )
        .await
        .expect_err("NUL rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let valid_zip = b"PK\x03\x04conteudo permitido";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Odt, vec![DocumentOutput::Html]),
            "src/ok.odt",
            valid_zip,
        )
        .await
        .expect_err("container válido sem ferramenta falha por config");
    assert_eq!(error.code(), "digest.config_invalid");
}

pub(super) async fn docs_markdown_escapes_untrusted() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let input = "# Título\n\n<script>alert(1)</script>\n\n[ok](https://example.com) [bad](javascript:alert(2))\n\n- item\n\n```\n<b>code</b>\n```\n";
    let outcome = env
        .run(
            &worker,
            recipe(
                DocumentInputFormat::Markdown,
                vec![DocumentOutput::Markdown, DocumentOutput::Html],
            ),
            "src/nota.md",
            input.as_bytes(),
        )
        .await
        .expect("markdown");
    let md = String::from_utf8(env.read_output(&outcome, "markdown").await).expect("utf8");
    assert!(!md.contains("<script"));
    assert!(!md.contains("javascript:"));
    assert!(md.contains("# Título"));
    assert!(md.contains("- item"));
    assert!(md.contains("[ok](https://example.com)"));
    assert!(md.contains("~~~"));
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(!html.contains("<script"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("<a href=\"https://example.com\" rel=\"noopener noreferrer\">ok</a>"));
    assert!(!html.contains("javascript:"));
    assert!(html.contains("<h1>Título</h1>"));
    assert!(html.contains("<ul>"));
    assert!(html.contains("<li>item</li>"));
    assert!(html.contains("<pre><code>"));

    let mut stripped = recipe(DocumentInputFormat::Markdown, vec![DocumentOutput::Html]);
    stripped.sanitize_links = false;
    let outcome = env
        .run(
            &worker,
            stripped,
            "src/nota2.md",
            b"[ok](https://example.com)",
        )
        .await
        .expect("sem links md");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(!html.contains("href="));
    assert!(html.contains("ok"));
}

pub(super) async fn docs_outputs_quarantined() {
    let env = Env::new();
    let tools = vec![env.fake_libreoffice()];
    let worker = env.worker(digest_limits(), tools);
    let outputs = vec![
        DocumentOutput::Markdown,
        DocumentOutput::Html,
        DocumentOutput::Pdf(PdfProfile::PdfA2b),
        DocumentOutput::Docx,
        DocumentOutput::Odt,
    ];
    let outcome = env
        .run(
            &worker,
            html_recipe(outputs),
            "src/segredo.html",
            b"<p>Documento</p>",
        )
        .await
        .expect("todas as saídas");
    assert_eq!(outcome.outputs.len(), 5);
    assert!(!outcome.idempotent);
    let variants: Vec<&str> = outcome.outputs.iter().map(|o| o.variant.as_ref()).collect();
    assert_eq!(variants, ["markdown", "html", "pdf", "docx", "odt"]);
    for output in &outcome.outputs {
        assert_eq!(output.state, storage_auy::ObjectState::Quarantined);
        assert!(output.path.as_str().starts_with("digest/"));
        assert!(output.path.as_str().contains("/document/"));
        assert!(!output.path.as_str().contains("segredo"));
    }
    let head = env
        .storage
        .head(&outcome.outputs[1].path)
        .await
        .expect("head html");
    assert_eq!(
        head.media_type.map(|m| m.as_str().to_string()),
        Some("text/html".to_string())
    );
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(matches!(
        outcome.presentation,
        PresentationMetadata::Document(_)
    ));
    if let PresentationMetadata::Document(set) = &outcome.presentation {
        assert_eq!(set.source_format, storage_auy::DocumentSourceFormat::Html);
        assert_eq!(
            set.metadata_handling,
            storage_auy::MetadataHandling::Preserved
        );
        assert_eq!(set.pdf_profile.as_deref(), Some("pdfa-2b"));
        assert_eq!(set.title.as_deref(), Some("Título seguro"));
        assert_eq!(set.language.as_deref(), Some("pt-BR"));
        assert_eq!(set.formats.len(), 5);
        assert!(set.page_count.is_some());
    }
    let md = String::from_utf8(env.read_output(&outcome, "markdown").await).expect("utf8");
    assert!(md.contains("Documento"));
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(html.contains("<p>Documento</p>"));

    let mut stripped_external = html_recipe(vec![DocumentOutput::Docx]);
    stripped_external.strip_metadata = true;
    let outcome = env
        .run(
            &worker,
            stripped_external,
            "src/segredo2.html",
            b"<p>Documento</p>",
        )
        .await
        .expect("strip externo");
    if let PresentationMetadata::Document(set) = &outcome.presentation {
        assert_eq!(set.source_format, storage_auy::DocumentSourceFormat::Html);
        assert_eq!(
            set.metadata_handling,
            storage_auy::MetadataHandling::BestEffort
        );
        assert!(set.title.is_none());
        assert!(set.language.is_none());
    }
}

pub(super) async fn docs_pdf_reuses_pdf_validation() {
    let env = Env::new();
    let tools = vec![env.fake_libreoffice(), env.fake_verapdf(FAKE_VERAPDF_PASS)];
    let worker = env.worker(digest_limits(), tools);
    let outcome = env
        .run(
            &worker,
            recipe(
                DocumentInputFormat::Txt,
                vec![DocumentOutput::Pdf(PdfProfile::PdfUa2)],
            ),
            "src/ua.txt",
            "texto acessível".as_bytes(),
        )
        .await
        .expect("pdf validado");
    assert_eq!(outcome.validation.status, ValidationStatus::Validated);
    assert_eq!(outcome.validation.validator.as_deref(), Some("verapdf"));
    assert_eq!(
        outcome.validation.validator_version.as_deref(),
        Some(FAKE_VERAPDF_VERSION)
    );
    assert!(!outcome.validation.limitations.is_empty());
    assert!(outcome.validation.is_certified());

    let fail_env = Env::new();
    let tools = vec![
        fail_env.fake_libreoffice(),
        fail_env.fake_verapdf(FAKE_VERAPDF_FAIL),
    ];
    let worker = fail_env.worker(digest_limits(), tools);
    let source = fail_env.put_source("src/fail.pdf.txt", b"texto").await;
    let selected = recipe(
        DocumentInputFormat::Txt,
        vec![DocumentOutput::Pdf(PdfProfile::PdfA3b)],
    );
    let digest_recipe = DigestRecipe::Document(Box::new(selected.clone()));
    let plan = worker.plan(&source, &digest_recipe).expect("plano");
    let output_path = plan.output_path("pdf", "pdf").expect("path");
    let error = worker
        .execute(DigestJob::new(source, digest_recipe))
        .await
        .expect_err("validação falha");
    assert_eq!(error.code(), "digest.validation_failed");
    assert!(matches!(
        fail_env.storage.head(&output_path).await,
        Err(storage_auy::Error::NotFound)
    ));

    let plain_env = Env::new();
    let tools = vec![plain_env.fake_libreoffice()];
    let worker = plain_env.worker(digest_limits(), tools);
    let outcome = plain_env
        .run(
            &worker,
            recipe(
                DocumentInputFormat::Txt,
                vec![DocumentOutput::Pdf(PdfProfile::PdfA2b)],
            ),
            "src/plain.txt",
            b"texto",
        )
        .await
        .expect("pdf sem validador");
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(!outcome.validation.is_certified());
    assert!(
        outcome
            .validation
            .limitations
            .iter()
            .any(|item| item.contains("verapdf"))
    );
    let pdf = plain_env.read_output(&outcome, "pdf").await;
    assert!(pdf.starts_with(b"%PDF-1.7"));
}
