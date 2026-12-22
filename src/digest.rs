//! Superfície pública da digestão opcional, sandbox fail-closed e cifra em repouso.

pub use crate::digest_config::{
    DigestConfig, DigestLimits, DigestLimitsInput, MAX_DIGEST_DEPTH, MAX_DIGEST_TIMEOUT_SECS,
    NetworkPolicy, SandboxConfig, SandboxConfigInput, ToolConfig, ToolConfigInput,
};
pub use crate::digest_error::DigestError;
pub use crate::digest_presentation::{
    ArchiveEntry, ArchiveEntryStatus, ArchiveSet, AudioContainer, AudioSet, AudioVariant,
    BuiltOutput, CaptionFormat, CodeSet, CopySet, DIGEST_SCHEMA_VERSION, DigestOutcome,
    DigestOutput, DigestPlan, DigestWarning, DocumentFormat, DocumentSet, DocumentSourceFormat,
    ImageFormat, ImageSet, ImageSourceFormat, ImageVariant, MediaTrack, MetadataHandling,
    PasswordExportSet, PlanVariant, PresentationMetadata, QualityMetric, QualityReport,
    RecipeExecution, SourceRef, TableFormat, TableSet, TableSheet, TableSourceFormat, TableVariant,
    TrackKind, ValidationReport, ValidationStatus, VideoContainer, VideoSet, VideoVariant,
};
pub use crate::digest_recipe::{CopyRecipe, DigestJob, DigestRecipe};
pub use crate::digest_worker::DigestWorker;

#[cfg(feature = "digest-audio")]
pub use crate::digest_audio::{AudioMetadataPolicy, AudioRecipe};
#[cfg(feature = "digest-ai-transcribe")]
pub use crate::digest_audio::{TranscriptionConfig, TranscriptionPolicy, TranscriptionProvider};
#[cfg(feature = "digest-code")]
pub use crate::digest_code::CodeRecipe;
#[cfg(feature = "digest-docs")]
pub use crate::digest_docs::{DocumentInputFormat, DocumentOutput, DocumentRecipe};
#[cfg(feature = "digest-password-export")]
pub use crate::digest_export::{ExportPassword, PasswordExportFormat, PasswordExportRecipe};
#[cfg(feature = "digest-image")]
pub use crate::digest_image::{ImageRecipe, ImageRecipeInput};
#[cfg(feature = "digest-pdf")]
pub use crate::digest_pdf::{EncryptedInputPolicy, PdfProfile, PdfRecipe};
#[cfg(feature = "digest-sheets")]
pub use crate::digest_sheets::{CsvPolicy, SpreadsheetRecipe};
#[cfg(feature = "digest-video")]
pub use crate::digest_video::{SubtitlePolicy, VideoProfile, VideoRecipe};
#[cfg(feature = "digest-zip")]
pub use crate::digest_zip::{
    ArchivePolicy, ArchiveRecipe, EncryptedEntriesPolicy, NestedArchivePolicy,
};
