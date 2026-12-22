//! Metadados de apresentação puros: sem HTML, sem decisão de página e sem segredos.
//!
//! O root/template monta `<picture>`/`srcset`/`sizes`, `<video>`/`<track>`, tabela semântica
//! e página estática a partir destes dados; o storage nunca emite markup.

use crate::contract::{Etag, MediaType, ObjectPath, ObjectState, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_recipe::{DigestRecipe, describe, plan_variants};

/// Versão do schema de plano/outcome.
pub const DIGEST_SCHEMA_VERSION: u32 = 1;

/// Referência observada de origem; ETag opaco não é hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRef {
    path: ObjectPath,
    etag: Etag,
    size: u64,
    digest: Option<Sha256>,
}

impl SourceRef {
    /// Constrói a referência a partir de observação explícita do storage.
    #[must_use]
    pub const fn new(path: ObjectPath, etag: Etag, size: u64, digest: Option<Sha256>) -> Self {
        Self {
            path,
            etag,
            size,
            digest,
        }
    }

    /// Path lógico da origem.
    #[must_use]
    pub const fn path(&self) -> &ObjectPath {
        &self.path
    }

    /// ETag observado.
    #[must_use]
    pub const fn etag(&self) -> &Etag {
        &self.etag
    }

    /// Tamanho observado.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// Digest forte observado, quando o backend calcula.
    #[must_use]
    pub const fn digest(&self) -> Option<&Sha256> {
        self.digest.as_ref()
    }

    /// Fingerprint determinístico; sem digest usa explicitamente `(etag, size)`.
    #[must_use]
    pub fn fingerprint(&self) -> Sha256 {
        let mut fp = Fingerprint::new("storage.digest.source.v1");
        if let Some(digest) = self.digest {
            fp.write_str("sha256");
            fp.write_bytes(digest.as_bytes());
        } else {
            fp.write_str("etag-size");
            fp.write_str(self.etag.as_str());
            fp.write_u64(self.size);
        }
        fp.finish()
    }
}

/// Variante planejada de saída, determinística e independente de nome original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanVariant {
    /// Identificador curto server-generated.
    pub variant: Box<str>,
    /// Extensão canônica sem ponto.
    pub extension: Box<str>,
    /// Tipo de mídia declarado.
    pub media_type: MediaType,
}

/// Plano determinístico de digestão; `schema_version` entra no fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestPlan {
    schema_version: u32,
    source: SourceRef,
    recipe_id: &'static str,
    recipe_version: u32,
    recipe_spec: Sha256,
    planned: Vec<PlanVariant>,
    fingerprint: Sha256,
}

impl DigestPlan {
    /// Constrói e valida o plano puro para a receita e limites explícitos.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] ou [`DigestError::LimitExceeded`] para receita
    /// inválida ou variantes acima do teto.
    pub fn build(
        source: SourceRef,
        recipe: &DigestRecipe,
        limits: &DigestLimits,
    ) -> Result<Self, DigestError> {
        let info = describe(recipe);
        let planned = plan_variants(recipe, limits)?;
        if planned.is_empty()
            || u32::try_from(planned.len()).map_or(true, |count| count > limits.max_outputs())
        {
            return Err(DigestError::LimitExceeded);
        }
        let mut fp = Fingerprint::new("storage.digest.plan.v1");
        fp.write_u32(DIGEST_SCHEMA_VERSION);
        fp.write_bytes(source.fingerprint().as_bytes());
        fp.write_str(info.id);
        fp.write_u32(info.version);
        fp.write_bytes(info.spec.as_bytes());
        for variant in &planned {
            fp.write_str(&variant.variant);
            fp.write_str(&variant.extension);
            fp.write_str(variant.media_type.as_str());
        }
        let fingerprint = fp.finish();
        Ok(Self {
            schema_version: DIGEST_SCHEMA_VERSION,
            source,
            recipe_id: info.id,
            recipe_version: info.version,
            recipe_spec: info.spec,
            planned,
            fingerprint,
        })
    }

    /// Versão do schema.
    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    /// Origem observada.
    #[must_use]
    pub const fn source(&self) -> &SourceRef {
        &self.source
    }

    /// Identificador da receita.
    #[must_use]
    pub const fn recipe_id(&self) -> &'static str {
        self.recipe_id
    }

    /// Versão da receita.
    #[must_use]
    pub const fn recipe_version(&self) -> u32 {
        self.recipe_version
    }

    /// Hash da especificação da receita.
    #[must_use]
    pub const fn recipe_spec(&self) -> &Sha256 {
        &self.recipe_spec
    }

    /// Variantes planejadas.
    #[must_use]
    pub fn planned(&self) -> &[PlanVariant] {
        &self.planned
    }

    /// Fingerprint completo do plano.
    #[must_use]
    pub const fn fingerprint(&self) -> &Sha256 {
        &self.fingerprint
    }

    /// Path server-generated estável para uma variante; nunca inclui nome original.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para variante/extensão fora da gramática segura.
    pub fn output_path(&self, variant: &str, extension: &str) -> Result<ObjectPath, DigestError> {
        if !valid_token(variant, 64) || !valid_token(extension, 16) {
            return Err(DigestError::ConfigInvalid);
        }
        let digest = self.fingerprint.to_hex();
        let mut path = String::with_capacity(160);
        path.push_str("digest/");
        path.push_str(&digest);
        path.push('/');
        path.push_str(self.recipe_id);
        path.push('/');
        path.push_str(variant);
        path.push('.');
        path.push_str(extension);
        ObjectPath::parse(&path).map_err(|_| DigestError::ConfigInvalid)
    }

    /// Path planejado de uma variante conhecida.
    #[must_use]
    pub fn planned_output_path(&self, variant: &PlanVariant) -> Option<ObjectPath> {
        self.output_path(&variant.variant, &variant.extension).ok()
    }
}

fn valid_token(raw: &str, max: usize) -> bool {
    !raw.is_empty()
        && raw.len() <= max
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[path = "digest_presentation_sets.rs"]
mod sets;
pub use sets::{
    ArchiveEntry, ArchiveEntryStatus, ArchiveSet, AudioContainer, AudioSet, AudioVariant,
    CaptionFormat, CodeSet, CopySet, DocumentFormat, DocumentSet, DocumentSourceFormat,
    ImageFormat, ImageSet, ImageSourceFormat, ImageVariant, MediaTrack, MetadataHandling,
    PasswordExportSet, QualityMetric, QualityReport, TableFormat, TableSet, TableSheet,
    TableSourceFormat, TableVariant, TrackKind, VideoContainer, VideoSet, VideoVariant,
};

/// Metadados de apresentação; nunca contém HTML nem decisão de página.
#[allow(
    clippy::large_enum_variant,
    reason = "cada variante é metadado público consumido diretamente pelo root; Box mudaria a API"
)]
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentationMetadata {
    /// Receita core de cópia.
    Copy(CopySet),
    /// Imagem.
    #[cfg(feature = "digest-image")]
    Image(ImageSet),
    /// Áudio.
    #[cfg(feature = "digest-audio")]
    Audio(AudioSet),
    /// Vídeo.
    #[cfg(feature = "digest-video")]
    Video(VideoSet),
    /// Planilha.
    #[cfg(feature = "digest-sheets")]
    Table(TableSet),
    /// Código estático.
    #[cfg(feature = "digest-code")]
    Code(CodeSet),
    /// Documento.
    #[cfg(any(feature = "digest-pdf", feature = "digest-docs"))]
    Document(DocumentSet),
    /// Arquivo descompactado.
    #[cfg(feature = "digest-zip")]
    Archive(ArchiveSet),
    /// Exportação protegida por senha.
    #[cfg(feature = "digest-password-export")]
    PasswordExport(PasswordExportSet),
}

/// Estado de validação independente de um artefato.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationStatus {
    /// Validado por ferramenta independente configurada.
    Validated,
    /// Sem validador ou sem prova suficiente; não pode ser anunciado como conforme.
    Unverified,
    /// Validação executou e falhou.
    Failed,
    /// Receita não exige validação independente.
    NotApplicable,
}

/// Relatório de validação; separa `Unverified` de conformidade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationReport {
    /// Estado.
    pub status: ValidationStatus,
    /// Validador usado, quando houver.
    pub validator: Option<Box<str>>,
    /// Versão/artefato do validador.
    pub validator_version: Option<Box<str>>,
    /// Limitações explícitas (ex.: alt text não provado).
    pub limitations: Vec<Box<str>>,
}

impl ValidationReport {
    /// Receita sem validação externa.
    #[must_use]
    pub const fn not_applicable() -> Self {
        Self {
            status: ValidationStatus::NotApplicable,
            validator: None,
            validator_version: None,
            limitations: Vec::new(),
        }
    }

    /// Validação não realizada; limitação textual obrigatória.
    #[must_use]
    pub fn unverified(limitation: &str) -> Self {
        Self {
            status: ValidationStatus::Unverified,
            validator: None,
            validator_version: None,
            limitations: vec![limitation.into()],
        }
    }

    /// Validação comprovada por validador independente.
    #[must_use]
    pub fn validated(validator: &str, version: &str) -> Self {
        Self {
            status: ValidationStatus::Validated,
            validator: Some(validator.into()),
            validator_version: Some(version.into()),
            limitations: Vec::new(),
        }
    }

    /// Se há prova de conformidade; `Unverified` nunca é conforme.
    #[must_use]
    pub const fn is_certified(&self) -> bool {
        matches!(self.status, ValidationStatus::Validated)
    }
}

/// Aviso sanitizado de execução (sem path, prompt, transcript ou stderr).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestWarning {
    /// Código estável `digest.*`.
    pub code: &'static str,
}

/// Derivado publicado em quarentena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestOutput {
    /// Variante server-generated.
    pub variant: Box<str>,
    /// Path lógico server-generated.
    pub path: ObjectPath,
    /// Tipo de mídia declarado.
    pub media_type: MediaType,
    /// Tamanho em bytes.
    pub size: u64,
    /// `SHA-256` do derivado.
    pub digest: Sha256,
    /// ETag observado do derivado.
    pub etag: Etag,
    /// Estado lógico observado (quarentena em publicação nova).
    pub state: ObjectState,
}

/// Resultado completo de um job de digestão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestOutcome {
    /// Versão do schema.
    pub schema_version: u32,
    /// Fingerprint do plano.
    pub plan_fingerprint: Sha256,
    /// Origem efetiva observada.
    pub source_digest: Sha256,
    /// Derivados em quarentena/idempotentes.
    pub outputs: Vec<DigestOutput>,
    /// Metadados de apresentação puros.
    pub presentation: PresentationMetadata,
    /// Relatório de validação independente.
    pub validation: ValidationReport,
    /// Avisos sanitizados.
    pub warnings: Vec<DigestWarning>,
    /// Se todos os derivados já existiam idênticos.
    pub idempotent: bool,
}

/// Execução interna de uma receita antes da publicação.
#[derive(Clone, Debug)]
pub struct RecipeExecution {
    /// Arquivos gerados no workspace e suas variantes.
    pub outputs: Vec<BuiltOutput>,
    /// Metadados de apresentação.
    pub presentation: PresentationMetadata,
    /// Validação.
    pub validation: ValidationReport,
    /// Avisos.
    pub warnings: Vec<DigestWarning>,
}

/// Arquivo gerado no workspace, pronto para publicação server-generated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltOutput {
    /// Variante curta (ASCII segura).
    pub variant: Box<str>,
    /// Extensão canônica sem ponto.
    pub extension: Box<str>,
    /// Nome fixo interno do arquivo dentro do workspace.
    pub file_name: Box<str>,
    /// Tipo de mídia declarado.
    pub media_type: MediaType,
}
