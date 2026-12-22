//! Receita PDF explícita: perfis PDF/A e PDF/UA com sanitização e validação independente.

#![allow(
    clippy::redundant_pub_crate,
    reason = "adaptador é chamado por digest_recipe na crate a partir de módulo privado"
)]

use crate::contract::MediaType;
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_pdf_pages::pdf_page_count;
use crate::digest_presentation::{
    BuiltOutput, DigestPlan, DocumentFormat, DocumentSet, PlanVariant, PresentationMetadata,
    RecipeExecution, ValidationReport, ValidationStatus,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;
const INPUT_FILE: &str = "input.bin";
const OUTPUT_FILE: &str = "out.pdf";
const OUTPUT_ARG: &str = "-sOutputFile=out.pdf";
const MEDIA_TYPE_PDF: &str = "application/pdf";
const MAX_TEXT_MARKER_BYTES: usize = 64;

/// Perfil PDF alvo; escolha explícita do consumidor, sem valor implícito.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PdfProfile {
    /// PDF/A-2b (arquivamento, nível básico).
    PdfA2b,
    /// PDF/A-3b (arquivamento com anexos, nível básico).
    PdfA3b,
    /// PDF/UA-1 (acessibilidade universal baseada em PDF 1.7).
    PdfUa1,
    /// PDF/UA-2 (acessibilidade universal baseada em PDF 2.0).
    PdfUa2,
}

impl PdfProfile {
    /// Rótulo estável usado em plano, path e metadados.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PdfA2b => "pdfa-2b",
            Self::PdfA3b => "pdfa-3b",
            Self::PdfUa1 => "pdf-ua-1",
            Self::PdfUa2 => "pdf-ua-2",
        }
    }

    /// Se o perfil é de arquivamento PDF/A.
    #[must_use]
    pub const fn is_archival(self) -> bool {
        matches!(self, Self::PdfA2b | Self::PdfA3b)
    }

    /// Se o perfil é de acessibilidade PDF/UA.
    #[must_use]
    pub const fn is_accessible(self) -> bool {
        matches!(self, Self::PdfUa1 | Self::PdfUa2)
    }

    fn verapdf_flavour(self) -> &'static str {
        match self {
            Self::PdfA2b => "2b",
            Self::PdfA3b => "3b",
            Self::PdfUa1 => "ua1",
            Self::PdfUa2 => "ua2",
        }
    }

    fn gs_profile_args(self) -> &'static [&'static str] {
        match self {
            Self::PdfA2b => &[
                "-dPDFA=2",
                "-dPDFACompatibilityPolicy=1",
                "-dCompatibilityLevel=1.7",
            ],
            Self::PdfA3b => &[
                "-dPDFA=3",
                "-dPDFACompatibilityPolicy=1",
                "-dCompatibilityLevel=1.7",
            ],
            Self::PdfUa1 => &["-dCompatibilityLevel=1.7"],
            Self::PdfUa2 => &["-dCompatibilityLevel=2.0"],
        }
    }
}

/// Política explícita para entrada PDF cifrada; nunca há senha implícita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncryptedInputPolicy {
    /// Rejeita PDF com marcador `/Encrypt` antes de qualquer ferramenta.
    Reject,
    /// Aceita a entrada sem senha; não decripta silenciosamente e registra limitação.
    Allow,
}

impl EncryptedInputPolicy {
    const fn tag(self) -> &'static str {
        match self {
            Self::Reject => "reject",
            Self::Allow => "allow",
        }
    }
}

/// Receita PDF explícita; sem `Default`, sem fallback e sem senha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfRecipe {
    profile: PdfProfile,
    ocr: bool,
    encrypted_input_policy: EncryptedInputPolicy,
    max_pages: u32,
}

impl PdfRecipe {
    /// Política explícita que rejeita entrada cifrada.
    pub const ENCRYPTED_INPUT_REJECT: EncryptedInputPolicy = EncryptedInputPolicy::Reject;
    /// Política explícita que aceita entrada cifrada sem senha e marca limitação.
    pub const ENCRYPTED_INPUT_ALLOW: EncryptedInputPolicy = EncryptedInputPolicy::Allow;

    /// Constrói a receita validada; `remove_active_content` precisa ser `true`.
    /// # Errors
    /// Devolve [`DigestError::ConfigInvalid`] para sanitização desligada ou `max_pages` zero.
    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "contrato explícito exige ocr e remove_active_content nomeados na construção"
    )]
    pub fn new(
        profile: PdfProfile,
        ocr: bool,
        encrypted_input_policy: EncryptedInputPolicy,
        remove_active_content: bool,
        max_pages: u32,
    ) -> Result<Self, DigestError> {
        if !remove_active_content || max_pages == 0 {
            return Err(DigestError::ConfigInvalid);
        }
        Ok(Self {
            profile,
            ocr,
            encrypted_input_policy,
            max_pages,
        })
    }

    /// Perfil PDF alvo.
    #[must_use]
    pub const fn profile(&self) -> PdfProfile {
        self.profile
    }

    /// Se OCR foi pedido explicitamente pela receita.
    #[must_use]
    pub const fn ocr(&self) -> bool {
        self.ocr
    }

    /// Política explícita para entrada cifrada.
    #[must_use]
    pub const fn encrypted_input_policy(&self) -> EncryptedInputPolicy {
        self.encrypted_input_policy
    }

    /// Sanitização de conteúdo ativo é sempre exigida e aplicada.
    #[must_use]
    pub const fn remove_active_content(&self) -> bool {
        true
    }

    /// Teto explícito de páginas da receita.
    #[must_use]
    pub const fn max_pages(&self) -> u32 {
        self.max_pages
    }
}

pub(crate) fn descriptor(recipe: &PdfRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.pdf.v1");
    fp.write_str(recipe.profile.as_str());
    fp.write_u64(u64::from(recipe.ocr));
    fp.write_str(recipe.encrypted_input_policy.tag());
    fp.write_u64(u64::from(recipe.remove_active_content()));
    fp.write_u32(recipe.max_pages);
    RecipeDescriptor {
        id: "pdf",
        version: 1,
        spec: fp.finish(),
    }
}

pub(crate) fn plan_variants(
    recipe: &PdfRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    if recipe.max_pages == 0 || !recipe.remove_active_content() {
        return Err(DigestError::ConfigInvalid);
    }
    if limits.max_outputs() == 0 {
        return Err(DigestError::LimitExceeded);
    }
    Ok(vec![PlanVariant {
        variant: recipe.profile.as_str().into(),
        extension: "pdf".into(),
        media_type: pdf_media_type()?,
    }])
}

struct SourceScan {
    encrypted: bool,
    input_page_count: Option<u32>,
    missing_accessibility: Vec<&'static str>,
}

pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &PdfRecipe,
    _plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    if worker.config().tool("gs").is_none() {
        return Err(DigestError::ConfigInvalid);
    }
    if recipe.ocr {
        return Err(DigestError::UnsupportedInput);
    }
    let max_input = worker.config().limits().max_input_bytes();
    let bytes = workspace.read_input_limited(max_input)?;
    if !has_pdf_header(&bytes) {
        return Err(DigestError::InputInvalid);
    }
    let encrypted = contains_bytes(&bytes, b"/Encrypt");
    if encrypted && matches!(recipe.encrypted_input_policy, EncryptedInputPolicy::Reject) {
        return Err(DigestError::InputInvalid);
    }
    let input_page_count = pdf_page_count(&bytes);
    if input_page_count.is_some_and(|count| count > recipe.max_pages) {
        return Err(DigestError::LimitExceeded);
    }
    let scan = SourceScan {
        encrypted,
        input_page_count,
        missing_accessibility: missing_accessibility(&bytes),
    };
    let args = gs_args(recipe);
    worker.run_tool(workspace, "gs", &args).await?;
    if workspace.output_size(OUTPUT_FILE)? > worker.config().limits().max_output_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    let output = workspace.read_output(OUTPUT_FILE)?;
    if !output.starts_with(b"%PDF-") {
        return Err(DigestError::ToolFailed);
    }
    if has_active_content(&output) {
        return Err(DigestError::ValidationFailed);
    }
    let Some(page_count) = pdf_page_count(&output) else {
        return Err(DigestError::LimitExceeded);
    };
    if page_count > recipe.max_pages {
        return Err(DigestError::LimitExceeded);
    }
    let validation = validate(worker, recipe, workspace, &output, &scan).await?;
    let presentation = presentation_metadata(&output, page_count);
    Ok(RecipeExecution {
        outputs: vec![BuiltOutput {
            variant: recipe.profile.as_str().into(),
            extension: "pdf".into(),
            file_name: OUTPUT_FILE.into(),
            media_type: pdf_media_type()?,
        }],
        presentation,
        validation,
        warnings: Vec::new(),
    })
}

fn presentation_metadata(output: &[u8], page_count: u32) -> PresentationMetadata {
    PresentationMetadata::Document(DocumentSet {
        title: extract_pdf_text(output, b"/Title"),
        language: extract_pdf_text(output, b"/Lang"),
        page_count: Some(page_count),
        formats: vec![DocumentFormat::Pdf],
    })
}

async fn validate(
    worker: &DigestWorker,
    recipe: &PdfRecipe,
    workspace: &Workspace,
    output: &[u8],
    scan: &SourceScan,
) -> Result<ValidationReport, DigestError> {
    let mut limitations: Vec<Box<str>> = Vec::new();
    let mut missing = scan.missing_accessibility.clone();
    for label in missing_accessibility(output) {
        if !missing.contains(&label) {
            missing.push(label);
        }
    }
    let accessible_gap = recipe.profile.is_accessible() && !missing.is_empty();
    if scan.encrypted {
        limitations.push(
            "entrada criptografada sob política Allow: sem senha, sem decriptação silenciosa"
                .into(),
        );
    }
    if scan.input_page_count.is_none() {
        limitations
            .push("contagem de páginas da entrada não observada; teto conferido na saída".into());
    }
    if accessible_gap {
        limitations.push(
            format!(
                "PDF/UA sem prova de acessibilidade na entrada/saída: {}",
                missing.join(", ")
            )
            .into(),
        );
    }
    if scan.encrypted || accessible_gap {
        limitations.push("validação independente não executada".into());
        return Ok(unverified_report(limitations));
    }
    let Some(validator) = worker.config().tool("verapdf") else {
        limitations.push(
            "validador independente verapdf não configurado; conformidade não certificada".into(),
        );
        return Ok(unverified_report(limitations));
    };
    let validator_version = validator.version().to_owned();
    let flavour = recipe.profile.verapdf_flavour();
    let args = ["--format", "xml", "--flavour", flavour, OUTPUT_FILE];
    let result = worker
        .run_tool(workspace, "verapdf", &args)
        .await
        .map_err(validation_error)?;
    if result.truncated || !proof_of_compliance(&result.stdout) {
        return Err(DigestError::ValidationFailed);
    }
    limitations.push(profile_caveat(recipe.profile).into());
    Ok(ValidationReport {
        status: ValidationStatus::Validated,
        validator: Some("verapdf".into()),
        validator_version: Some(validator_version.into_boxed_str()),
        limitations,
    })
}

fn validation_error(error: DigestError) -> DigestError {
    match error {
        DigestError::ToolFailed => DigestError::ValidationFailed,
        other => other,
    }
}

fn unverified_report(limitations: Vec<Box<str>>) -> ValidationReport {
    ValidationReport {
        status: ValidationStatus::Unverified,
        validator: None,
        validator_version: None,
        limitations,
    }
}

fn profile_caveat(profile: PdfProfile) -> &'static str {
    if profile.is_accessible() {
        "validação automática verapdf não prova alt text, ordem de leitura ou revisão humana"
    } else {
        "conformidade PDF/A não prova acessibilidade (alt, idioma, ordem de leitura)"
    }
}

fn proof_of_compliance(stdout: &[u8]) -> bool {
    contains_bytes(stdout, b"validationReport")
        && contains_bytes(stdout, b"isCompliant=\"true\"")
        && !contains_bytes(stdout, b"isCompliant=\"false\"")
}

fn pdf_media_type() -> Result<MediaType, DigestError> {
    MediaType::try_new(MEDIA_TYPE_PDF).map_err(|_| DigestError::ConfigInvalid)
}

fn gs_args(recipe: &PdfRecipe) -> Vec<&'static str> {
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

fn has_pdf_header(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
        || bytes
            .get(..bytes.len().min(1024))
            .is_some_and(|head| contains_bytes(head, b"%PDF-"))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn missing_accessibility(bytes: &[u8]) -> Vec<&'static str> {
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

fn has_active_content(bytes: &[u8]) -> bool {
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

fn extract_pdf_text(bytes: &[u8], key: &[u8]) -> Option<Box<str>> {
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
