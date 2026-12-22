//! Receita de código estático: texto UTF-8 escapado em HTML acessível, sem execução nem JS.
//!
//! O HTML é um derivado normal em quarentena. Todo dado dinâmico (título, código, classe de
//! linguagem e rótulo da região) passa pelo escape de `html-auy`; o restante é um esqueleto
//! estático com CSS fixo, sem `@import`, URL, script ou atributo de evento.

#![allow(
    clippy::redundant_pub_crate,
    reason = "adaptador é módulo privado com funções pub(crate) chamadas pelo despacho central"
)]

use std::borrow::Cow;
use std::str;

use html_auy::escape::{attr as escape_attr, text as escape_text};

use crate::contract::MediaType;
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{
    BuiltOutput, CodeSet, DigestPlan, PlanVariant, PresentationMetadata, RecipeExecution,
    ValidationReport,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

const RECIPE_ID: &str = "code";
const RECIPE_VERSION: u32 = 1;
const VARIANT: &str = "code";
const EXTENSION: &str = "html";
const FILE_NAME: &str = "code.html";
const MEDIA_TYPE: &str = "text/html";
const MAX_LANGUAGE_BYTES: usize = 32;
const MAX_TITLE_BYTES: usize = 256;

/// Receita explícita de código estático; todos os campos são públicos e sem `Default`.
///
/// O plano valida título, linguagem e limites antes de qualquer efeito. `wrap_long_lines = true`
/// usa `pre-wrap`; `false` mantém a linha e habilita rolagem horizontal na região focável.
#[allow(
    clippy::struct_excessive_bools,
    reason = "line_numbers e wrap_long_lines são políticas explícitas e independentes da receita"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeRecipe {
    /// Título opcional exibido e usado no nome acessível da região.
    pub title: Option<String>,
    /// Linguagem declarada pelo root; identificador ASCII desconhecido vira `text`.
    pub language: String,
    /// Se deve emitir uma coluna separada de números de linha (`aria-hidden`, sem cópia).
    pub line_numbers: bool,
    /// `true` quebra linhas longas (`pre-wrap`); `false` usa rolagem horizontal focável.
    pub wrap_long_lines: bool,
    /// Limite explícito de bytes de entrada; `None` usa o limite do worker.
    pub max_bytes: Option<u64>,
    /// Limite explícito de linhas de entrada; `None` não acrescenta teto de linhas.
    pub max_lines: Option<u32>,
}

impl CodeRecipe {
    /// Título opcional validado.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Linguagem canônica; `None` quando a declarada é inválida.
    #[must_use]
    pub fn canonical_language(&self) -> Option<&'static str> {
        self.resolved_language().ok()
    }

    /// Se a coluna de números de linha foi solicitada.
    #[must_use]
    pub const fn line_numbers(&self) -> bool {
        self.line_numbers
    }

    /// Política de linha longa (`true` quebra, `false` rola).
    #[must_use]
    pub const fn wrap_long_lines(&self) -> bool {
        self.wrap_long_lines
    }

    /// Limite explícito de bytes, quando presente.
    #[must_use]
    pub const fn max_bytes(&self) -> Option<u64> {
        self.max_bytes
    }

    /// Limite explícito de linhas, quando presente.
    #[must_use]
    pub const fn max_lines(&self) -> Option<u32> {
        self.max_lines
    }

    fn validate(&self) -> Result<&'static str, DigestError> {
        if let Some(title) = &self.title
            && (title.is_empty()
                || title.len() > MAX_TITLE_BYTES
                || title.chars().any(char::is_control))
        {
            return Err(DigestError::ConfigInvalid);
        }
        if self.max_bytes == Some(0) || self.max_lines == Some(0) {
            return Err(DigestError::ConfigInvalid);
        }
        self.resolved_language()
    }

    fn resolved_language(&self) -> Result<&'static str, DigestError> {
        normalize_language(&self.language)
    }
}

/// Metadados determinísticos da receita de código.
pub(crate) fn descriptor(recipe: &CodeRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.code.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &CodeRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.code.v1");
    fp.write_u32(u32::from(recipe.title.is_some()));
    if let Some(title) = &recipe.title {
        fp.write_str(title);
    }
    fp.write_str(&recipe.language);
    fp.write_u32(u32::from(recipe.line_numbers));
    fp.write_u32(u32::from(recipe.wrap_long_lines));
    fp.write_u32(u32::from(recipe.max_bytes.is_some()));
    if let Some(max_bytes) = recipe.max_bytes {
        fp.write_u64(max_bytes);
    }
    fp.write_u32(u32::from(recipe.max_lines.is_some()));
    if let Some(max_lines) = recipe.max_lines {
        fp.write_u32(max_lines);
    }
    RecipeDescriptor {
        id: RECIPE_ID,
        version: RECIPE_VERSION,
        spec: fp.finish(),
    }
}

/// Plano de uma única variante HTML estática.
pub(crate) fn plan_variants(
    recipe: &CodeRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.code.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &CodeRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    recipe.validate()?;
    if limits.max_outputs() < 1 {
        return Err(DigestError::LimitExceeded);
    }
    if recipe
        .max_bytes
        .is_some_and(|max_bytes| max_bytes > limits.max_input_bytes())
    {
        return Err(DigestError::ConfigInvalid);
    }
    Ok(vec![PlanVariant {
        variant: VARIANT.into(),
        extension: EXTENSION.into(),
        media_type: code_media_type()?,
    }])
}

/// Lê o texto, valida UTF-8/controles/limites e grava o HTML estático no workspace.
pub(crate) fn execute(
    worker: &DigestWorker,
    recipe: &CodeRecipe,
    _plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.code.execute", {
        execute_inner(worker, recipe, workspace)
    })
}

fn execute_inner(
    worker: &DigestWorker,
    recipe: &CodeRecipe,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    let language = recipe.validate()?;
    let limits = worker.config().limits();
    let bytes = workspace.read_input_limited(limits.max_input_bytes())?;
    let byte_len = u64::try_from(bytes.len()).map_err(|_| DigestError::LimitExceeded)?;
    let max_bytes = recipe.max_bytes.map_or_else(
        || limits.max_input_bytes(),
        |value| value.min(limits.max_input_bytes()),
    );
    if byte_len > max_bytes {
        return Err(DigestError::LimitExceeded);
    }
    let (normalized, line_count) = validate_text(&bytes, recipe)?;
    let html = render_html(recipe, language, normalized.as_ref(), line_count);
    let html_len = u64::try_from(html.len()).map_err(|_| DigestError::LimitExceeded)?;
    if html_len > limits.max_output_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    workspace
        .write_output(FILE_NAME, html.as_bytes())
        .map_err(DigestError::io)?;
    Ok(RecipeExecution {
        outputs: vec![BuiltOutput {
            variant: VARIANT.into(),
            extension: EXTENSION.into(),
            file_name: FILE_NAME.into(),
            media_type: code_media_type()?,
        }],
        presentation: PresentationMetadata::Code(CodeSet {
            title: recipe.title.clone().map(String::into_boxed_str),
            language: language.into(),
            line_count,
            truncated: false,
            variant: VARIANT.into(),
        }),
        validation: ValidationReport::unverified(
            "HTML estático sem validação independente de navegador/AT; escape e CSS não substituem revisão manual",
        ),
        warnings: Vec::new(),
    })
}

fn validate_text<'a>(
    bytes: &'a [u8],
    recipe: &CodeRecipe,
) -> Result<(Cow<'a, str>, u32), DigestError> {
    let source = str::from_utf8(bytes).map_err(|_| DigestError::UnsupportedInput)?;
    if source
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
    {
        return Err(DigestError::InputInvalid);
    }
    let normalized = normalize_newlines(source);
    let line_count =
        u32::try_from(normalized.lines().count()).map_err(|_| DigestError::LimitExceeded)?;
    if recipe
        .max_lines
        .is_some_and(|max_lines| line_count > max_lines)
    {
        return Err(DigestError::LimitExceeded);
    }
    Ok((normalized, line_count))
}

fn code_media_type() -> Result<MediaType, DigestError> {
    MediaType::try_new(MEDIA_TYPE).map_err(|_| DigestError::ConfigInvalid)
}

fn normalize_language(raw: &str) -> Result<&'static str, DigestError> {
    let valid = !raw.is_empty()
        && raw.len() <= MAX_LANGUAGE_BYTES
        && raw.is_ascii()
        && raw
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && raw.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'#' | b'-' | b'_' | b'.')
        });
    if !valid {
        return Err(DigestError::ConfigInvalid);
    }
    let lower = raw.to_ascii_lowercase();
    Ok(match lower.as_str() {
        "rs" | "rust" => "rust",
        "js" | "javascript" | "mjs" | "cjs" => "javascript",
        "ts" | "typescript" => "typescript",
        "py" | "python" => "python",
        "html" | "htm" => "html",
        "css" => "css",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        "sh" | "bash" | "shell" => "bash",
        "sql" => "sql",
        "c" => "c",
        "cpp" | "c++" => "cpp",
        "cs" | "c#" | "csharp" => "csharp",
        "go" | "golang" => "go",
        "java" => "java",
        "kt" | "kotlin" => "kotlin",
        "rb" | "ruby" => "ruby",
        "php" => "php",
        "xml" => "xml",
        "diff" | "patch" => "diff",
        _ => "text",
    })
}

fn normalize_newlines(source: &str) -> Cow<'_, str> {
    if !source.contains('\r') {
        return Cow::Borrowed(source);
    }
    Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
}

fn render_html(recipe: &CodeRecipe, language: &str, source: &str, line_count: u32) -> String {
    let title = recipe.title.as_deref();
    let mut html = String::with_capacity(
        source
            .len()
            .saturating_add(STYLE.len())
            .saturating_add(2048),
    );
    html.push_str("<!DOCTYPE html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    html.push_str("<title>");
    if let Some(title) = title {
        escape_text(&mut html, title);
    } else {
        html.push_str("Código");
    }
    html.push_str("</title><style>");
    html.push_str(STYLE);
    html.push_str("</style></head><body><main><article class=\"code-document\">");
    if let Some(title) = title {
        html.push_str("<h1>");
        escape_text(&mut html, title);
        html.push_str("</h1>");
    }
    let mut label = String::from("Código");
    if let Some(title) = title {
        label.push_str(": ");
        label.push_str(title);
    }
    html.push_str("<div class=\"code-scroll ");
    html.push_str(if recipe.wrap_long_lines {
        "code-wrap"
    } else {
        "code-scroll-x"
    });
    html.push_str("\" role=\"region\" tabindex=\"0\" aria-label=\"");
    escape_attr(&mut html, &label);
    html.push_str("\">");
    if recipe.line_numbers && line_count > 0 {
        render_gutter(&mut html, line_count);
    }
    html.push_str("<pre class=\"code-block\"><code class=\"language-");
    escape_attr(&mut html, language);
    html.push_str("\">");
    escape_text(&mut html, source);
    html.push_str("</code></pre></div></article></main></body></html>");
    html
}

fn render_gutter(html: &mut String, line_count: u32) {
    html.push_str("<div class=\"gutter\" aria-hidden=\"true\">");
    for line in 1..=line_count {
        let separator = match line {
            1 => "",
            _ => "\n",
        };
        html.push_str(separator);
        html.push_str(&line.to_string());
    }
    html.push_str("</div>");
}

const STYLE: &str = r":root { color-scheme: light dark; --code-bg: #f6f8fa; --code-fg: #1f2328; --code-border: #6e7781; --code-gutter: #57606a; --code-focus: #0969da; }
@media (prefers-color-scheme: dark) { :root { --code-bg: #161b22; --code-fg: #e6edf3; --code-border: #6e7781; --code-gutter: #9198a1; --code-focus: #4493f8; } }
* { box-sizing: border-box; }
body { margin: 0 auto; padding: 1.5rem; max-width: 80rem; background: #ffffff; color: var(--code-fg); font-family: system-ui, sans-serif; line-height: 1.5; }
@media (prefers-color-scheme: dark) { body { background: #0d1117; } }
h1 { font-size: 1.25rem; overflow-wrap: anywhere; }
.code-scroll { display: flex; border: 1px solid var(--code-border); border-radius: 0.375rem; background: var(--code-bg); }
.code-scroll-x { overflow-x: auto; }
.code-scroll:focus-visible { outline: 2px solid var(--code-focus); outline-offset: 2px; }
.gutter { flex: 0 0 auto; padding: 0.75rem 0.5rem; border-right: 1px solid var(--code-border); color: var(--code-gutter); text-align: right; white-space: pre; font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.875rem; line-height: 1.5; user-select: none; -webkit-user-select: none; }
.code-block { flex: 1 1 auto; margin: 0; padding: 0.75rem 0.875rem; overflow: visible; color: var(--code-fg); background: transparent; font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.875rem; line-height: 1.5; tab-size: 4; }
.code-block code { white-space: inherit; }
.code-scroll-x .code-block { white-space: pre; }
.code-wrap .code-block { white-space: pre-wrap; overflow-wrap: anywhere; }
.tok-keyword { font-weight: 700; color: #8250df; }
.tok-string { font-style: italic; color: #0a3069; }
.tok-comment { font-style: italic; color: #57606a; }
@media (prefers-color-scheme: dark) { .tok-keyword { color: #d2a8ff; } .tok-string { color: #a5d6ff; } .tok-comment { color: #9198a1; } }
";
