//! Testes de aceite da receita `digest-sheets`: CSV, HTML acessível, limites, macros e quarentena.
#![cfg(all(feature = "digest-sheets", feature = "memory"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    reason = "testes de integração com fixtures determinísticas e backend em memória"
)]

use std::future::poll_fn;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use storage_auy::{
    Body, CsvPolicy, DigestConfig, DigestError, DigestJob, DigestLimits, DigestLimitsInput,
    DigestOutcome, DigestRecipe, DigestWorker, GetOptions, MemoryBackend, Metadata, NetworkPolicy,
    ObjectPath, ObjectState, PresentationMetadata, PutOptions, SandboxConfig, SandboxConfigInput,
    Sha256, SourceRef, SpreadsheetRecipe, Storage, StorageLimits, StorageLimitsInput, TableFormat,
    WritePrecondition,
};

const BASIC: &[u8] = include_bytes!("fixtures/sheets/basic.xlsx");
const MACRO: &[u8] = include_bytes!("fixtures/sheets/macro.xlsm");
const BASIC_ODS: &[u8] = include_bytes!("fixtures/sheets/basic.ods");
const MACRO_ODS: &[u8] = include_bytes!("fixtures/sheets/macro.ods");

fn storage_limits() -> StorageLimits {
    StorageLimits::new(StorageLimitsInput {
        max_object_size: 1_048_576,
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
        max_input_bytes: 1_048_576,
        max_output_bytes: 1_048_576,
        max_total_output_bytes: 2_097_152,
        max_outputs: 8,
        max_workspace_bytes: 2_097_152,
        max_depth: 1,
        max_timeout: Duration::from_secs(30),
    })
    .expect("limites de digestão válidos")
}

fn recipe() -> SpreadsheetRecipe {
    SpreadsheetRecipe {
        sheets: None,
        outputs: vec![TableFormat::Csv, TableFormat::Html],
        csv_policy: CsvPolicy::Preserve,
        caption: Some("Vendas & Cia".into()),
        language: "pt-BR".into(),
        max_sheets: 8,
        max_rows: 100,
        max_columns: 20,
        max_cells: 2_000,
        max_bytes: 200_000,
    }
}

fn with(outputs: &[TableFormat], sheets: Option<&[&str]>) -> SpreadsheetRecipe {
    let mut chosen = recipe();
    chosen.outputs = outputs.to_vec();
    chosen.sheets = sheets.map(|names| names.iter().map(|name| (*name).into()).collect());
    chosen
}

async fn run(
    recipe: SpreadsheetRecipe,
    fixture: &[u8],
) -> (Storage, Result<DigestOutcome, DigestError>) {
    let root = tempfile::tempdir().expect("tempdir");
    let storage = Storage::new(Arc::new(MemoryBackend::new()), storage_limits());
    let path = ObjectPath::parse("incoming/source.bin").expect("path");
    let info = storage
        .put(
            path.clone(),
            Body::from_bytes(Bytes::copy_from_slice(fixture)),
            PutOptions {
                media_type: None,
                metadata: Metadata::empty(),
                max_size: Some(1_048_576),
                precondition: WritePrecondition::Unconditional,
                expected_size: None,
                expected_digest: None,
            },
        )
        .await
        .expect("put origem");
    let source = SourceRef::new(path, info.etag, info.size, info.digest);
    let sandbox = SandboxConfig::new(SandboxConfigInput {
        wrapper: PathBuf::from("/usr/bin/bwrap"),
        wrapper_sha256: Sha256::from_bytes([0_u8; 32]),
        workspace_root: root.path().to_path_buf(),
        network: NetworkPolicy::Deny,
        extra_ro_binds: Vec::new(),
    })
    .expect("sandbox");
    let config = DigestConfig::new(digest_limits(), sandbox, Vec::new()).expect("config");
    let worker = DigestWorker::new(storage.clone(), config).expect("worker");
    let result = worker
        .execute(DigestJob::new(source, DigestRecipe::from(recipe)))
        .await;
    (storage, result)
}

async fn read_variant(storage: &Storage, outcome: &DigestOutcome, variant: &str) -> Vec<u8> {
    let output = outcome
        .outputs
        .iter()
        .find(|item| item.variant.as_ref() == variant)
        .expect("variante presente");
    let (_, mut stream) = storage
        .get(&output.path, GetOptions::full())
        .await
        .expect("get saída");
    let mut bytes = Vec::new();
    loop {
        let next = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .transpose()
            .expect("stream de saída");
        let Some(chunk) = next else {
            break;
        };
        bytes.extend_from_slice(&chunk);
    }
    bytes
}

fn table_sheets(outcome: &DigestOutcome) -> &[storage_auy::TableSheet] {
    let set = match &outcome.presentation {
        PresentationMetadata::Table(set) => Some(set),
        _ => None,
    };
    let Some(set) = set else {
        return &[];
    };
    &set.sheets
}

fn is_handler_attr(token: &str) -> bool {
    let name = token
        .split('=')
        .next()
        .unwrap_or(token)
        .trim_end_matches('/');
    name.to_ascii_lowercase().starts_with("on")
}

fn tag_has_handler(chunk: &str) -> bool {
    let Some(end) = chunk.find('>') else {
        return false;
    };
    let tag = &chunk[..end];
    let alpha = tag
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic());
    if !alpha {
        return false;
    }
    tag.split_whitespace().skip(1).any(is_handler_attr)
}

fn has_event_handler_attr(html: &str) -> bool {
    html.split('<').skip(1).any(tag_has_handler)
}

#[tokio::test]
async fn sheets_csv_per_sheet_utf8_rfc4180() {
    let chosen = with(&[TableFormat::Csv], None);
    let (storage, result) = run(chosen, BASIC).await;
    let outcome = result.expect("execução");
    assert_eq!(outcome.outputs.len(), 3);
    assert!(matches!(
        &outcome.presentation,
        PresentationMetadata::Table(set) if set.source_format == storage_auy::TableSourceFormat::Xlsx
    ));
    let sheets = table_sheets(&outcome);
    assert_eq!(sheets.len(), 3);
    assert_eq!(sheets[0].name.as_ref(), "Dados");
    assert_eq!(sheets[0].rows, 3);
    assert_eq!(sheets[0].columns, 5);
    assert_eq!(sheets[1].name.as_ref(), "Injecao");
    assert_eq!(sheets[1].rows, 7);
    assert_eq!(sheets[2].name.as_ref(), "Resumo");

    let csv0 = String::from_utf8(read_variant(&storage, &outcome, "csv-0").await).expect("utf-8");
    assert!(csv0.starts_with("Nome,Valor,Texto,Formula,Risco\r\n"));
    assert!(csv0.contains("Ana,10,\"Olá, mundo\",42,<script>alert(1)</script>"));
    assert!(csv0.contains("\"linha1\nlinha2 \"\"aspas\"\"\""));
    assert!(csv0.contains("Bé,20,"));
    assert!(csv0.contains("Caio,30,<b>bold</b>,7,=1+1"));
    assert_eq!(csv0.split("\r\n").count(), 4);
    let csv1 = String::from_utf8(read_variant(&storage, &outcome, "csv-1").await).expect("utf-8");
    assert!(csv1.starts_with("Caso,Valor\r\n"));
    let csv2 = String::from_utf8(read_variant(&storage, &outcome, "csv-2").await).expect("utf-8");
    assert_eq!(csv2, "Item,Total\r\nSoma,3");

    for output in &outcome.outputs {
        assert!(output.path.as_str().starts_with("digest/"));
        assert!(output.path.as_str().contains("/sheets/"));
        assert!(!output.path.as_str().contains("source.bin"));
        assert!(!output.path.as_str().contains("Dados"));
    }
}

#[tokio::test]
async fn sheets_html_table_semantics_and_escape() {
    let mut chosen = with(&[TableFormat::Html], Some(&["Dados"]));
    chosen.caption = Some("Vendas & Cia".into());
    let (storage, result) = run(chosen, BASIC).await;
    let outcome = result.expect("execução");
    let html = String::from_utf8(read_variant(&storage, &outcome, "html-0").await).expect("utf-8");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<html lang=\"pt-BR\">"));
    assert!(html.contains("<table><caption>Vendas &amp; Cia</caption>"));
    assert!(html.contains("<thead><tr><th scope=\"col\">Nome</th><th scope=\"col\">Valor</th>"));
    assert!(html.contains("<tbody><tr><th scope=\"row\">Ana</th><td>10</td>"));
    assert!(
        html.contains(
            "<td>Olá, mundo</td><td>42</td><td>&lt;script&gt;alert(1)&lt;/script&gt;</td>"
        )
    );
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(html.contains("&lt;b&gt;bold&lt;/b&gt;"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("<img"));
    assert!(!html.contains("<b>"));
    assert!(!has_event_handler_attr(&html));
    let sheets = table_sheets(&outcome);
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].variants.len(), 1);
    assert_eq!(sheets[0].variants[0].format, TableFormat::Html);
    assert_eq!(sheets[0].variants[0].rows, 3);
}

#[tokio::test]
async fn sheets_responsive_region_headers_and_accessible_labels() {
    let mut chosen = with(&[TableFormat::Html], Some(&["Dados"]));
    chosen.caption = Some("Vendas do mês".into());
    let (storage, result) = run(chosen, BASIC).await;
    let outcome = result.expect("execução");
    let html = String::from_utf8(read_variant(&storage, &outcome, "html-0").await).expect("utf-8");
    assert!(html.contains("role=\"region\""));
    assert!(html.contains("aria-labelledby=\"sheet-table-heading\""));
    assert!(html.contains("tabindex=\"0\""));
    assert!(html.contains("id=\"sheet-table-heading\""));
    assert!(html.contains("Vendas do mês</h2>"));
    assert!(html.contains("class=\"auy-sheet-region\""));
    assert!(html.contains("overflow-x:auto"));
    assert!(html.contains("container-type:inline-size"));
    assert!(html.contains("<th scope=\"col\">"));
    assert!(html.contains("<th scope=\"row\">"));
    assert!(html.contains("<thead>"));
    assert!(html.contains("<tbody>"));
    assert!(html.contains("<caption>Vendas do mês</caption>"));
    let label = html
        .split("aria-labelledby=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("aria-labelledby valor");
    assert!(html.contains(&format!("id=\"{label}\"")));
}

#[tokio::test]
async fn sheets_large_table_is_chunked_or_rejected() {
    let mut chosen = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    chosen.max_rows = 3;
    let (_, result) = run(chosen, BASIC).await;
    let error = result.expect_err("tabela grande deve ser rejeitada explicitamente");
    assert_eq!(error.code(), "digest.limit_exceeded");

    let mut bytes_limit = with(&[TableFormat::Csv], Some(&["Dados"]));
    bytes_limit.max_bytes = 16;
    let (_, result) = run(bytes_limit, BASIC).await;
    assert_eq!(
        result.expect_err("bytes excedidos").code(),
        "digest.limit_exceeded"
    );
}

#[tokio::test]
async fn sheets_macros_rejected() {
    let (_, result) = run(with(&[TableFormat::Csv], None), MACRO).await;
    let error = result.expect_err("xlsm com vbaProject deve ser rejeitado");
    assert_eq!(error.code(), "digest.unsupported");
    assert!(matches!(error, DigestError::UnsupportedInput));

    let (_, result) = run(
        with(&[TableFormat::Csv], None),
        &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0, 0, 0, 0],
    )
    .await;
    assert_eq!(
        result.expect_err("OLE2/XLS rejeitado").code(),
        "digest.unsupported"
    );

    let (_, result) = run(with(&[TableFormat::Html], None), MACRO_ODS).await;
    assert_eq!(
        result.expect_err("ODS com Basic/ rejeitado").code(),
        "digest.unsupported"
    );
}

#[tokio::test]
async fn sheets_ods_allowlist_and_csv() {
    let chosen = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    let (storage, result) = run(chosen, BASIC_ODS).await;
    let outcome = result.expect("ODS simples");
    assert!(matches!(
        &outcome.presentation,
        PresentationMetadata::Table(set) if set.source_format == storage_auy::TableSourceFormat::Ods
    ));
    let csv = String::from_utf8(read_variant(&storage, &outcome, "csv-0").await).expect("utf-8");
    assert_eq!(csv, "Nome,Valor\r\nAna,42\r\nBé,ok");
    let html = String::from_utf8(read_variant(&storage, &outcome, "html-0").await).expect("utf-8");
    assert!(html.contains("<th scope=\"col\">Nome</th>"));
    assert!(html.contains("<td>42</td>"));
    assert!(html.contains("Bé"));
}

#[tokio::test]
async fn sheets_formulas_not_evaluated() {
    let chosen = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    let (storage, result) = run(chosen, BASIC).await;
    let outcome = result.expect("execução");
    let csv = String::from_utf8(read_variant(&storage, &outcome, "csv-0").await).expect("utf-8");
    let html = String::from_utf8(read_variant(&storage, &outcome, "html-0").await).expect("utf-8");
    assert!(csv.contains("Ana,10,\"Olá, mundo\",42,"));
    assert!(csv.contains("cache"));
    assert!(!csv.contains("CONCAT("));
    assert!(!csv.contains("\"a\",\"b\""));
    assert!(html.contains("<td>42</td>"));
    assert!(html.contains("<td>cache</td>"));
    assert!(!html.contains("CONCAT("));
    assert!(!html.contains("<f>"));
}

#[tokio::test]
async fn sheets_limits_sheets_rows_cols_cells() {
    let expect_limit = |recipe: SpreadsheetRecipe| async move {
        let (_, result) = run(recipe, BASIC).await;
        assert_eq!(result.expect_err("limite").code(), "digest.limit_exceeded");
    };

    let mut by_sheets = recipe();
    by_sheets.max_sheets = 2;
    expect_limit(by_sheets).await;

    let mut explicit_sheets = with(
        &[TableFormat::Csv, TableFormat::Html],
        Some(&["Dados", "Resumo"]),
    );
    explicit_sheets.max_sheets = 1;
    let (_, result) = run(explicit_sheets, BASIC).await;
    assert_eq!(
        result.expect_err("abas explícitas").code(),
        "digest.limit_exceeded"
    );

    let mut by_rows = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    by_rows.max_rows = 3;
    expect_limit(by_rows).await;

    let mut by_columns = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    by_columns.max_columns = 4;
    expect_limit(by_columns).await;

    let mut by_cells = with(&[TableFormat::Csv, TableFormat::Html], Some(&["Dados"]));
    by_cells.max_cells = 19;
    expect_limit(by_cells).await;

    let missing = with(&[TableFormat::Csv, TableFormat::Html], Some(&["NãoExiste"]));
    let (_, result) = run(missing, BASIC).await;
    assert_eq!(
        result.expect_err("aba ausente").code(),
        "digest.input_invalid"
    );

    let duplicate = with(
        &[TableFormat::Csv, TableFormat::Html],
        Some(&["Dados", "Dados"]),
    );
    let (_, result) = run(duplicate, BASIC).await;
    assert_eq!(
        result.expect_err("aba duplicada").code(),
        "digest.config_invalid"
    );
}

#[tokio::test]
async fn sheets_csv_injection_policy_explicit() {
    let preserve = with(&[TableFormat::Csv], Some(&["Injecao"]));
    let (storage, result) = run(preserve, BASIC).await;
    let outcome = result.expect("execução");
    let csv = String::from_utf8(read_variant(&storage, &outcome, "csv-0").await).expect("utf-8");
    assert!(csv.contains("eq,=1+1\r\n"));
    assert!(csv.contains("plus,+cmd\r\n"));
    assert!(csv.contains("minus,-2\r\n"));
    assert!(csv.contains("at,@SUM(A1)\r\n"));
    assert!(csv.contains("tab,\tTab\r\n"));
    assert!(csv.contains("cr,\"\rCR\"\r\n"));
    assert!(csv.contains("safe,ok"));
    assert!(!csv.contains('\''));

    let mut escape = with(&[TableFormat::Csv], Some(&["Injecao"]));
    escape.csv_policy = CsvPolicy::EscapeFormula;
    let (storage, result) = run(escape, BASIC).await;
    let outcome = result.expect("execução");
    let csv = String::from_utf8(read_variant(&storage, &outcome, "csv-0").await).expect("utf-8");
    assert!(csv.contains("eq,'=1+1\r\n"));
    assert!(csv.contains("plus,'+cmd\r\n"));
    assert!(csv.contains("minus,'-2\r\n"));
    assert!(csv.contains("at,'@SUM(A1)\r\n"));
    assert!(csv.contains("tab,'\tTab\r\n"));
    assert!(csv.contains("cr,\"'\rCR\"\r\n"));
    assert!(csv.contains("safe,ok"));

    let mut html_policy = with(&[TableFormat::Html], Some(&["Dados"]));
    html_policy.csv_policy = CsvPolicy::EscapeFormula;
    let (storage, result) = run(html_policy, BASIC).await;
    let outcome = result.expect("execução");
    let html = String::from_utf8(read_variant(&storage, &outcome, "html-0").await).expect("utf-8");
    assert!(html.contains("<td>&lt;script&gt;alert(1)&lt;/script&gt;</td>"));
    assert!(html.contains("<td>=1+1</td>"));
    assert!(!html.contains("'=1+1"));
}

#[tokio::test]
async fn sheets_outputs_quarantined() {
    let (storage, result) = run(recipe(), BASIC).await;
    let outcome = result.expect("execução");
    assert_eq!(outcome.outputs.len(), 6);
    for output in &outcome.outputs {
        assert_eq!(output.state, ObjectState::Quarantined);
        assert!(output.path.as_str().starts_with("digest/"));
        assert!(!output.path.as_str().contains("basic"));
        assert!(!output.path.as_str().contains("Dados"));
        let info = storage.head(&output.path).await.expect("head saída");
        assert_eq!(info.state, ObjectState::Quarantined);
        assert_eq!(info.size, output.size);
        let media = output.media_type.as_str();
        assert!(media == "text/csv" || media == "text/html");
    }
    let html = read_variant(&storage, &outcome, "html-0").await;
    assert!(!html.is_empty());
    let sheets = table_sheets(&outcome);
    assert_eq!(sheets.len(), 3);
    assert!(sheets.iter().all(|sheet| sheet.variants.len() == 2));
}

#[tokio::test]
async fn sheets_html_uses_html_auy_without_active_content() {
    let chosen = with(&[TableFormat::Html], None);
    let (storage, result) = run(chosen.clone(), BASIC).await;
    let outcome = result.expect("execução");
    for index in 0..3 {
        let variant = format!("html-{index}");
        let html =
            String::from_utf8(read_variant(&storage, &outcome, &variant).await).expect("utf-8");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<table><caption>"));
        assert!(html.contains("<thead>"));
        assert!(html.contains("<th scope=\"col\">"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("<iframe"));
        assert!(!html.contains("<object"));
        assert!(!html.contains("<embed"));
        assert!(!html.contains("<style"));
        assert!(!html.contains("<link"));
        assert!(!has_event_handler_attr(&html));
    }
    let html0 = read_variant(&storage, &outcome, "html-0").await;
    let (storage2, result2) = run(chosen, BASIC).await;
    let outcome2 = result2.expect("segunda execução");
    let html0_again = read_variant(&storage2, &outcome2, "html-0").await;
    assert_eq!(html0, html0_again);
}
