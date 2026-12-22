//! Inspeção determinística de bytes PDF: cabeçalho, conteúdo ativo, metadados e argumentos.

use crate::contract::MediaType;
use crate::digest_error::DigestError;
use crate::digest_presentation::{ValidationReport, ValidationStatus};

use super::{INPUT_FILE, MAX_TEXT_MARKER_BYTES, MEDIA_TYPE_PDF, OUTPUT_ARG, PdfProfile, PdfRecipe};

pub(super) fn validation_error(error: DigestError) -> DigestError {
    match error {
        DigestError::ToolFailed => DigestError::ValidationFailed,
        other => other,
    }
}

pub(super) fn unverified_report(limitations: Vec<Box<str>>) -> ValidationReport {
    ValidationReport {
        status: ValidationStatus::Unverified,
        validator: None,
        validator_version: None,
        limitations,
    }
}

pub(super) fn profile_caveat(profile: PdfProfile) -> &'static str {
    if profile.is_accessible() {
        "validação automática verapdf não prova alt text, ordem de leitura ou revisão humana"
    } else {
        "conformidade PDF/A não prova acessibilidade (alt, idioma, ordem de leitura)"
    }
}

pub(super) fn proof_of_compliance(stdout: &[u8]) -> bool {
    contains_bytes(stdout, b"validationReport")
        && contains_bytes(stdout, b"isCompliant=\"true\"")
        && !contains_bytes(stdout, b"isCompliant=\"false\"")
}

pub(super) fn pdf_media_type() -> Result<MediaType, DigestError> {
    MediaType::try_new(MEDIA_TYPE_PDF).map_err(|_| DigestError::ConfigInvalid)
}

pub(super) fn gs_args(recipe: &PdfRecipe) -> Vec<&'static str> {
    let mut args = vec![
        "-dSAFER",
        "-dBATCH",
        "-dNOPAUSE",
        "-sDEVICE=pdfwrite",
        "-dDetectDuplicateImages=true",
        "-dPreserveMarkedContent=true",
        "-dPreserveEmbeddedFiles=false",
        "-dPreserveAnnots=false",
        "-dShowAcroForm=false",
        "-dShowAnnots=false",
    ];
    args.extend_from_slice(recipe.profile.gs_profile_args());
    args.push(OUTPUT_ARG);
    args.push(INPUT_FILE);
    args
}

pub(super) fn has_pdf_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
        || bytes
            .get(..bytes.len().min(1024))
            .is_some_and(|head| contains_bytes(head, b"%PDF-"))
}

pub(super) fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

pub(super) fn missing_accessibility(bytes: &[u8]) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !contains_bytes(bytes, b"/StructTreeRoot") {
        missing.push("estrutura (/StructTreeRoot)");
    }
    if !contains_bytes(bytes, b"/Lang") {
        missing.push("idioma (/Lang)");
    }
    if !contains_bytes(bytes, b"/Alt") {
        missing.push("texto alternativo (/Alt)");
    }
    missing
}

pub(super) fn has_active_content(bytes: &[u8]) -> bool {
    const MARKERS: &[&[u8]] = &[
        b"/JavaScript",
        b"/JS",
        b"/Launch",
        b"/EmbeddedFile",
        b"/AcroForm",
        b"/XFA",
        b"/SubmitForm",
        b"/ImportData",
        b"/GoToR",
        b"/RichMedia",
    ];
    MARKERS.iter().any(|marker| contains_bytes(bytes, marker))
}

pub(super) fn extract_pdf_text(bytes: &[u8], key: &[u8]) -> Option<Box<str>> {
    if key.is_empty() {
        return None;
    }
    for (offset, window) in bytes.windows(key.len()).enumerate() {
        if window != key {
            continue;
        }
        let after = offset.saturating_add(key.len());
        if !is_pdf_space(bytes.get(after)) {
            continue;
        }
        let mut pos = after;
        while is_pdf_space(bytes.get(pos)) {
            pos = pos.saturating_add(1);
        }
        if let Some(text) = parse_pdf_string(bytes, pos) {
            return Some(text);
        }
    }
    None
}

fn parse_pdf_string(bytes: &[u8], start: usize) -> Option<Box<str>> {
    if bytes.get(start) != Some(&b'(') {
        return None;
    }
    let mut pos = start.saturating_add(1);
    let mut text = String::new();
    while let Some(&byte) = bytes.get(pos) {
        if byte == b')' {
            return (!text.is_empty())
                .then_some(text)
                .map(String::into_boxed_str);
        }
        if !(0x20..=0x7e).contains(&byte) || text.len() >= MAX_TEXT_MARKER_BYTES {
            return None;
        }
        text.push(char::from(byte));
        pos = pos.saturating_add(1);
    }
    None
}

fn is_pdf_space(byte: Option<&u8>) -> bool {
    byte.is_some_and(|value| matches!(value, b' ' | b'\t' | b'\r' | b'\n'))
}
