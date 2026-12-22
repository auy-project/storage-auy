//! Exportação ZIP AES-256 com senha de abertura (`WinZip` AE-2), sem criptografia caseira.
//!
//! A senha é um segredo opaco desta crate: não participa de plano, path, metadados, erro ou
//! log. O arquivo usa entrada genérica `content.bin` e nome de saída fixo `export.zip`.

#![allow(
    clippy::redundant_pub_crate,
    reason = "adaptador vive em módulo privado; funções pub(crate) seguem o contrato do despacho"
)]

use std::error::Error as StdError;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256 as Sha256Hasher};
use zeroize::Zeroizing;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use crate::contract::{MediaType, Sha256};
use crate::digest_config::DigestLimits;
use crate::digest_error::DigestError;
use crate::digest_hash::Fingerprint;
use crate::digest_presentation::{
    BuiltOutput, DigestPlan, PasswordExportSet, PlanVariant, PresentationMetadata, RecipeExecution,
    ValidationReport,
};
use crate::digest_recipe::RecipeDescriptor;
use crate::digest_worker::DigestWorker;
use crate::digest_workspace::Workspace;

const MAX_PASSWORD_BYTES: usize = 256;
const ENTRY_NAME: &str = "content.bin";
const OUTPUT_FILE: &str = "export.zip";
const VARIANT: &str = "export";
const EXTENSION: &str = "zip";
const FORMAT_NAME: &str = "zip-aes256";
const RECIPE_ID: &str = "password-export";
const RECIPE_VERSION: u32 = 1;
const MEDIA_TYPE: &str = "application/zip";
const VALIDATION_LIMITATION: &str = "ZIP AES-256 (WinZip AE-2) é compatibilidade com KDF legado \
(PBKDF2-HMAC-SHA1, 1000 iterações) fraco contra ataque offline; não substitui encrypt-at-rest \
nem prova senha forte";

/// Senha de exportação opaca; sem `Debug`, `Display`, `Clone`, `Default` ou `From<&str>`.
///
/// O segredo fica em [`Zeroizing<String>`] e só é exposto ao escritor ZIP dentro da crate.
pub struct ExportPassword {
    secret: Zeroizing<String>,
}

impl ExportPassword {
    /// Valida e encapsula a senha fornecida pelo chamador autorizado.
    ///
    /// Rejeita senha vazia e senha acima de 256 bytes; os erros não ecoam o segredo.
    ///
    /// # Errors
    ///
    /// Devolve [`DigestError::ConfigInvalid`] para vazio e [`DigestError::LimitExceeded`] para
    /// tamanho acima do teto.
    pub fn try_new(secret: &str) -> Result<Self, DigestError> {
        commons_auy::auy_trace_result!(public, "storage", "storage.digest.password_export.new", {
            Self::try_new_inner(secret)
        })
    }

    fn try_new_inner(secret: &str) -> Result<Self, DigestError> {
        if secret.is_empty() {
            return Err(DigestError::ConfigInvalid);
        }
        if secret.len() > MAX_PASSWORD_BYTES {
            return Err(DigestError::LimitExceeded);
        }
        Ok(Self {
            secret: Zeroizing::new(String::from(secret)),
        })
    }

    /// Expõe o segredo apenas para o escritor ZIP; nunca usar em log/erro/metadado.
    pub(crate) fn expose_secret(&self) -> &str {
        self.secret.as_str()
    }
}

/// Formato explícito de arquivo protegido por senha; sem fallback implícito.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordExportFormat {
    /// ZIP com cifra AES-256 no padrão `WinZip` AE-2.
    ZipAes256,
}

impl PasswordExportFormat {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ZipAes256 => FORMAT_NAME,
        }
    }
}

/// Receita de exportação ZIP AES-256; `Debug` redige a senha e não há `Default`.
pub struct PasswordExportRecipe {
    format: PasswordExportFormat,
    password: ExportPassword,
}

impl PasswordExportRecipe {
    /// Monta a receita explícita com formato e senha validada.
    ///
    /// # Errors
    ///
    /// Reservado para formato futuro; hoje [`PasswordExportFormat::ZipAes256`] é sempre aceito.
    pub fn new(
        format: PasswordExportFormat,
        password: ExportPassword,
    ) -> Result<Self, DigestError> {
        commons_auy::auy_trace_result!(
            public,
            "storage",
            "storage.digest.password_export.recipe",
            {
                match format {
                    PasswordExportFormat::ZipAes256 => Ok(Self { format, password }),
                }
            }
        )
    }

    /// Formato escolhido pelo chamador.
    #[must_use]
    pub const fn format(&self) -> PasswordExportFormat {
        self.format
    }
}

impl fmt::Debug for PasswordExportRecipe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasswordExportRecipe")
            .field("format", &self.format)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Descritor determinístico da receita; a senha nunca entra na especificação nem no plano.
pub(crate) fn descriptor(recipe: &PasswordExportRecipe) -> RecipeDescriptor {
    commons_auy::auy_trace!(
        internal,
        "storage",
        "storage.digest.password_export.descriptor",
        { descriptor_inner(recipe) }
    )
}

fn descriptor_inner(recipe: &PasswordExportRecipe) -> RecipeDescriptor {
    let mut spec = Fingerprint::new("storage.digest.recipe.password-export.v1");
    spec.write_str(recipe.format.as_str());
    spec.write_str("winzip-ae-2/aes-256/pbkdf2-hmac-sha1-1000");
    spec.write_str(ENTRY_NAME);
    spec.write_u32(RECIPE_VERSION);
    RecipeDescriptor {
        id: RECIPE_ID,
        version: RECIPE_VERSION,
        spec: spec.finish(),
    }
}

/// Planeja a única variante `export.zip`, respeitando o teto de derivados.
pub(crate) fn plan_variants(
    _recipe: &PasswordExportRecipe,
    limits: &DigestLimits,
) -> Result<Vec<PlanVariant>, DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.password_export.plan",
        { plan_variants_inner(limits) }
    )
}

fn plan_variants_inner(limits: &DigestLimits) -> Result<Vec<PlanVariant>, DigestError> {
    if limits.max_outputs() < 1 || limits.max_output_bytes() == 0 {
        return Err(DigestError::LimitExceeded);
    }
    Ok(vec![PlanVariant {
        variant: VARIANT.into(),
        extension: EXTENSION.into(),
        media_type: media_type()?,
    }])
}

/// Executa a exportação em processo, sem ferramenta externa, e devolve o arquivo ao worker.
pub(crate) async fn execute(
    worker: &DigestWorker,
    recipe: &PasswordExportRecipe,
    _plan: &DigestPlan,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.digest.password_export.execute",
        { execute_inner(worker, recipe, workspace).await }
    )
}

#[allow(
    clippy::unused_async,
    reason = "contrato de adaptador exige execute async; a cifra é I/O local limitado"
)]
async fn execute_inner(
    worker: &DigestWorker,
    recipe: &PasswordExportRecipe,
    workspace: &Workspace,
) -> Result<RecipeExecution, DigestError> {
    let limits = worker.config().limits();
    let media_type = media_type()?;
    let input_size = workspace.input_size()?;
    if input_size > limits.max_input_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    let built = write_encrypted_zip(workspace, recipe, limits);
    let (size, digest) = match built {
        Ok(value) => value,
        Err(error) => {
            remove_best_effort(workspace);
            return Err(error);
        }
    };
    if size > limits.max_output_bytes() {
        remove_best_effort(workspace);
        return Err(DigestError::LimitExceeded);
    }
    Ok(RecipeExecution {
        outputs: vec![BuiltOutput {
            variant: VARIANT.into(),
            extension: EXTENSION.into(),
            file_name: OUTPUT_FILE.into(),
            media_type,
        }],
        presentation: PresentationMetadata::PasswordExport(PasswordExportSet {
            format: FORMAT_NAME.into(),
            entry_count: 1,
            bytes: size,
            digest,
        }),
        validation: ValidationReport::unverified(VALIDATION_LIMITATION),
        warnings: Vec::new(),
    })
}

fn media_type() -> Result<MediaType, DigestError> {
    MediaType::try_new(MEDIA_TYPE).map_err(|_| DigestError::ConfigInvalid)
}

fn write_encrypted_zip(
    workspace: &Workspace,
    recipe: &PasswordExportRecipe,
    limits: &DigestLimits,
) -> Result<(u64, Sha256), DigestError> {
    let file = workspace.create_output(OUTPUT_FILE)?;
    let exceeded = Arc::new(AtomicBool::new(false));
    let limited = LimitedFile {
        inner: file,
        max: limits.max_output_bytes(),
        exceeded: Arc::clone(&exceeded),
    };
    let mut writer = ZipWriter::new(limited);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .with_aes_encryption(AesMode::Aes256, recipe.password.expose_secret());
    writer
        .start_file(ENTRY_NAME, options)
        .map_err(|error| map_write_error(error, &exceeded))?;
    let mut source = workspace.open_input()?.take(limits.max_input_bytes());
    io::copy(&mut source, &mut writer).map_err(|error| map_io_error(error, &exceeded))?;
    let finished = writer
        .finish()
        .map_err(|error| map_write_error(error, &exceeded))?;
    finished
        .inner
        .sync_all()
        .map_err(|error| map_io_error(error, &exceeded))?;
    let (size, digest) = hash_file(workspace)?;
    if size > limits.max_output_bytes() {
        return Err(DigestError::LimitExceeded);
    }
    Ok((size, digest))
}

fn hash_file(workspace: &Workspace) -> Result<(u64, Sha256), DigestError> {
    let mut file = workspace.open_output(OUTPUT_FILE)?;
    let mut hasher = Sha256Hasher::new();
    let mut buffer = vec![0_u8; 8192];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer).map_err(DigestError::io)?;
        if read == 0 {
            break;
        }
        let Some(chunk) = buffer.get(..read) else {
            return Err(DigestError::LimitExceeded);
        };
        hasher.update(chunk);
        let count = u64::try_from(read).map_err(|_| DigestError::LimitExceeded)?;
        total = total.checked_add(count).ok_or(DigestError::LimitExceeded)?;
    }
    let bytes: [u8; 32] = hasher.finalize().into();
    Ok((total, Sha256::from_bytes(bytes)))
}

fn map_write_error<E>(error: E, exceeded: &AtomicBool) -> DigestError
where
    E: StdError + Send + Sync + 'static,
{
    if exceeded.load(Ordering::Relaxed) {
        DigestError::LimitExceeded
    } else {
        DigestError::io(error)
    }
}

fn map_io_error(error: io::Error, exceeded: &AtomicBool) -> DigestError {
    if exceeded.load(Ordering::Relaxed) {
        DigestError::LimitExceeded
    } else {
        DigestError::io(error)
    }
}

fn remove_best_effort(workspace: &Workspace) {
    if workspace.remove_output(OUTPUT_FILE).is_err() {
        // O `Workspace` em `Drop` remove o diretório inteiro; aqui só evitamos parcial visível.
    }
}

struct LimitedFile {
    inner: File,
    max: u64,
    exceeded: Arc<AtomicBool>,
}

impl LimitedFile {
    fn reject(&self) -> io::Error {
        self.exceeded.store(true, Ordering::Relaxed);
        io::Error::other("workspace output limit exceeded")
    }
}

impl Write for LimitedFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let position = self.inner.stream_position()?;
        let len = u64::try_from(buf.len()).map_err(|_| self.reject())?;
        let end = position.checked_add(len).ok_or_else(|| self.reject())?;
        if end > self.max {
            return Err(self.reject());
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Seek for LimitedFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}
