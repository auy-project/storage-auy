//! Casos HTML/links do slice `digest-docs` (chamados por `tests/digest_docs.rs`).

#![allow(
    clippy::redundant_pub_crate,
    reason = "funções de caso compartilhadas apenas com o crate de teste pai"
)]

use std::net::TcpListener;

use storage_auy::{
    DigestError, DigestRecipe, DocumentInputFormat, DocumentOutput, PdfProfile,
    PresentationMetadata,
};

use super::support::{Env, digest_limits, html_recipe, recipe};

fn contains_forbidden_html(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "<script",
        "<style",
        "<iframe",
        "<object",
        "<embed",
        "<form",
        "<input",
        "<button",
        "<svg",
        "<math",
        "<img",
        "<link",
        "<base",
        "onerror",
        "onload",
        "onclick",
        "style=",
        "javascript:",
        "data:",
        "<div",
        "<span",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub(super) async fn docs_formats_allowlist_and_macro_policy() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let formats = [
        DocumentInputFormat::Docx,
        DocumentInputFormat::Odt,
        DocumentInputFormat::Rtf,
        DocumentInputFormat::Txt,
        DocumentInputFormat::Markdown,
        DocumentInputFormat::Epub,
        DocumentInputFormat::Html,
    ];
    let labels: Vec<&str> = formats.iter().map(|format| format.as_str()).collect();
    assert_eq!(
        labels,
        ["docx", "odt", "rtf", "txt", "markdown", "epub", "html"]
    );

    let all_outputs = vec![
        DocumentOutput::Markdown,
        DocumentOutput::Html,
        DocumentOutput::Pdf(PdfProfile::PdfA2b),
        DocumentOutput::Docx,
        DocumentOutput::Odt,
    ];
    let mut planned = recipe(DocumentInputFormat::Txt, all_outputs);
    let source = env.put_source("src/plan.txt", b"texto").await;
    let plan = worker
        .plan(&source, &DigestRecipe::Document(Box::new(planned.clone())))
        .expect("plano com todas as saídas");
    assert_eq!(plan.recipe_id(), "document");
    assert_eq!(plan.planned().len(), 5);
    assert_eq!(plan.planned()[2].media_type.as_str(), "application/pdf");

    planned.outputs.clear();
    assert!(matches!(
        worker.plan(&source, &DigestRecipe::Document(Box::new(planned.clone()))),
        Err(DigestError::ConfigInvalid)
    ));
    planned.outputs = vec![DocumentOutput::Html, DocumentOutput::Html];
    assert!(matches!(
        worker.plan(&source, &DigestRecipe::Document(Box::new(planned))),
        Err(DigestError::ConfigInvalid)
    ));

    let docx_macro = b"PK\x03\x04nome word/vbaProject.bin texto";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Docx, vec![DocumentOutput::Html]),
            "src/macro.docx",
            docx_macro,
        )
        .await
        .expect_err("macro DOCX rejeitada");
    assert_eq!(error.code(), "digest.input_invalid");
    let odt_macro = b"PK\x03\x04Basic/Standard/Module1.xml";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Odt, vec![DocumentOutput::Html]),
            "src/macro.odt",
            odt_macro,
        )
        .await
        .expect_err("macro ODT rejeitada");
    assert_eq!(error.code(), "digest.input_invalid");
    let epub_encrypted = b"PK\x03\x04META-INF/encryption.xml";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Epub, vec![DocumentOutput::Html]),
            "src/enc.epub",
            epub_encrypted,
        )
        .await
        .expect_err("EPUB cifrado rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let rtf_object = b"{\\rtf1\\ansi {\\object {\\objdata deadbeef}}}";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Rtf, vec![DocumentOutput::Html]),
            "src/obj.rtf",
            rtf_object,
        )
        .await
        .expect_err("RTF com objeto rejeitado");
    assert_eq!(error.code(), "digest.input_invalid");
    let valid_zip = b"PK\x03\x04sem macro";
    let error = env
        .run(
            &worker,
            recipe(DocumentInputFormat::Docx, vec![DocumentOutput::Html]),
            "src/ok.docx",
            valid_zip,
        )
        .await
        .expect_err("sem libreoffice não pode passar silenciosamente");
    assert_eq!(error.code(), "digest.config_invalid");
}

pub(super) async fn docs_html_sanitized_no_active_content() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let input = r#"<html><head><title>Pirata</title><style>body{background:url(http://x)}</style></head>
<body><script>alert(1)</script><iframe src="https://x"></iframe><object data="x"></object>
<embed src="x"><form><input name="x"><button>go</button></form><svg onload="x"></svg>
<math><mtext>m</mtext></math><meta http-equiv="refresh" content="0;url=http://x">
<link rel="stylesheet" href="http://x"><base href="https://x"><div onclick="x" style="color:red">texto</div>
<p>Seguro &amp; visível</p><a href="javascript:alert(1)">mau</a><img src="http://x/i.png" alt="x"></body></html>"#;
    let outcome = env
        .run(
            &worker,
            html_recipe(vec![DocumentOutput::Html]),
            "src/seguro.html",
            input.as_bytes(),
        )
        .await
        .expect("sanitização");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(!contains_forbidden_html(&html), "html ativo: {html}");
    assert_eq!(html.matches("<meta").count(), 1);
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(html.contains("texto"));
    assert!(html.contains("Seguro &amp; visível"));
    assert!(!html.to_ascii_lowercase().contains("pirata"));
    assert!(!html.contains("<title>Pirata</title>"));
}

pub(super) async fn docs_html_sanitizer_is_server_side_and_blocks_mxss() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let input = br#"<scr<script>ipt>alert(1)</script>
<!--<script>alert(2)</script>--><!-- --!><img src=x onerror=alert(3)>
<svg/onload=alert(4)><text>oculto</text></svg><math><mtext><script>alert(5)</script></mtext></math>
<a href="java&#115;cript:alert(6)">a1</a>
<a href="java%73cript:alert(7)">a2</a>
<a href="&#106;avascript:alert(8)">a3</a>
<a href="https://example.com/x" onmouseover="alert(9)">ok</a>
<p title="x&quot; onmouseover=&quot;alert(10)">t</p>
<img src="data:image/svg+xml;base64,PHN2Zz4=" alt="x">
<p>fim</p>"#;
    let outcome = env
        .run(
            &worker,
            html_recipe(vec![DocumentOutput::Html]),
            "src/mxss.html",
            input,
        )
        .await
        .expect("sanitização mxss");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    let lower = html.to_ascii_lowercase();
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("<svg"));
    assert!(!lower.contains("<math"));
    assert!(!lower.contains("<img"));
    assert!(!lower.contains("onerror=\""));
    assert!(!lower.contains(" onmouseover=\""));
    assert!(!lower.contains("javascript:"));
    assert!(!lower.contains("data:"));
    assert!(
        html.contains("href=\"https://example.com/x\" rel=\"noopener noreferrer\""),
        "html: {html}"
    );
    assert!(html.contains("<p>fim</p>"));
}

pub(super) async fn docs_html_has_title_lang_headings_and_alt_policy() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let mut selected = html_recipe(vec![DocumentOutput::Html]);
    selected.title = Some("Meu <Título> & Cia".into());
    selected.language = Some("pt-BR".into());
    let input = br#"<p>Corpo</p><img src="imagem.png" alt="imagem"><table><tr><th scope="col" colspan="2">A</th></tr><tr><td>B</td></tr></table>"#;
    let outcome = env
        .run(&worker, selected.clone(), "src/a11y.html", input)
        .await
        .expect("a11y");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<html lang=\"pt-br\">"));
    assert!(html.contains("<title>Meu &lt;Título&gt; &amp; Cia</title>"));
    assert!(html.contains("<h1>Meu &lt;Título&gt; &amp; Cia</h1>"));
    assert!(html.contains("<main>"));
    assert!(html.contains("<table>"));
    assert!(html.contains("<th scope=\"col\" colspan=\"2\">A</th>"));
    assert!(!html.contains("<img"));
    assert!(!html.contains("alt="));
    assert!(!html.contains("imagem"));

    let outcome = env
        .run(&worker, selected, "src/h1.html", b"<h1>Outro</h1><p>x</p>")
        .await
        .expect("h1 existente");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert_eq!(html.matches("<h1>").count(), 1);
    assert!(html.contains("<h1>Outro</h1>"));

    let mut stripped = html_recipe(vec![DocumentOutput::Html]);
    stripped.strip_metadata = true;
    let outcome = env
        .run(&worker, stripped, "src/strip.html", b"<p>x</p>")
        .await
        .expect("strip");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(html.contains("<html lang=\"und\">"));
    assert!(html.contains("<title>Document</title>"));
    assert!(matches!(
        outcome.presentation,
        PresentationMetadata::Document(_)
    ));
    if let PresentationMetadata::Document(set) = outcome.presentation {
        assert_eq!(set.source_format, storage_auy::DocumentSourceFormat::Html);
        assert_eq!(
            set.metadata_handling,
            storage_auy::MetadataHandling::Stripped
        );
        assert!(set.title.is_none());
        assert!(set.language.is_none());
        assert!(set.pdf_profile.is_none());
    }
}

pub(super) async fn docs_links_not_fetched_and_no_network() {
    let env = Env::new();
    let worker = env.worker(digest_limits(), Vec::new());
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let addr = listener.local_addr().expect("addr");
    let input = format!(
        r#"<a href="https://example.com/x">Externo</a><a href="javascript:alert(1)">Mau</a>
<img src="http://{addr}/i.png"><link rel="stylesheet" href="http://{addr}/x.css">
<iframe src="http://{addr}/frame"></iframe>"#
    );
    let outcome = env
        .run(
            &worker,
            html_recipe(vec![DocumentOutput::Html]),
            "src/links.html",
            input.as_bytes(),
        )
        .await
        .expect("links");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(html.contains("href=\"https://example.com/x\" rel=\"noopener noreferrer\""));
    assert!(html.contains("Externo"));
    assert!(!html.contains("javascript:"));
    assert!(!html.contains("<img"));
    assert!(!html.contains("<link"));
    assert!(!html.contains("<iframe"));
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );

    let mut stripped = html_recipe(vec![DocumentOutput::Html]);
    stripped.sanitize_links = false;
    let outcome = env
        .run(
            &worker,
            stripped,
            "src/nolinks.html",
            b"<p><a href=\"https://example.com\">Externo</a></p>",
        )
        .await
        .expect("sem links");
    let html = String::from_utf8(env.read_output(&outcome, "html").await).expect("utf8");
    assert!(!html.contains("<a"));
    assert!(!html.contains("href="));
    assert!(html.contains("Externo"));

    let tool_env = Env::new();
    let tools = vec![tool_env.fake_libreoffice()];
    let worker = tool_env.worker(digest_limits(), tools);
    let mut to_pdf = html_recipe(vec![DocumentOutput::Pdf(PdfProfile::PdfA2b)]);
    to_pdf.language = Some("pt-BR".into());
    let risky = b"<p>ok</p><script>alert(1)</script><img src=\"http://127.0.0.1:9/x\"><a href=\"https://example.com\">l</a>";
    let outcome = tool_env
        .run(&worker, to_pdf, "src/to-pdf.html", risky)
        .await
        .expect("pdf fake");
    let pdf = tool_env.read_output(&outcome, "pdf").await;
    let pdf_text = String::from_utf8_lossy(&pdf);
    assert!(pdf_text.starts_with("%PDF-1.7"));
    assert!(!pdf_text.contains("<script"));
    assert!(!pdf_text.contains("<img"));
    assert!(pdf_text.contains("<title>Título seguro</title>"));
    assert!(pdf_text.contains("href=\"https://example.com\" rel=\"noopener noreferrer\""));
}
