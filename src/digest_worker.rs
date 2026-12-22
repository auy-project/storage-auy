//! Worker de digestão: plano, fencing de origem, leitura limitada, execução e publicação CAS.

#![allow(
    clippy::excessive_nesting,
    clippy::absolute_paths,
    clippy::too_many_lines,
    clippy::large_futures,
    clippy::fn_params_excessive_bools,
    clippy::match_same_arms,
    clippy::single_match_else,
    clippy::redundant_closure,
    clippy::manual_let_else,
    reason = "fluxo do worker concentra fencing, limites, CAS e limpeza em um única máquina de estados"
)]

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use commons_auy::auy_trace_result;
use futures_core::Stream;
use sha2::{Digest, Sha256 as Sha256Hasher};
use tokio::io::AsyncWriteExt;

use crate::contract::{
    GetOptions, MediaType, Metadata, ObjectInfo, ObjectPath, ObjectState, PutOptions, Sha256,
    WritePrecondition,
};
use crate::digest_config::DigestConfig;
use crate::digest_error::DigestError;
use crate::digest_presentation::{
    BuiltOutput, DIGEST_SCHEMA_VERSION, DigestOutcome, DigestOutput, DigestPlan, SourceRef,
};
use crate::digest_recipe::{DigestJob, DigestRecipe};
use crate::digest_runner::{ToolOutput, ToolRunner};
use crate::digest_workspace::{Workspace, sweep_stale};
use crate::port::Body;
use crate::storage::Storage;

/// Coordenador de jobs de digestão; sem fila, lease, rota ou subscriber.
#[derive(Clone)]
pub struct DigestWorker {
    storage: Storage,
    config: Arc<DigestConfig>,
}

impl DigestWorker {
    /// Valida a configuração sem I/O e monta o worker sobre storage já aberto.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para configuração inconsistente.
    pub fn new(storage: Storage, config: DigestConfig) -> Result<Self, DigestError> {
        traced_sync!(public, "storage", "storage.digest.worker.new", {
            if config.limits().max_outputs() == 0 {
                return Err(DigestError::ConfigInvalid);
            }
            Ok(Self {
                storage,
                config: Arc::new(config),
            })
        })
    }

    /// Limites e sandbox explícitos do worker.
    #[must_use]
    pub fn config(&self) -> &DigestConfig {
        &self.config
    }

    /// Storage de origem e publicação.
    #[must_use]
    pub const fn storage(&self) -> &Storage {
        &self.storage
    }

    /// Constrói o plano puro determinístico para origem e receita.
    ///
    /// # Errors
    ///
    /// Devolve erro de receita, limite ou configuração.
    pub fn plan(
        &self,
        source: &SourceRef,
        recipe: &DigestRecipe,
    ) -> Result<DigestPlan, DigestError> {
        auy_trace_result!(public, "storage", "storage.digest.plan", {
            DigestPlan::build(source.clone(), recipe, self.config.limits())
        })
    }

    /// Limpa workspaces `digest-*` órfãos; chamar no boot antes de aceitar jobs.
    ///
    /// # Errors
    ///
    /// Propaga falha de listagem/remoção como [`DigestError::Io`].
    pub fn sweep_stale(config: &DigestConfig) -> Result<u32, DigestError> {
        auy_trace_result!(public, "storage", "storage.digest.sweep", {
            sweep_stale(config.sandbox().workspace_root())
        })
    }

    /// Executa um job já reivindicado pelo root; publica derivados só em quarentena.
    ///
    /// # Errors
    ///
    /// Devolve erro sanitizado de plano, sandbox, ferramenta, limite, fencing ou CAS.
    pub async fn execute(&self, job: DigestJob) -> Result<DigestOutcome, DigestError> {
        auy_trace_result!(public, "storage", "storage.digest.execute", {
            self.execute_inner(job).await
        })
    }

    /// Promove os derivados do outcome de forma idempotente depois da decisão de scan.
    ///
    /// Derivados `Quarantined` usam `Storage::promote` com o ETag observado; derivados já
    /// `Ready` têm ETag, tamanho e digest reconferidos com `Storage::head`. Repetir a chamada
    /// sobre um outcome já promovido é idempotente; divergência propaga conflito.
    ///
    /// # Errors
    ///
    /// Propaga ausência, conflito de estado (`OutputConflict`), backend sem
    /// `conditional_write` ou erro de I/O sanitizado.
    pub async fn promote_outputs(
        &self,
        outcome: &DigestOutcome,
    ) -> Result<Vec<ObjectInfo>, DigestError> {
        auy_trace_result!(public, "storage", "storage.digest.promote_outputs", {
            self.promote_outputs_inner(outcome).await
        })
    }

    async fn promote_outputs_inner(
        &self,
        outcome: &DigestOutcome,
    ) -> Result<Vec<ObjectInfo>, DigestError> {
        let mut promoted = Vec::with_capacity(outcome.outputs.len());
        for output in &outcome.outputs {
            let info = match output.state {
                ObjectState::Quarantined => self
                    .storage
                    .promote(&output.path, &output.etag)
                    .await
                    .map_err(DigestError::from_storage)?,
                ObjectState::Ready => self
                    .storage
                    .head(&output.path)
                    .await
                    .map_err(DigestError::from_storage)?,
            };
            if info.state != ObjectState::Ready
                || info.etag != output.etag
                || info.size != output.size
                || info.digest != Some(output.digest)
            {
                return Err(DigestError::from_storage(
                    crate::contract::Error::StateConflict,
                ));
            }
            promoted.push(info);
        }
        Ok(promoted)
    }

    #[allow(
        dead_code,
        reason = "chamado pelos adaptadores de feature; o núcleo digest-only não executa ferramenta"
    )]
    pub(crate) async fn run_tool(
        &self,
        workspace: &Workspace,
        role: &str,
        args: &[&str],
    ) -> Result<ToolOutput, DigestError> {
        auy_trace_result!(internal, "storage", "storage.digest.tool.run", {
            ToolRunner::new(&self.config)
                .run(workspace, role, args)
                .await
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "fluxo único do worker com fencing, leitura, execução, CAS e limpeza explícitos"
    )]
    async fn execute_inner(&self, job: DigestJob) -> Result<DigestOutcome, DigestError> {
        let plan = self.plan(&job.source, &job.recipe)?;
        self.verify_source(&job.source).await?;
        let workspace =
            Workspace::create(self.config.sandbox().workspace_root(), plan.fingerprint())?;
        let actual_digest = self.read_source(&job.source, &workspace).await?;
        self.verify_source(&job.source).await?;
        let execution = crate::digest_recipe::execute_recipe(self, &job, &plan, &workspace).await?;
        self.verify_source(&job.source).await?;
        let prepared = self.prepare_outputs(&plan, &execution.outputs, &workspace)?;
        let (outputs, idempotent) = self.publish_outputs(&prepared).await?;
        Ok(DigestOutcome {
            schema_version: DIGEST_SCHEMA_VERSION,
            plan_fingerprint: *plan.fingerprint(),
            source_digest: actual_digest,
            outputs,
            presentation: execution.presentation,
            validation: execution.validation,
            warnings: execution.warnings,
            idempotent,
        })
    }

    async fn verify_source(&self, source: &SourceRef) -> Result<ObjectInfo, DigestError> {
        traced_async!(internal, "storage", "storage.digest.source.verify", {
            let info = self
                .storage
                .head(source.path())
                .await
                .map_err(DigestError::from_storage)?;
            if info.etag != *source.etag() || info.size != source.size() {
                return Err(DigestError::SourceChanged);
            }
            if let (Some(expected), Some(actual)) = (source.digest(), info.digest.as_ref())
                && expected != actual
            {
                return Err(DigestError::SourceChanged);
            }
            Ok(info)
        })
    }

    async fn read_source(
        &self,
        source: &SourceRef,
        workspace: &Workspace,
    ) -> Result<Sha256, DigestError> {
        traced_async!(internal, "storage", "storage.digest.source.read", {
            let (info, mut stream) = self
                .storage
                .get(source.path(), GetOptions::full())
                .await
                .map_err(DigestError::from_storage)?;
            if info.etag != *source.etag() || info.size != source.size() {
                return Err(DigestError::SourceChanged);
            }
            let mut file = tokio::fs::File::from_std(workspace.create_input()?);
            let mut hasher = Sha256Hasher::new();
            let mut total = 0_u64;
            loop {
                let next = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
                let Some(item) = next else {
                    break;
                };
                let chunk = item.map_err(DigestError::from_storage)?;
                let len = u64::try_from(chunk.len()).map_err(|_| DigestError::LimitExceeded)?;
                total = total.checked_add(len).ok_or(DigestError::LimitExceeded)?;
                if total > self.config.limits().max_input_bytes() {
                    return Err(DigestError::LimitExceeded);
                }
                hasher.update(&chunk);
                file.write_all(&chunk).await.map_err(DigestError::io)?;
            }
            file.flush().await.map_err(DigestError::io)?;
            if total != source.size() {
                return Err(DigestError::SourceChanged);
            }
            let digest_bytes: [u8; 32] = hasher.finalize().into();
            let digest = Sha256::from_bytes(digest_bytes);
            if let Some(expected) = source.digest()
                && expected != &digest
            {
                return Err(DigestError::SourceChanged);
            }
            Ok(digest)
        })
    }

    fn prepare_outputs(
        &self,
        plan: &DigestPlan,
        outputs: &[BuiltOutput],
        workspace: &Workspace,
    ) -> Result<Vec<PreparedOutput>, DigestError> {
        traced_sync!(internal, "storage", "storage.digest.outputs.prepare", {
            let limits = self.config.limits();
            let count = u32::try_from(outputs.len()).map_err(|_| DigestError::LimitExceeded)?;
            if count == 0 || count > limits.max_outputs() {
                return Err(DigestError::LimitExceeded);
            }
            let mut total = 0_u64;
            let mut seen = std::collections::BTreeSet::new();
            let mut prepared = Vec::with_capacity(outputs.len());
            for output in outputs {
                if !seen.insert(output.variant.clone()) {
                    return Err(DigestError::OutputConflict);
                }
                let path = plan.output_path(&output.variant, &output.extension)?;
                let size = workspace.output_size(&output.file_name)?;
                if size > limits.max_output_bytes() {
                    return Err(DigestError::LimitExceeded);
                }
                total = total.checked_add(size).ok_or(DigestError::LimitExceeded)?;
                if total > limits.max_total_output_bytes() {
                    return Err(DigestError::LimitExceeded);
                }
                let bytes = workspace.read_output_limited(&output.file_name, size)?;
                let digest_bytes: [u8; 32] = Sha256Hasher::digest(&bytes).into();
                let digest = Sha256::from_bytes(digest_bytes);
                prepared.push(PreparedOutput {
                    variant: output.variant.clone(),
                    path,
                    media_type: output.media_type.clone(),
                    bytes: Bytes::from(bytes),
                    size,
                    digest,
                });
            }
            Ok(prepared)
        })
    }

    async fn publish_outputs(
        &self,
        prepared: &[PreparedOutput],
    ) -> Result<(Vec<DigestOutput>, bool), DigestError> {
        traced_async!(internal, "storage", "storage.digest.outputs.publish", {
            let capabilities = self.storage.capabilities();
            let limits = self.config.limits();
            let mut published = Vec::with_capacity(prepared.len());
            let mut created = Vec::new();
            let mut reused_all = true;
            for item in prepared {
                match self
                    .publish_one(
                        item,
                        capabilities.conditional_write,
                        limits.max_output_bytes(),
                    )
                    .await
                {
                    Ok((output, created_new)) => {
                        if created_new {
                            reused_all = false;
                            created.push(output.path.clone());
                        }
                        published.push(output);
                    }
                    Err(error) => {
                        for path in created.iter().rev() {
                            if self.storage.delete(path).await.is_err() {
                                // Erro original prevalece; limpeza é best-effort e rastreada pelo root.
                            }
                        }
                        return Err(error);
                    }
                }
            }
            Ok((published, reused_all))
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "preparação/publicação recebe itens já validados sem esconder CAS"
    )]
    async fn publish_one(
        &self,
        item: &PreparedOutput,
        conditional_write: bool,
        max_output: u64,
    ) -> Result<(DigestOutput, bool), DigestError> {
        traced_async!(internal, "storage", "storage.digest.put_derivative", {
            match self.storage.head(&item.path).await {
                Ok(existing) => {
                    if existing.size == item.size && existing.digest == Some(item.digest) {
                        return Ok((
                            DigestOutput {
                                variant: item.variant.clone(),
                                path: item.path.clone(),
                                media_type: existing
                                    .media_type
                                    .unwrap_or_else(|| item.media_type.clone()),
                                size: existing.size,
                                digest: item.digest,
                                etag: existing.etag,
                                state: existing.state,
                            },
                            false,
                        ));
                    }
                    return Err(DigestError::OutputConflict);
                }
                Err(crate::contract::Error::NotFound) => {}
                Err(error) => return Err(DigestError::from_storage(error)),
            }
            if !conditional_write {
                return Err(DigestError::OutputConflict);
            }
            let precondition = WritePrecondition::CreateOnly;
            let opts = PutOptions {
                media_type: Some(item.media_type.clone()),
                metadata: Metadata::empty(),
                max_size: Some(max_output),
                precondition,
                expected_size: Some(item.size),
                expected_digest: Some(item.digest),
            };
            match self
                .storage
                .put(
                    item.path.clone(),
                    Body::from_bytes(item.bytes.clone()),
                    opts,
                )
                .await
            {
                Ok(info) => Ok((
                    DigestOutput {
                        variant: item.variant.clone(),
                        path: item.path.clone(),
                        media_type: item.media_type.clone(),
                        size: info.size,
                        digest: item.digest,
                        etag: info.etag,
                        state: info.state,
                    },
                    true,
                )),
                Err(
                    crate::contract::Error::PreconditionFailed
                    | crate::contract::Error::StateConflict,
                ) => {
                    let existing = self
                        .storage
                        .head(&item.path)
                        .await
                        .map_err(DigestError::from_storage)?;
                    if existing.size == item.size && existing.digest == Some(item.digest) {
                        Ok((
                            DigestOutput {
                                variant: item.variant.clone(),
                                path: item.path.clone(),
                                media_type: existing
                                    .media_type
                                    .unwrap_or_else(|| item.media_type.clone()),
                                size: existing.size,
                                digest: item.digest,
                                etag: existing.etag,
                                state: existing.state,
                            },
                            false,
                        ))
                    } else {
                        Err(DigestError::OutputConflict)
                    }
                }
                Err(error) => Err(DigestError::from_storage(error)),
            }
        })
    }
}

struct PreparedOutput {
    variant: Box<str>,
    path: ObjectPath,
    media_type: MediaType,
    bytes: Bytes,
    size: u64,
    digest: Sha256,
}
