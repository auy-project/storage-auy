//! Ferramentas isoladas, validação PDF, entrada allowlist e limites de documentos.

#![allow(
    clippy::redundant_pub_crate,
    clippy::excessive_nesting,
    reason = "helpers privados de ferramenta e entrada com allowlist explícita"
)]

use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_pdf::PdfProfile;
use crate::digest_presentation::ValidationReport;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

use super::sanitize::SanitizedDocument;
use super::{CHARS_PER_PAGE, DocumentInputFormat, DocumentRecipe, ToolTarget};

pub(super) enum SourceContent {
    Text(String),
    Binary,
}

pub(super) async fn run_libreoffice(
    worker: &DigestWorker,
    workspace: &Workspace,
    target: ToolTarget,
    infilter: Option<&str>,
    max_bytes: u64,
) -> Result<Vec<u8>, DigestError> {
    ensure_out_dir(workspace)?;
    let infilter_arg = infilter.map(|value| format!("--infilter={value}"));
    let mut args: Vec<&str> = vec![
        "--headless",
        "--norestore",
        "--nolockcheck",
        "--nodefault",
        "--nofirststartwizard",
    ];
    if let Some(arg) = &infilter_arg {
        args.push(arg.as_str());
    }
    args.extend([
        "--convert-to",
        target.convert_spec(),
        "--outdir",
        "out",
        "input.bin",
    ]);
    worker.run_tool(workspace, "libreoffice", &args).await?;
    let mut file_name = String::from("input.");
    file_name.push_str(target.extension());
    let relative = format!("out/{file_name}");
    let size = workspace.relative_size(&relative)?;
    if size > max_bytes {
        return Err(DigestError::LimitExceeded);
    }
    if size == 0 {
        return Err(DigestError::ToolFailed);
    }
    workspace.read_relative_limited(&relative, max_bytes)
}

pub(super) fn ensure_out_dir(workspace: &Workspace) -> Result<(), DigestError> {
    workspace.ensure_dir("out")
}

pub(super) async fn validate_pdf(
    worker: &DigestWorker,
    workspace: &Workspace,
    profile: PdfProfile,
    validation: &mut ValidationReport,
) -> Result<(), DigestError> {
    if let Some(tool) = worker.config().tool("verapdf") {
        let version = tool.version().to_string();
        let flavour = verapdf_flavour(profile)?;
        match worker
            .run_tool(
                workspace,
                "verapdf",
                &["--flavour", flavour, "document.pdf"],
            )
            .await
        {
            Ok(output) => {
                if output.truncated {
                    return Err(DigestError::ValidationFailed);
                }
                let mut report = ValidationReport::validated("verapdf", &version);
                report.limitations.push(
                    "PDF profile validation does not prove title, language, reading order or alt text"
                        .into(),
                );
                *validation = report;
            }
            Err(DigestError::ToolFailed) => return Err(DigestError::ValidationFailed),
            Err(error) => return Err(error),
        }
        return Ok(());
    }
    let mut report = ValidationReport::unverified("PDF profile unverified: configure role verapdf");
    report
        .limitations
        .push("conversion does not prove PDF accessibility or archival conformance".into());
    *validation = report;
    Ok(())
}

fn verapdf_flavour(profile: PdfProfile) -> Result<&'static str, DigestError> {
    match profile.as_str() {
        "pdfa-2b" => Ok("2b"),
        "pdfa-3b" => Ok("3b"),
        "pdf-ua-1" => Ok("ua1"),
        "pdf-ua-2" => Ok("ua2"),
        _ => Err(DigestError::ConfigInvalid),
    }
}

pub(super) fn validate_input(
    format: DocumentInputFormat,
    bytes: &[u8],
) -> Result<SourceContent, DigestError> {
    match format {
        DocumentInputFormat::Txt | DocumentInputFormat::Markdown | DocumentInputFormat::Html => {
            validate_text(bytes).map(SourceContent::Text)
        }
        DocumentInputFormat::Docx | DocumentInputFormat::Odt | DocumentInputFormat::Epub => {
            if !bytes.starts_with(b"PK\x03\x04") {
                return Err(DigestError::InputInvalid);
            }
            if contains_ci(bytes, b"vbaproject")
                || contains_ci(bytes, b"vbadata")
                || contains_ci(bytes, b"encryption.xml")
                || contains_ci(bytes, b"rights.xml")
            {
                return Err(DigestError::InputInvalid);
            }
            if format == DocumentInputFormat::Odt
                && (contains_ci(bytes, b"basic/") || contains_ci(bytes, b"scripts/"))
            {
                return Err(DigestError::InputInvalid);
            }
            Ok(SourceContent::Binary)
        }
        DocumentInputFormat::Rtf => {
            let stripped = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            if !stripped.starts_with(b"{\\rtf") {
                return Err(DigestError::InputInvalid);
            }
            if contains_ci(stripped, b"\\objdata") || contains_ci(stripped, b"\\object") {
                return Err(DigestError::InputInvalid);
            }
            Ok(SourceContent::Binary)
        }
    }
}

pub(super) fn validate_text(bytes: &[u8]) -> Result<String, DigestError> {
    let text = std::str::from_utf8(bytes).map_err(|_| DigestError::InputInvalid)?;
    if text
        .chars()
        .any(|ch| ch == '\0' || (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')))
    {
        return Err(DigestError::InputInvalid);
    }
    Ok(text.to_string())
}

pub(super) fn contains_ci(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

pub(super) fn effective_title(recipe: &DocumentRecipe) -> &str {
    if recipe.strip_metadata {
        return "Document";
    }
    recipe.title.as_deref().unwrap_or("Document")
}

pub(super) fn effective_lang(recipe: &DocumentRecipe) -> &str {
    if recipe.strip_metadata {
        return "und";
    }
    recipe.language.as_deref().unwrap_or("und")
}

pub(super) fn effective_output_max(recipe: &DocumentRecipe, limits: &DigestLimits) -> u64 {
    recipe.max_bytes.min(limits.max_output_bytes())
}

pub(super) fn enforce_output_size(
    len: usize,
    recipe: &DocumentRecipe,
    limits: &DigestLimits,
) -> Result<u64, DigestError> {
    let size = u64::try_from(len).map_err(|_| DigestError::LimitExceeded)?;
    if size > effective_output_max(recipe, limits) {
        return Err(DigestError::LimitExceeded);
    }
    Ok(size)
}

pub(super) fn enforce_pages(pages: u32, max_pages: u32) -> Result<u32, DigestError> {
    if pages > max_pages {
        return Err(DigestError::LimitExceeded);
    }
    Ok(pages.max(1))
}

pub(super) fn estimate_text_pages(text: &str, max_pages: u32) -> Result<u32, DigestError> {
    let chars = u64::try_from(text.chars().count()).map_err(|_| DigestError::LimitExceeded)?;
    let pages = u32::try_from(chars.div_ceil(CHARS_PER_PAGE).max(1))
        .map_err(|_| DigestError::LimitExceeded)?;
    enforce_pages(pages, max_pages)
}

pub(super) fn enforce_doc_pages(
    doc: &SanitizedDocument,
    max_pages: u32,
) -> Result<u32, DigestError> {
    let pages = u32::try_from(doc.estimated_pages()).map_err(|_| DigestError::LimitExceeded)?;
    enforce_pages(pages, max_pages)
}

pub(super) fn pdf_page_count(bytes: &[u8]) -> Option<u32> {
    const TYPE_NEEDLE: &[u8] = b"/Type";
    const PAGE_NEEDLE: &[u8] = b"/Page";
    let mut count = 0_u32;
    let mut index = 0_usize;
    while let Some(slice) = bytes.get(index..) {
        let Some(offset) = slice
            .windows(TYPE_NEEDLE.len())
            .position(|window| window == TYPE_NEEDLE)
        else {
            break;
        };
        let mut probe = index
            .saturating_add(offset)
            .saturating_add(TYPE_NEEDLE.len());
        while matches!(bytes.get(probe), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            probe = probe.saturating_add(1);
        }
        let end = probe.saturating_add(PAGE_NEEDLE.len());
        if bytes.get(probe..end) == Some(PAGE_NEEDLE)
            && !bytes
                .get(end)
                .copied()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
        {
            count = count.saturating_add(1);
        }
        index = end.max(index.saturating_add(1));
    }
    (count > 0).then_some(count)
}
