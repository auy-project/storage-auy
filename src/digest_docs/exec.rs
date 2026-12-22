//! Execução de documentos: caminhos puros, `LibreOffice` isolado e validação PDF.

#![allow(
    clippy::redundant_pub_crate,
    clippy::excessive_nesting,
    clippy::too_many_lines,
    reason = "execução sequencial de receita com helpers privados do adaptador"
)]

use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_presentation::{
    BuiltOutput, DigestPlan, DigestWarning, DocumentFormat, DocumentSet, DocumentSourceFormat,
    MetadataHandling, PresentationMetadata, RecipeExecution, ValidationReport,
};
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

use super::sanitize::{self, LinkPolicy, SanitizedDocument};
use crate::digest_pdf_pages::pdf_page_count;

use super::tools::{
    SourceContent, effective_lang, effective_output_max, effective_title, enforce_doc_pages,
    enforce_output_size, enforce_pages, estimate_text_pages, run_libreoffice, validate_input,
    validate_pdf,
};
use super::{
    DocumentInputFormat, DocumentOutput, DocumentRecipe, PDF_FALLBACK_BYTES_PER_PAGE, ToolTarget,
    plan_variants, validate_recipe,
};

struct ExecCtx<'a> {
    worker: &'a DigestWorker,
    workspace: &'a Workspace,
    recipe: &'a DocumentRecipe,
    source: &'a SourceContent,
    pure_doc: Option<&'a SanitizedDocument>,
    prepared_pure: bool,
    limits: &'a DigestLimits,
    title: &'a str,
    language: &'a str,
    links: LinkPolicy,
}

struct OutputResult {
    bytes: Vec<u8>,
    pages: Option<u32>,
    page_estimated: bool,
}

struct ExecutionState {
    outputs: Vec<BuiltOutput>,
    formats: Vec<DocumentFormat>,
    pages: Option<u32>,
    total_bytes: u64,
    validation: ValidationReport,
    warnings: Vec<DigestWarning>,
    page_estimated: bool,
}

impl ExecutionState {
    fn new() -> Self {
        Self {
            outputs: Vec::new(),
            formats: Vec::new(),
            pages: None,
            total_bytes: 0,
            validation: ValidationReport::not_applicable(),
            warnings: Vec::new(),
            page_estimated: false,
        }
    }
}

/// Metadados determinísticos da receita de documentos.
pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &DocumentRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.docs.execute", {
        execute_inner(worker, recipe, plan, workspace).await
    })
}

async fn execute_inner(
    worker: &DigestWorker,
    recipe: &DocumentRecipe,
    plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    let limits = worker.config().limits();
    validate_recipe(recipe)?;
    if plan_variants(recipe, limits)? != *plan.planned() {
        return Err(DigestError::ConfigInvalid);
    }
    let max_input = recipe.max_bytes.min(limits.max_input_bytes());
    let source_bytes = workspace.read_input_limited(max_input)?;
    let source = validate_input(recipe.input_format, &source_bytes)?;
    let links = if recipe.sanitize_links {
        LinkPolicy::Keep
    } else {
        LinkPolicy::Strip
    };
    let title = effective_title(recipe);
    let language = effective_lang(recipe);
    let external_outputs = recipe
        .outputs
        .iter()
        .any(|output| output.tool_target().is_some());
    let pure_doc = if recipe.input_format.external() {
        None
    } else {
        Some(build_pure_doc(&source, recipe.input_format, links)?)
    };
    let prepared_pure = external_outputs && !recipe.input_format.external();
    if prepared_pure {
        let Some(doc) = pure_doc.as_ref() else {
            return Err(DigestError::InputInvalid);
        };
        let html = sanitize::render_document(doc, title, language);
        workspace
            .write_output("input.bin", html.as_bytes())
            .map_err(DigestError::io)?;
    }
    let ctx = ExecCtx {
        worker,
        workspace,
        recipe,
        source: &source,
        pure_doc: pure_doc.as_ref(),
        prepared_pure,
        limits,
        title,
        language,
        links,
    };
    let mut state = ExecutionState::new();
    let mut lo_html: Option<String> = None;
    for output in &recipe.outputs {
        let result = produce_output(&ctx, output, &mut lo_html).await?;
        let size = enforce_output_size(result.bytes.len(), recipe, limits)?;
        state.total_bytes = state
            .total_bytes
            .checked_add(size)
            .ok_or(DigestError::LimitExceeded)?;
        if state.total_bytes > limits.max_total_output_bytes() {
            return Err(DigestError::LimitExceeded);
        }
        workspace
            .write_output(output.file_name(), &result.bytes)
            .map_err(DigestError::io)?;
        if let DocumentOutput::Pdf(profile) = output {
            validate_pdf(worker, workspace, *profile, &mut state.validation).await?;
        }
        if let Some(pages) = result.pages {
            state.pages = Some(state.pages.map_or(pages, |old| old.max(pages)));
        }
        if result.page_estimated {
            state.page_estimated = true;
        }
        state.formats.push(output.format());
        state.outputs.push(BuiltOutput {
            variant: output.variant().into(),
            extension: output.extension().into(),
            file_name: output.file_name().into(),
            media_type: output.media_type()?,
        });
    }
    if recipe.strip_metadata && external_outputs {
        state.warnings.push(DigestWarning {
            code: "digest.metadata_strip_best_effort",
        });
    }
    if state.page_estimated {
        state.warnings.push(DigestWarning {
            code: "digest.page_count_estimated",
        });
    }
    let (metadata_title, metadata_language) = if recipe.strip_metadata {
        (None, None)
    } else {
        (recipe.title.clone(), recipe.language.clone())
    };
    let metadata_handling = if recipe.strip_metadata {
        if external_outputs {
            MetadataHandling::BestEffort
        } else {
            MetadataHandling::Stripped
        }
    } else {
        MetadataHandling::Preserved
    };
    let pdf_profile = recipe.outputs.iter().find_map(|output| match output {
        DocumentOutput::Pdf(profile) => Some(profile.as_str().into()),
        _ => None,
    });
    Ok(RecipeExecution {
        outputs: state.outputs,
        presentation: PresentationMetadata::Document(DocumentSet {
            source_format: source_format(recipe.input_format),
            title: metadata_title,
            language: metadata_language,
            page_count: state.pages,
            pdf_profile,
            metadata_handling,
            formats: state.formats,
        }),
        validation: state.validation,
        warnings: state.warnings,
    })
}

fn source_format(format: DocumentInputFormat) -> DocumentSourceFormat {
    match format {
        DocumentInputFormat::Docx => DocumentSourceFormat::Docx,
        DocumentInputFormat::Odt => DocumentSourceFormat::Odt,
        DocumentInputFormat::Rtf => DocumentSourceFormat::Rtf,
        DocumentInputFormat::Txt => DocumentSourceFormat::Txt,
        DocumentInputFormat::Markdown => DocumentSourceFormat::Markdown,
        DocumentInputFormat::Epub => DocumentSourceFormat::Epub,
        DocumentInputFormat::Html => DocumentSourceFormat::Html,
    }
}

fn build_pure_doc(
    source: &SourceContent,
    format: DocumentInputFormat,
    links: LinkPolicy,
) -> Result<SanitizedDocument, DigestError> {
    let SourceContent::Text(text) = source else {
        return Err(DigestError::InputInvalid);
    };
    match format {
        DocumentInputFormat::Txt => Ok(sanitize::text_to_html(text)),
        DocumentInputFormat::Markdown => Ok(sanitize::markdown_to_html(text, links)),
        DocumentInputFormat::Html => Ok(sanitize::sanitize_html(text, links)),
        _ => Err(DigestError::InputInvalid),
    }
}

async fn produce_output(
    ctx: &ExecCtx<'_>,
    output: &DocumentOutput,
    lo_html: &mut Option<String>,
) -> Result<OutputResult, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.docs.output", {
        produce_output_inner(ctx, output, lo_html).await
    })
}

async fn produce_output_inner(
    ctx: &ExecCtx<'_>,
    output: &DocumentOutput,
    lo_html: &mut Option<String>,
) -> Result<OutputResult, DigestError> {
    match output {
        DocumentOutput::Markdown => produce_markdown(ctx, lo_html).await,
        DocumentOutput::Html => produce_html(ctx, lo_html).await,
        DocumentOutput::Pdf(_) => produce_pdf(ctx).await,
        DocumentOutput::Docx | DocumentOutput::Odt => produce_binary(ctx, output).await,
    }
}

async fn produce_markdown(
    ctx: &ExecCtx<'_>,
    lo_html: &mut Option<String>,
) -> Result<OutputResult, DigestError> {
    let text = match (&ctx.source, ctx.pure_doc) {
        (SourceContent::Text(raw), Some(_))
            if ctx.recipe.input_format == DocumentInputFormat::Html =>
        {
            sanitize::to_markdown(raw, ctx.links)
        }
        (_, Some(doc)) => sanitize::to_markdown(&doc.fragment, ctx.links),
        _ => {
            let html = load_external_html(ctx, lo_html).await?;
            sanitize::to_markdown(&html, ctx.links)
        }
    };
    let pages = estimate_text_pages(&text, ctx.recipe.max_pages)?;
    Ok(OutputResult {
        bytes: text.into_bytes(),
        pages: Some(pages),
        page_estimated: false,
    })
}

async fn produce_html(
    ctx: &ExecCtx<'_>,
    lo_html: &mut Option<String>,
) -> Result<OutputResult, DigestError> {
    if let Some(doc) = ctx.pure_doc {
        let pages = enforce_doc_pages(doc, ctx.recipe.max_pages)?;
        let html = sanitize::render_document(doc, ctx.title, ctx.language);
        return Ok(OutputResult {
            bytes: html.into_bytes(),
            pages: Some(pages),
            page_estimated: false,
        });
    }
    let raw = load_external_html(ctx, lo_html).await?;
    let doc = sanitize::sanitize_html(&raw, ctx.links);
    let pages = enforce_doc_pages(&doc, ctx.recipe.max_pages)?;
    let html = sanitize::render_document(&doc, ctx.title, ctx.language);
    Ok(OutputResult {
        bytes: html.into_bytes(),
        pages: Some(pages),
        page_estimated: false,
    })
}

async fn produce_pdf(ctx: &ExecCtx<'_>) -> Result<OutputResult, DigestError> {
    let max_bytes = effective_output_max(ctx.recipe, ctx.limits);
    let pdf = run_libreoffice(
        ctx.worker,
        ctx.workspace,
        ToolTarget::Pdf,
        ctx.tool_infilter(),
        max_bytes,
    )
    .await?;
    let (pages, page_estimated) = if let Some(found) = pdf_page_count(&pdf) {
        (enforce_pages(found, ctx.recipe.max_pages)?, false)
    } else {
        let len = u64::try_from(pdf.len()).map_err(|_| DigestError::LimitExceeded)?;
        let estimated = u32::try_from(len.div_ceil(PDF_FALLBACK_BYTES_PER_PAGE).max(1))
            .map_err(|_| DigestError::LimitExceeded)?;
        (enforce_pages(estimated, ctx.recipe.max_pages)?, true)
    };
    Ok(OutputResult {
        bytes: pdf,
        pages: Some(pages),
        page_estimated,
    })
}

async fn produce_binary(
    ctx: &ExecCtx<'_>,
    output: &DocumentOutput,
) -> Result<OutputResult, DigestError> {
    let target = output.tool_target().ok_or(DigestError::ConfigInvalid)?;
    let max_bytes = effective_output_max(ctx.recipe, ctx.limits);
    let bytes = run_libreoffice(
        ctx.worker,
        ctx.workspace,
        target,
        ctx.tool_infilter(),
        max_bytes,
    )
    .await?;
    Ok(OutputResult {
        bytes,
        pages: None,
        page_estimated: false,
    })
}

impl ExecCtx<'_> {
    fn tool_infilter(&self) -> Option<&'static str> {
        if self.prepared_pure {
            Some("HTML (StarWriter)")
        } else {
            self.recipe.input_format.librefilter()
        }
    }
}

async fn load_external_html(
    ctx: &ExecCtx<'_>,
    lo_html: &mut Option<String>,
) -> Result<String, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.docs.load_html", {
        load_external_html_inner(ctx, lo_html).await
    })
}

async fn load_external_html_inner(
    ctx: &ExecCtx<'_>,
    lo_html: &mut Option<String>,
) -> Result<String, DigestError> {
    if let Some(cached) = lo_html {
        return Ok(cached.clone());
    }
    let max_bytes = effective_output_max(ctx.recipe, ctx.limits);
    let bytes = run_libreoffice(
        ctx.worker,
        ctx.workspace,
        ToolTarget::Html,
        ctx.recipe.input_format.librefilter(),
        max_bytes,
    )
    .await?;
    let html = String::from_utf8(bytes).map_err(|_| DigestError::ToolFailed)?;
    *lo_html = Some(html.clone());
    Ok(html)
}
