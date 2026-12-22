//! Receita de documentos: entradas allowlist, HTML sanitizado server-side e conversão isolada.
//!
//! Caminhos puros (TXT/Markdown/HTML → Markdown/HTML) não usam ferramenta externa. PDF/DOCX/ODT
//! passam por `libreoffice` headless em sandbox sem rede; PDF só é anunciado como validado quando
//! o papel `verapdf` está configurado e aprova o artefato.

#![allow(
    clippy::excessive_nesting,
    clippy::redundant_pub_crate,
    clippy::too_many_lines,
    reason = "adaptador privado reexportado por digest; helpers internos e fluxo sequencial do contrato"
)]

use std::collections::BTreeSet;

use crate::contract::MediaType;
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_pdf::PdfProfile;
use crate::digest_presentation::{DocumentFormat, PlanVariant};
use crate::digest_recipe::RecipeDescriptor;

#[path = "digest_docs_sanitize.rs"]
mod sanitize;

mod exec;
mod tools;

pub(crate) use self::exec::execute;

const CHARS_PER_PAGE: u64 = 1800;
const PDF_FALLBACK_BYTES_PER_PAGE: u64 = 100_000;
const TITLE_MAX_CHARS: usize = 256;
const LANGUAGE_MAX_CHARS: usize = 35;

/// Formatos de entrada permitidos pela receita de documentos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentInputFormat {
    /// DOCX (OOXML sem macros).
    Docx,
    /// ODT (`OpenDocument` sem macros).
    Odt,
    /// RTF sem objetos embutidos.
    Rtf,
    /// Texto UTF-8.
    Txt,
    /// Markdown UTF-8; HTML cru é escapado.
    Markdown,
    /// EPUB sem cifra; convertido por ferramenta isolada.
    Epub,
    /// HTML UTF-8; sempre sanitizado antes de sair.
    Html,
}

impl DocumentInputFormat {
    /// Rótulo estável do formato.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Odt => "odt",
            Self::Rtf => "rtf",
            Self::Txt => "txt",
            Self::Markdown => "markdown",
            Self::Epub => "epub",
            Self::Html => "html",
        }
    }

    const fn external(self) -> bool {
        matches!(self, Self::Docx | Self::Odt | Self::Rtf | Self::Epub)
    }

    const fn librefilter(self) -> Option<&'static str> {
        match self {
            Self::Docx => Some("MS Word 2007 XML"),
            Self::Odt => Some("writer8"),
            Self::Rtf => Some("Rich Text Format"),
            _ => None,
        }
    }
}

/// Saídas declaradas pela receita de documentos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentOutput {
    /// Markdown com HTML cru escapado.
    Markdown,
    /// HTML estático sanitizado com título, idioma e headings.
    Html,
    /// PDF convertido; conformidade depende de validação independente.
    Pdf(PdfProfile),
    /// DOCX.
    Docx,
    /// ODT.
    Odt,
}

impl DocumentOutput {
    const fn variant(&self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Html => "html",
            Self::Pdf(_) => "pdf",
            Self::Docx => "docx",
            Self::Odt => "odt",
        }
    }

    const fn extension(&self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Pdf(_) => "pdf",
            Self::Docx => "docx",
            Self::Odt => "odt",
        }
    }

    const fn file_name(&self) -> &'static str {
        match self {
            Self::Markdown => "document.md",
            Self::Html => "document.html",
            Self::Pdf(_) => "document.pdf",
            Self::Docx => "document.docx",
            Self::Odt => "document.odt",
        }
    }

    const fn media_type_str(&self) -> &'static str {
        match self {
            Self::Markdown => "text/markdown",
            Self::Html => "text/html",
            Self::Pdf(_) => "application/pdf",
            Self::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Self::Odt => "application/vnd.oasis.opendocument.text",
        }
    }

    fn media_type(&self) -> Result<MediaType, DigestError> {
        MediaType::try_new(self.media_type_str()).map_err(|_| DigestError::ConfigInvalid)
    }

    fn fingerprint_label(&self) -> &'static str {
        match self {
            Self::Pdf(profile) => profile.as_str(),
            other => other.variant(),
        }
    }

    const fn format(&self) -> DocumentFormat {
        match self {
            Self::Markdown => DocumentFormat::Markdown,
            Self::Html => DocumentFormat::Html,
            Self::Pdf(_) => DocumentFormat::Pdf,
            Self::Docx => DocumentFormat::Docx,
            Self::Odt => DocumentFormat::Odt,
        }
    }

    const fn tool_target(&self) -> Option<ToolTarget> {
        match self {
            Self::Pdf(_) => Some(ToolTarget::Pdf),
            Self::Docx => Some(ToolTarget::Docx),
            Self::Odt => Some(ToolTarget::Odt),
            _ => None,
        }
    }
}

/// Receita explícita de documentos; sem `Default`, `from_env` ou fallback.
#[allow(
    clippy::struct_excessive_bools,
    reason = "flags públicas explícitas da receita (strip_metadata e sanitize_links)"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentRecipe {
    /// Formato declarado da entrada; o conteúdo é validado contra a allowlist.
    pub input_format: DocumentInputFormat,
    /// Saídas declaradas, não vazias e sem variantes duplicadas.
    pub outputs: Vec<DocumentOutput>,
    /// Título explícito; texto puro, nunca markup.
    pub title: Option<Box<str>>,
    /// Idioma BCP-47 simplificado explícito.
    pub language: Option<Box<str>>,
    /// Omite metadados na apresentação/defaults e marca conversão externa como best-effort.
    pub strip_metadata: bool,
    /// Mantém links com esquema seguro; `false` remove tags `a` preservando o texto.
    pub sanitize_links: bool,
    /// Teto explícito de páginas estimadas/observadas.
    pub max_pages: u32,
    /// Teto explícito de bytes da entrada e de cada saída.
    pub max_bytes: u64,
}

#[derive(Clone, Copy)]
enum ToolTarget {
    Html,
    Pdf,
    Docx,
    Odt,
}

impl ToolTarget {
    const fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Odt => "odt",
        }
    }

    const fn convert_spec(self) -> &'static str {
        match self {
            Self::Html => "html:HTML (StarWriter)",
            Self::Pdf => "pdf:writer_pdf_Export",
            Self::Docx => "docx:MS Word 2007 XML",
            Self::Odt => "odt:writer8",
        }
    }
}

pub(crate) fn descriptor(recipe: &DocumentRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.docs.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &DocumentRecipe) -> RecipeDescriptor {
    let mut fingerprint = Fingerprint::new("storage.digest.recipe.docs.v1");
    fingerprint.write_str(recipe.input_format.as_str());
    fingerprint.write_u64(u64::from(recipe.strip_metadata));
    fingerprint.write_u64(u64::from(recipe.sanitize_links));
    fingerprint.write_u32(recipe.max_pages);
    fingerprint.write_u64(recipe.max_bytes);
    write_optional(&mut fingerprint, recipe.title.as_deref());
    write_optional(&mut fingerprint, recipe.language.as_deref());
    let count = u64::try_from(recipe.outputs.len()).unwrap_or(u64::MAX);
    fingerprint.write_u64(count);
    for output in &recipe.outputs {
        fingerprint.write_str(output.variant());
        fingerprint.write_str(output.fingerprint_label());
    }
    RecipeDescriptor {
        id: "document",
        version: 1,
        spec: fingerprint.finish(),
    }
}

fn write_optional(fingerprint: &mut Fingerprint, value: Option<&str>) {
    if let Some(text) = value {
        fingerprint.write_u64(1);
        fingerprint.write_str(text);
    } else {
        fingerprint.write_u64(0);
    }
}

/// Planeja variantes declaradas; valida allowlist, unicidade e tetos.
pub(crate) fn plan_variants(
    recipe: &DocumentRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.docs.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &DocumentRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    validate_recipe(recipe)?;
    let count = u32::try_from(recipe.outputs.len()).map_err(|_| DigestError::LimitExceeded)?;
    if count > limits.max_outputs() {
        return Err(DigestError::LimitExceeded);
    }
    let mut planned = Vec::with_capacity(recipe.outputs.len());
    for output in &recipe.outputs {
        planned.push(PlanVariant {
            variant: output.variant().into(),
            extension: output.extension().into(),
            media_type: output.media_type()?,
        });
    }
    Ok(planned)
}

fn validate_recipe(recipe: &DocumentRecipe) -> Result<(), DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.docs.validate_recipe",
        { validate_recipe_inner(recipe) }
    )
}

fn validate_recipe_inner(recipe: &DocumentRecipe) -> Result<(), DigestError> {
    if recipe.outputs.is_empty() || recipe.max_pages == 0 || recipe.max_bytes == 0 {
        return Err(DigestError::ConfigInvalid);
    }
    if let Some(title) = &recipe.title
        && (title.is_empty()
            || title.chars().count() > TITLE_MAX_CHARS
            || title.chars().any(char::is_control))
    {
        return Err(DigestError::ConfigInvalid);
    }
    if let Some(language) = &recipe.language
        && !valid_lang(language)
    {
        return Err(DigestError::ConfigInvalid);
    }
    let mut seen = BTreeSet::new();
    for output in &recipe.outputs {
        if !seen.insert(output.variant()) {
            return Err(DigestError::ConfigInvalid);
        }
    }
    Ok(())
}

fn valid_lang(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= LANGUAGE_MAX_CHARS
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}
