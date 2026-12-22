//! Receita fechada de digestão, job reivindicado e despacho por feature.

#![allow(
    clippy::redundant_pub_crate,
    clippy::absolute_paths,
    clippy::too_many_lines,
    reason = "despacho central por feature mantém o match exaustivo visível em um só arquivo"
)]

use commons_auy::auy_trace_result;

use crate::contract::{MediaType, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{
    BuiltOutput, CopySet, DigestPlan, PlanVariant, PresentationMetadata, RecipeExecution,
    SourceRef, ValidationReport,
};
use crate::digest_worker::DigestWorker;

/// Metadados determinísticos de uma receita.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecipeDescriptor {
    pub(crate) id: &'static str,
    pub(crate) version: u32,
    pub(crate) spec: Sha256,
}

/// Receita base de identidade usada para provar plano/worker/CAS sem ferramenta externa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyRecipe;

impl CopyRecipe {
    /// Constrói a receita de cópia validada, sem parâmetros implícitos.
    #[allow(
        clippy::new_without_default,
        reason = "construção explícita do contrato; não existe receita padrão silenciosa"
    )]
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// Receita fechada; cada variante existe só com a feature correspondente.
#[allow(
    clippy::large_enum_variant,
    reason = "receitas são configuração imutável do job; variantes usam Box quando necessário"
)]
#[non_exhaustive]
#[derive(Debug)]
pub enum DigestRecipe {
    /// Cópia validada de bytes para provar o pipeline base.
    Copy(CopyRecipe),
    /// Imagem otimizada em AVIF/WebP/JPEG.
    #[cfg(feature = "digest-image")]
    Image(Box<crate::digest_image::ImageRecipe>),
    /// Áudio em Ogg/Opus ou WebM/Opus.
    #[cfg(feature = "digest-audio")]
    Audio(Box<crate::digest_audio::AudioRecipe>),
    /// PDF acessível/arquivável.
    #[cfg(feature = "digest-pdf")]
    Pdf(Box<crate::digest_pdf::PdfRecipe>),
    /// Planilha em CSV e tabela HTML semântica.
    #[cfg(feature = "digest-sheets")]
    Spreadsheet(Box<crate::digest_sheets::SpreadsheetRecipe>),
    /// Documento em Markdown/HTML/PDF/DOCX/ODT.
    #[cfg(feature = "digest-docs")]
    Document(Box<crate::digest_docs::DocumentRecipe>),
    /// Vídeo em WebM/AV1 e MP4 opcional.
    #[cfg(feature = "digest-video")]
    Video(Box<crate::digest_video::VideoRecipe>),
    /// Arquivo descompactado em derivados individuais.
    #[cfg(feature = "digest-zip")]
    Archive(Box<crate::digest_zip::ArchiveRecipe>),
    /// Código estático em HTML acessível.
    #[cfg(feature = "digest-code")]
    Code(Box<crate::digest_code::CodeRecipe>),
    /// Exportação ZIP protegida por senha.
    #[cfg(feature = "digest-password-export")]
    PasswordExport(Box<crate::digest_export::PasswordExportRecipe>),
}

impl DigestRecipe {
    /// Identificador estável.
    #[must_use]
    pub fn id(&self) -> &'static str {
        describe(self).id
    }

    /// Versão da receita.
    #[must_use]
    pub fn version(&self) -> u32 {
        describe(self).version
    }
}

#[cfg(feature = "digest-image")]
impl From<crate::digest_image::ImageRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_image::ImageRecipe) -> Self {
        Self::Image(Box::new(recipe))
    }
}

#[cfg(feature = "digest-audio")]
impl From<crate::digest_audio::AudioRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_audio::AudioRecipe) -> Self {
        Self::Audio(Box::new(recipe))
    }
}

#[cfg(feature = "digest-pdf")]
impl From<crate::digest_pdf::PdfRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_pdf::PdfRecipe) -> Self {
        Self::Pdf(Box::new(recipe))
    }
}

#[cfg(feature = "digest-sheets")]
impl From<crate::digest_sheets::SpreadsheetRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_sheets::SpreadsheetRecipe) -> Self {
        Self::Spreadsheet(Box::new(recipe))
    }
}

#[cfg(feature = "digest-docs")]
impl From<crate::digest_docs::DocumentRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_docs::DocumentRecipe) -> Self {
        Self::Document(Box::new(recipe))
    }
}

#[cfg(feature = "digest-video")]
impl From<crate::digest_video::VideoRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_video::VideoRecipe) -> Self {
        Self::Video(Box::new(recipe))
    }
}

#[cfg(feature = "digest-zip")]
impl From<crate::digest_zip::ArchiveRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_zip::ArchiveRecipe) -> Self {
        Self::Archive(Box::new(recipe))
    }
}

#[cfg(feature = "digest-code")]
impl From<crate::digest_code::CodeRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_code::CodeRecipe) -> Self {
        Self::Code(Box::new(recipe))
    }
}

#[cfg(feature = "digest-password-export")]
impl From<crate::digest_export::PasswordExportRecipe> for DigestRecipe {
    fn from(recipe: crate::digest_export::PasswordExportRecipe) -> Self {
        Self::PasswordExport(Box::new(recipe))
    }
}

/// Job já reivindicado pelo root; sem fila, lease, rota ou credencial.
#[derive(Debug)]
pub struct DigestJob {
    /// Origem observada no claim.
    pub source: SourceRef,
    /// Receita declarada pelo root.
    pub recipe: DigestRecipe,
}

impl DigestJob {
    /// Constrói o job explícito.
    #[must_use]
    pub const fn new(source: SourceRef, recipe: DigestRecipe) -> Self {
        Self { source, recipe }
    }
}

pub(crate) fn copy_descriptor() -> RecipeDescriptor {
    let spec = Fingerprint::new("storage.digest.recipe.copy.v1").finish();
    RecipeDescriptor {
        id: "copy",
        version: 1,
        spec,
    }
}

pub(crate) fn describe(recipe: &DigestRecipe) -> RecipeDescriptor {
    match recipe {
        DigestRecipe::Copy(_) => copy_descriptor(),
        #[cfg(feature = "digest-image")]
        DigestRecipe::Image(inner) => crate::digest_image::descriptor(inner),
        #[cfg(feature = "digest-audio")]
        DigestRecipe::Audio(inner) => crate::digest_audio::descriptor(inner),
        #[cfg(feature = "digest-pdf")]
        DigestRecipe::Pdf(inner) => crate::digest_pdf::descriptor(inner),
        #[cfg(feature = "digest-sheets")]
        DigestRecipe::Spreadsheet(inner) => crate::digest_sheets::descriptor(inner),
        #[cfg(feature = "digest-docs")]
        DigestRecipe::Document(inner) => crate::digest_docs::descriptor(inner),
        #[cfg(feature = "digest-video")]
        DigestRecipe::Video(inner) => crate::digest_video::descriptor(inner),
        #[cfg(feature = "digest-zip")]
        DigestRecipe::Archive(inner) => crate::digest_zip::descriptor(inner),
        #[cfg(feature = "digest-code")]
        DigestRecipe::Code(inner) => crate::digest_code::descriptor(inner),
        #[cfg(feature = "digest-password-export")]
        DigestRecipe::PasswordExport(inner) => crate::digest_export::descriptor(inner),
    }
}

pub(crate) fn plan_variants(
    recipe: &DigestRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    match recipe {
        DigestRecipe::Copy(_) => {
            if limits.max_outputs() < 1 {
                return Err(DigestError::LimitExceeded);
            }
            Ok(vec![PlanVariant {
                variant: "copy".into(),
                extension: "bin".into(),
                media_type: MediaType::try_new("application/octet-stream")
                    .map_err(|_| DigestError::ConfigInvalid)?,
            }])
        }
        #[cfg(feature = "digest-image")]
        DigestRecipe::Image(inner) => crate::digest_image::plan_variants(inner, limits),
        #[cfg(feature = "digest-audio")]
        DigestRecipe::Audio(inner) => crate::digest_audio::plan_variants(inner, limits),
        #[cfg(feature = "digest-pdf")]
        DigestRecipe::Pdf(inner) => crate::digest_pdf::plan_variants(inner, limits),
        #[cfg(feature = "digest-sheets")]
        DigestRecipe::Spreadsheet(inner) => crate::digest_sheets::plan_variants(inner, limits),
        #[cfg(feature = "digest-docs")]
        DigestRecipe::Document(inner) => crate::digest_docs::plan_variants(inner, limits),
        #[cfg(feature = "digest-video")]
        DigestRecipe::Video(inner) => crate::digest_video::plan_variants(inner, limits),
        #[cfg(feature = "digest-zip")]
        DigestRecipe::Archive(inner) => crate::digest_zip::plan_variants(inner, limits),
        #[cfg(feature = "digest-code")]
        DigestRecipe::Code(inner) => crate::digest_code::plan_variants(inner, limits),
        #[cfg(feature = "digest-password-export")]
        DigestRecipe::PasswordExport(inner) => crate::digest_export::plan_variants(inner, limits),
    }
}

pub(crate) async fn execute_recipe(
    worker: &DigestWorker,
    job: &DigestJob,
    plan: &DigestPlan,
    workspace: &crate::digest_workspace::Workspace,
) -> Result<RecipeExecution, DigestError> {
    auy_trace_result!(internal, "storage", "storage.digest.recipe", {
        execute_recipe_inner(worker, job, plan, workspace).await
    })
}

async fn execute_recipe_inner(
    worker: &DigestWorker,
    job: &DigestJob,
    plan: &DigestPlan,
    workspace: &crate::digest_workspace::Workspace,
) -> Result<RecipeExecution, DigestError> {
    match &job.recipe {
        DigestRecipe::Copy(_) => {
            let _: (&DigestWorker, &DigestPlan) = (worker, plan);
            let max_input = worker.config().limits().max_input_bytes();
            let bytes = workspace.read_input_limited(max_input)?;
            let size = u64::try_from(bytes.len()).map_err(|_| DigestError::LimitExceeded)?;
            let digest = sha256_bytes(&bytes);
            workspace
                .write_output("copy.bin", &bytes)
                .map_err(DigestError::io)?;
            Ok(RecipeExecution {
                outputs: vec![BuiltOutput {
                    variant: "copy".into(),
                    extension: "bin".into(),
                    file_name: "copy.bin".into(),
                    media_type: MediaType::try_new("application/octet-stream")
                        .map_err(|_| DigestError::ConfigInvalid)?,
                }],
                presentation: PresentationMetadata::Copy(CopySet {
                    bytes: size,
                    digest,
                }),
                validation: ValidationReport::not_applicable(),
                warnings: Vec::new(),
            })
        }
        #[cfg(feature = "digest-image")]
        DigestRecipe::Image(inner) => {
            crate::digest_image::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-audio")]
        DigestRecipe::Audio(inner) => {
            crate::digest_audio::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-pdf")]
        DigestRecipe::Pdf(inner) => {
            crate::digest_pdf::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-sheets")]
        DigestRecipe::Spreadsheet(inner) => {
            crate::digest_sheets::execute(worker, inner, plan, workspace)
        }
        #[cfg(feature = "digest-docs")]
        DigestRecipe::Document(inner) => {
            crate::digest_docs::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-video")]
        DigestRecipe::Video(inner) => {
            crate::digest_video::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-zip")]
        DigestRecipe::Archive(inner) => {
            crate::digest_zip::execute(worker, inner, plan, workspace).await
        }
        #[cfg(feature = "digest-code")]
        DigestRecipe::Code(inner) => crate::digest_code::execute(worker, inner, plan, workspace),
        #[cfg(feature = "digest-password-export")]
        DigestRecipe::PasswordExport(inner) => {
            crate::digest_export::execute(worker, inner, plan, workspace).await
        }
    }
}

fn sha256_bytes(bytes: &[u8]) -> Sha256 {
    use sha2::{Digest, Sha256 as Sha256Hasher};
    let value: [u8; 32] = Sha256Hasher::digest(bytes).into();
    Sha256::from_bytes(value)
}
