//! Testes de contrato da receita de código estático (`digest-code`).
#![cfg(all(feature = "digest-code", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::indexing_slicing,
    reason = "testes determinísticos com backend em memória, entrada explícita e HTML fixo"
)]

use std::future::poll_fn;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use storage_auy::{
    Body, CodeRecipe, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestOutcome, DigestRecipe, DigestWorker, GetOptions, MediaType, MemoryBackend, Metadata,
    NetworkPolicy, ObjectPath, ObjectState, PresentationMetadata, PutOptions, SandboxConfig,
    SandboxConfigInput, Sha256, SourceRef, Storage, StorageLimits, StorageLimitsInput,
    ValidationStatus, WritePrecondition,
};

const STORAGE_MAX: u64 = 262_144;
const INPUT_MAX: u64 = 65_536;
const OUTPUT_MAX: u64 = 65_536;
const TOTAL_OUTPUT_MAX: u64 = 131_072;
const WORKSPACE_MAX: u64 = 131_072;

fn storage_limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: STORAGE_MAX,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 1000,
        max_token_bytes: 8192,
        max_ttl_seconds: 31_536_000,
    })
    .expect("limites de storage válidos")
}

fn digest_limits() -> DigestLimits {
    DigestLimits::new(DigestLimitsInput {
        max_input_bytes: INPUT_MAX,
        max_output_bytes: OUTPUT_MAX,
        max_total_output_bytes: TOTAL_OUTPUT_MAX,
        max_outputs: 4,
        max_workspace_bytes: WORKSPACE_MAX,
        max_depth: 4,
        max_timeout: Duration::from_secs(10),
    })
    .expect("limites de digestão válidos")
}

fn digest_config(workspace_root: &Path) -> DigestConfig {
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: Path::new("/usr/bin/bwrap").to_path_buf(),
        wrapper_sha256: Sha256::from_bytes([0; 32]),
        workspace_root: workspace_root.to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox explícito válido");
    DigestConfig::new(digest_limits(), sandbox, Vec::new()).expect("config válida")
}

fn recipe(language: &str) -> CodeRecipe {
    CodeRecipe {
        title: None,
        language: language.to_owned(),
        line_numbers: false,
        wrap_long_lines: false,
        max_bytes: None,
        max_lines: None,
    }
}

async fn drain(stream: &mut storage_auy::BodyStream<'_>) -> Vec<u8> {
    let mut bytes = Vec::new();
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        bytes.extend_from_slice(&item.expect("chunk de leitura válido"));
    }
    bytes
}

async fn run(
    input: &[u8],
    recipe: CodeRecipe,
) -> (Result<DigestOutcome, DigestError>, Option<String>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let config = digest_config(&temp.path().join("workspaces"));
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    let source_path = ObjectPath::parse("origem/arquivo-do-usuario.txt").expect("path");
    let media_type = MediaType::try_new("text/plain").expect("media type");
    let info = storage
        .put(
            source_path.clone(),
            Body::from_bytes(Bytes::copy_from_slice(input)),
            PutOptions {
                media_type: Some(media_type),
                metadata: Metadata::empty(),
                max_size: None,
                precondition: WritePrecondition::Unconditional,
                expected_size: Some(u64::try_from(input.len()).expect("len")),
                expected_digest: None,
            },
        )
        .await
        .expect("put da origem");
    let source = SourceRef::new(source_path, info.etag, info.size, info.digest);
    let result = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await;
    let html = match &result {
        Ok(outcome) => match outcome.outputs.first() {
            Some(output) => {
                let (_info, mut stream) = storage
                    .get(&output.path, GetOptions::full())
                    .await
                    .expect("get do derivado");
                let bytes = drain(&mut stream).await;
                Some(String::from_utf8(bytes).expect("HTML UTF-8"))
            }
            None => None,
        },
        Err(_) => None,
    };
    (result, html)
}

fn error_code(result: Result<DigestOutcome, DigestError>) -> &'static str {
    result.expect_err("erro esperado").code()
}

fn code_set(outcome: &DigestOutcome) -> Option<&storage_auy::CodeSet> {
    match &outcome.presentation {
        PresentationMetadata::Code(set) => Some(set),
        _ => None,
    }
}

fn assert_safe_tag(raw: &str) {
    let tag = raw.to_ascii_lowercase();
    assert!(!tag.starts_with("script"));
    assert!(!tag.starts_with("/script"));
    assert!(!tag.starts_with("iframe"));
    assert!(!tag.starts_with("img"));
    assert!(!tag.starts_with("object"));
    assert!(!tag.contains(" on"));
    assert!(!tag.contains("style="));
}

#[tokio::test]
async fn code_escapes_xss_payloads_in_static_html() {
    let mut code = recipe("html");
    code.title = Some("</title><script>alert('t')</script>".to_owned());
    let payload = concat!(
        "</code><script>alert(1)</script><img src=x onerror=alert(1)>",
        "<!-- fim & \"aspas\" 'simples' ação"
    );
    let (result, html) = run(payload.as_bytes(), code).await;
    let outcome = result.expect("execução válida");
    let html = html.expect("HTML gerado");
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
    assert!(!html.contains("<script"));
    assert!(html.contains("&lt;/code&gt;&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(html.contains("&lt;!-- fim &amp; &quot;aspas&quot; &#x27;simples&#x27; ação"));
    assert!(html.contains(
        "<title>&lt;/title&gt;&lt;script&gt;alert(&#x27;t&#x27;)&lt;/script&gt;</title>"
    ));
    assert!(
        html.contains("<h1>&lt;/title&gt;&lt;script&gt;alert(&#x27;t&#x27;)&lt;/script&gt;</h1>")
    );
}

#[tokio::test]
async fn code_unknown_language_is_plain_text() {
    let mut code = recipe("brainfuck-neutro");
    code.title = Some("Exemplo".to_owned());
    let (result, html) = run(b"+[-->++<]\n", code).await;
    let outcome = result.expect("execução válida");
    let html = html.expect("HTML gerado");
    let set = code_set(&outcome).expect("CodeSet");
    assert_eq!(set.language.as_ref(), "text");
    assert_eq!(set.variant.as_ref(), "code");
    assert_eq!(set.title.as_deref(), Some("Exemplo"));
    assert_eq!(set.line_count, 1);
    assert!(!set.truncated);
    assert!(html.contains("<code class=\"language-text\">"));
    assert!(!html.contains("language-brainfuck"));
    let mut mapped = recipe("rs");
    mapped.line_numbers = true;
    mapped.wrap_long_lines = true;
    assert_eq!(mapped.canonical_language(), Some("rust"));
}

#[tokio::test]
async fn code_limits_bytes_lines_and_control_chars() {
    let mut bytes_limited = recipe("text");
    bytes_limited.max_bytes = Some(4);
    let (too_many_bytes, _) = run(b"hello", bytes_limited).await;
    assert_eq!(error_code(too_many_bytes), "digest.limit_exceeded");

    let mut lines_limited = recipe("text");
    lines_limited.max_lines = Some(2);
    let (too_many_lines, _) = run(b"um\ndois\ntres", lines_limited).await;
    assert_eq!(error_code(too_many_lines), "digest.limit_exceeded");

    let (nul_input, _) = run(b"a\0b", recipe("text")).await;
    assert_eq!(error_code(nul_input), "digest.input_invalid");

    let (bell_input, _) = run(b"a\x07b", recipe("text")).await;
    assert_eq!(error_code(bell_input), "digest.input_invalid");

    let mut zero_bytes = recipe("text");
    zero_bytes.max_bytes = Some(0);
    let (zero_result, _) = run(b"a", zero_bytes).await;
    assert_eq!(error_code(zero_result), "digest.config_invalid");

    let mut above_worker = recipe("text");
    above_worker.max_bytes = Some(1_000_000);
    let (above_result, _) = run(b"a", above_worker).await;
    assert_eq!(error_code(above_result), "digest.config_invalid");

    let mut valid = recipe("text");
    valid.max_bytes = Some(16);
    valid.max_lines = Some(2);
    let (ok_result, html) = run(b"um\ndois\n", valid).await;
    assert!(ok_result.is_ok());
    assert!(html.expect("HTML").contains("um\ndois\n"));
}

#[tokio::test]
async fn code_output_has_no_script_or_event_attributes() {
    let payload = "<script>alert(1)</script><img src=x onerror=alert(1)><div onclick=\"x\">";
    let (result, html) = run(payload.as_bytes(), recipe("html")).await;
    assert!(result.is_ok());
    let html = html.expect("HTML gerado");
    html.split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
        .for_each(assert_safe_tag);
    assert!(!html.to_ascii_lowercase().contains("codemirror"));
}

#[tokio::test]
async fn code_no_external_css_import_or_url() {
    let (result, html) = run(b"fn main() {}\n", recipe("rust")).await;
    assert!(result.is_ok());
    let lower = html.expect("HTML gerado").to_ascii_lowercase();
    assert!(!lower.contains("@import"));
    assert!(!lower.contains("url("));
    assert!(!lower.contains("http://"));
    assert!(!lower.contains("https://"));
    assert!(!lower.contains("<link"));
    assert!(!lower.contains("src="));
    assert!(!lower.contains("href="));
    assert!(!lower.contains("@font-face"));
}

#[tokio::test]
async fn code_line_numbers_are_hidden_from_copy_and_at() {
    let mut with_numbers = recipe("rust");
    with_numbers.line_numbers = true;
    let source = "primeira\nsegunda\nterceira";
    let (result, html) = run(source.as_bytes(), with_numbers).await;
    let outcome = result.expect("execução válida");
    assert_eq!(code_set(&outcome).expect("CodeSet").line_count, 3);
    let html = html.expect("HTML gerado");
    assert!(html.contains(
        "<div class=\"gutter\" aria-hidden=\"true\">1\n2\n3</div><pre class=\"code-block\">"
    ));
    assert!(
        html.contains("<code class=\"language-rust\">primeira\nsegunda\nterceira</code></pre>")
    );
    assert!(html.contains("user-select: none;"));
    assert!(html.contains("-webkit-user-select: none;"));

    let (plain_result, plain_html) = run(source.as_bytes(), recipe("rust")).await;
    assert!(plain_result.is_ok());
    let plain_html = plain_html.expect("HTML gerado");
    assert!(!plain_html.contains("class=\"gutter\""));
    assert!(
        plain_html
            .contains("<code class=\"language-rust\">primeira\nsegunda\nterceira</code></pre>")
    );
}

#[tokio::test]
async fn code_long_lines_are_keyboard_scrollable_or_wrapped() {
    let long_line = "x".repeat(400);
    let (scroll_result, scroll_html) = run(long_line.as_bytes(), recipe("text")).await;
    assert!(scroll_result.is_ok());
    let scroll_html = scroll_html.expect("HTML gerado");
    assert!(scroll_html.contains("class=\"code-scroll code-scroll-x\""));
    assert!(scroll_html.contains("role=\"region\" tabindex=\"0\" aria-label=\"Código\""));
    assert!(scroll_html.contains("overflow-x: auto;"));
    assert!(scroll_html.contains("white-space: pre;"));

    let mut wrapped = recipe("text");
    wrapped.wrap_long_lines = true;
    let (wrap_result, wrap_html) = run(long_line.as_bytes(), wrapped).await;
    assert!(wrap_result.is_ok());
    let wrap_html = wrap_html.expect("HTML gerado");
    assert!(wrap_html.contains("class=\"code-scroll code-wrap\""));
    assert!(wrap_html.contains("role=\"region\" tabindex=\"0\""));
    assert!(wrap_html.contains("white-space: pre-wrap;"));
    assert!(wrap_html.contains("overflow-wrap: anywhere;"));
    assert!(wrap_html.contains(&long_line));
}

#[tokio::test]
async fn code_contrast_is_not_color_only() {
    let (result, html) = run(b"let x = 1;\n", recipe("rust")).await;
    assert!(result.is_ok());
    let html = html.expect("HTML gerado");
    assert!(html.contains(":root { color-scheme: light dark;"));
    assert!(html.contains("@media (prefers-color-scheme: dark)"));
    assert!(html.contains("--code-fg: #1f2328;"));
    assert!(html.contains("--code-fg: #e6edf3;"));
    assert!(html.contains(".code-scroll:focus-visible { outline: 2px solid"));
    assert!(html.contains(".tok-keyword { font-weight: 700;"));
    assert!(html.contains(".tok-string { font-style: italic;"));
    assert!(html.contains(".tok-comment { font-style: italic;"));
    assert!(html.contains("user-select: none;"));
    assert!(!html.contains("color: transparent"));
}

#[tokio::test]
async fn code_output_is_quarantined() {
    let (result, html) = run(b"fn main() {}\n", recipe("rust")).await;
    let outcome = result.expect("execução válida");
    assert!(html.is_some());
    assert_eq!(outcome.outputs.len(), 1);
    let output = outcome.outputs.first().expect("um derivado");
    assert_eq!(output.variant.as_ref(), "code");
    assert_eq!(output.media_type.as_str(), "text/html");
    assert_eq!(output.state, ObjectState::Quarantined);
    assert!(output.path.as_str().starts_with("digest/"));
    assert!(output.path.as_str().ends_with("/code/code.html"));
    assert!(!output.path.as_str().contains("arquivo-do-usuario"));
    let set = code_set(&outcome).expect("CodeSet");
    assert_eq!(set.variant.as_ref(), "code");
    assert_eq!(set.language.as_ref(), "rust");
    assert_eq!(outcome.validation.status, ValidationStatus::Unverified);
}

#[tokio::test]
async fn code_only_utf8_text_input_accepted() {
    let (invalid_utf8, _) = run(&[0xff, 0xfe, 0xfd], recipe("text")).await;
    assert_eq!(error_code(invalid_utf8), "digest.unsupported");

    let (truncated_utf8, _) = run(&[0xc3, 0x28], recipe("text")).await;
    assert_eq!(error_code(truncated_utf8), "digest.unsupported");

    let text = "let s = \"ação 🚀\";\n";
    let (valid, html) = run(text.as_bytes(), recipe("text")).await;
    assert!(valid.is_ok());
    let html = html.expect("HTML gerado");
    assert!(html.contains("<code class=\"language-text\">let s = &quot;ação 🚀&quot;;\n</code>"));
}
