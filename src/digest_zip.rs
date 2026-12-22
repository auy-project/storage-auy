//! Receita de arquivos ZIP: extração segura em stream, sem shell, rede ou execução.
//!
//! Cada entrada vira um derivado individual em quarentena com path/nome gerados pelo servidor
//! (`entry-<índice>.bin` ou `nested-<profundidade>-<índice>.bin`); nomes originais nunca viram
//! path de storage nem argumento de processo. Limites, política de cifra e aninhamento são
//! explícitos e sem `Default`; ZIP malicioso, poliglota ou zip bomb é dado não confiável.

#![allow(
    clippy::redundant_pub_crate,
    reason = "adaptador vive em módulo privado; a superfície pública é reexportada por digest"
)]

use crate::contract::MediaType;
use crate::digest_config::{DigestLimits, MAX_DIGEST_DEPTH};
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{
    ArchiveSet, DigestPlan, DigestWarning, PlanVariant, PresentationMetadata, RecipeExecution,
    ValidationReport,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

#[path = "digest_zip_parse.rs"]
mod parse;

const RECIPE_ID: &str = "zip";
const RECIPE_VERSION: u32 = 1;
const PLAN_VARIANT: &str = "archive";
const EXTENSION: &str = "bin";
const MEDIA_TYPE: &str = "application/octet-stream";
const MAX_NAME_BYTES_CAP: u32 = 4_096;
const PARTIAL_WARNING: &str = "digest.archive_partial";

/// Política explícita para arquivos ZIP encontrados dentro de entradas.
#[allow(
    unreachable_pub,
    reason = "digest.rs expõe só ArchivePolicy/ArchiveRecipe; valores ficam nas constantes de ArchivePolicy"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedArchivePolicy {
    /// Rejeita o arquivo inteiro se uma entrada contém outro ZIP.
    Reject,
    /// Permite extração recursiva até a profundidade indicada.
    Allow {
        /// Profundidade máxima de aninhamento (`1` = um ZIP dentro do ZIP raiz).
        max_depth: u8,
    },
}

/// Política explícita para entradas cifradas; a v1 nunca decifra.
#[allow(
    unreachable_pub,
    reason = "digest.rs expõe só ArchivePolicy/ArchiveRecipe; valores ficam nas constantes de ArchivePolicy"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncryptedEntriesPolicy {
    /// Rejeita o arquivo inteiro na primeira entrada cifrada.
    Reject,
    /// Pula a entrada cifrada, registra `Skipped` e marca o resultado como parcial.
    SkipWithReport,
}

/// Política explícita de extração ZIP; sem `Default` ou valores implícitos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchivePolicy {
    /// Número máximo de entradas visitadas (inclui aninhadas, diretórios e puladas).
    pub max_entries: u32,
    /// Soma máxima de bytes descompactados visitados, incluindo ZIPs aninhados.
    pub max_total_bytes: u64,
    /// Razão máxima `descompactado / comprimido` por entrada (por exemplo, `100`).
    pub max_compression_ratio: u32,
    /// Tamanho máximo do nome UTF-8 de cada entrada em bytes (`1..=4096`).
    pub max_name_bytes: u32,
    /// Tratamento de ZIPs aninhados; aninhamento só existe com permissão explícita.
    pub nested: NestedArchivePolicy,
    /// Tratamento de entradas cifradas; nunca há senha implícita nem decifra na v1.
    pub encrypted_entries: EncryptedEntriesPolicy,
}

impl ArchivePolicy {
    /// Rejeita qualquer ZIP aninhado.
    pub const NESTED_REJECT: NestedArchivePolicy = NestedArchivePolicy::Reject;
    /// Permite aninhamento até a profundidade indicada (validada contra o worker).
    #[must_use]
    pub const fn nested_allow(max_depth: u8) -> NestedArchivePolicy {
        NestedArchivePolicy::Allow { max_depth }
    }
    /// Rejeita o arquivo inteiro se houver entrada cifrada.
    pub const ENCRYPTED_REJECT: EncryptedEntriesPolicy = EncryptedEntriesPolicy::Reject;
    /// Pula entradas cifradas com relatório parcial (`Skipped` + `partial = true`).
    pub const ENCRYPTED_SKIP_WITH_REPORT: EncryptedEntriesPolicy =
        EncryptedEntriesPolicy::SkipWithReport;
}

/// Receita explícita de extração ZIP; sem `Default` e sem parâmetros implícitos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveRecipe {
    /// Política completa de limites e segurança.
    pub policy: ArchivePolicy,
}

impl ArchiveRecipe {
    /// Valida e monta a receita explícita; limites relativos ao worker são checados no plano.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para limite zero, nome acima de 4096 bytes ou
    /// profundidade aninhada fora de `1..=MAX_DIGEST_DEPTH`.
    pub fn new(policy: ArchivePolicy) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.zip.recipe", {
            validate_policy(&policy, None)?;
            Ok(Self { policy })
        })
    }

    /// Política validada da receita.
    #[must_use]
    pub const fn policy(&self) -> &ArchivePolicy {
        &self.policy
    }
}

pub(crate) fn descriptor(recipe: &ArchiveRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(internal, "storage", "storage.digest.zip.descriptor", {
        descriptor_inner(recipe)
    })
}

fn descriptor_inner(recipe: &ArchiveRecipe) -> RecipeDescriptor {
    let mut fp = Fingerprint::new("storage.digest.recipe.zip.v1");
    fp.write_u32(RECIPE_VERSION);
    fp.write_u32(recipe.policy.max_entries);
    fp.write_u64(recipe.policy.max_total_bytes);
    fp.write_u32(recipe.policy.max_compression_ratio);
    fp.write_u32(recipe.policy.max_name_bytes);
    match recipe.policy.nested {
        NestedArchivePolicy::Reject => fp.write_str("nested-reject"),
        NestedArchivePolicy::Allow { max_depth } => {
            fp.write_str("nested-allow");
            fp.write_u32(u32::from(max_depth));
        }
    }
    match recipe.policy.encrypted_entries {
        EncryptedEntriesPolicy::Reject => fp.write_str("encrypted-reject"),
        EncryptedEntriesPolicy::SkipWithReport => fp.write_str("encrypted-skip-report"),
    }
    RecipeDescriptor {
        id: RECIPE_ID,
        version: RECIPE_VERSION,
        spec: fp.finish(),
    }
}

/// Planeja a variante representativa `archive`; as variantes reais (`entry-*`) são dinâmicas
/// porque dependem do conteúdo do ZIP e são validadas na execução contra os limites do worker.
pub(crate) fn plan_variants(
    recipe: &ArchiveRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.zip.plan", {
        plan_variants_inner(recipe, limits)
    })
}

fn plan_variants_inner(
    recipe: &ArchiveRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    validate_policy(&recipe.policy, Some(limits))?;
    if limits.max_outputs() == 0 || limits.max_output_bytes() == 0 {
        return Err(DigestError::LimitExceeded);
    }
    Ok(vec![PlanVariant {
        variant: PLAN_VARIANT.into(),
        extension: EXTENSION.into(),
        media_type: media_type()?,
    }])
}

/// Extrai as entradas de `input.bin` para arquivos fixos no workspace e devolve metadados puros.
pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &ArchiveRecipe,
    _plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.digest.zip.execute", {
        execute_inner(worker, recipe, workspace).await
    })
}

#[allow(
    clippy::unused_async,
    reason = "contrato de adaptador exige execute async; o parser em processo faz I/O local limitado"
)]
async fn execute_inner(
    worker: &DigestWorker,
    recipe: &ArchiveRecipe,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    let limits = worker.config().limits();
    validate_policy(&recipe.policy, Some(limits))?;
    let media = media_type()?;
    let extraction = parse::extract(&recipe.policy, limits, workspace, &media)?;
    if extraction.outputs.is_empty() {
        return Err(DigestError::InputInvalid);
    }
    let warnings = if extraction.partial {
        vec![DigestWarning {
            code: PARTIAL_WARNING,
        }]
    } else {
        Vec::new()
    };
    Ok(RecipeExecution {
        outputs: extraction.outputs,
        presentation: PresentationMetadata::Archive(ArchiveSet {
            entries: extraction.entries,
            partial: extraction.partial,
        }),
        validation: ValidationReport::unverified(
            "entradas extraídas em quarentena sem validação independente de tipo/malware; \
             promoção exige scanner do root",
        ),
        warnings,
    })
}

fn validate_policy(
    policy: &ArchivePolicy,
    limits: Option<&DigestLimits>,
) -> Result<(), DigestError> {
    if policy.max_entries == 0
        || policy.max_total_bytes == 0
        || policy.max_compression_ratio == 0
        || policy.max_name_bytes == 0
        || policy.max_name_bytes > MAX_NAME_BYTES_CAP
    {
        return Err(DigestError::ConfigInvalid);
    }
    if let NestedArchivePolicy::Allow { max_depth } = policy.nested {
        if max_depth == 0 || max_depth > MAX_DIGEST_DEPTH {
            return Err(DigestError::ConfigInvalid);
        }
        if limits.is_some_and(|limits| max_depth > limits.max_depth()) {
            return Err(DigestError::ConfigInvalid);
        }
    }
    Ok(())
}

fn media_type() -> Result<MediaType, DigestError> {
    MediaType::try_new(MEDIA_TYPE).map_err(|_| DigestError::ConfigInvalid)
}
