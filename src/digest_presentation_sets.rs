//! Metadados puros por tipo de mídia/documento: sem HTML, sem decisão de página.

use crate::contract::Sha256;

/// Como a receita tratou metadados embutidos da origem.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataHandling {
    /// Metadados removidos do derivado por receita explícita.
    Stripped,
    /// Remoção pedida, mas a ferramenta externa pode preservar parte; os avisos do outcome detalham.
    BestEffort,
    /// Metadados preservados no derivado; o consumidor decide o que não expor.
    Preserved,
    /// A receita não controla metadados embutidos; o consumidor usa apenas os campos seguros.
    NotControlled,
}

impl MetadataHandling {
    /// Rótulo estável para apresentação e JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stripped => "stripped",
            Self::BestEffort => "best_effort",
            Self::Preserved => "preserved",
            Self::NotControlled => "not_controlled",
        }
    }
}

/// Formato raster real detectado na origem (magic bytes/`ffprobe`), nunca a extensão declarada.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSourceFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// WebP.
    WebP,
    /// GIF.
    Gif,
    /// AVIF.
    Avif,
}

impl ImageSourceFormat {
    /// Rótulo estável para apresentação e JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::WebP => "webp",
            Self::Gif => "gif",
            Self::Avif => "avif",
        }
    }
}

/// Formato de planilha detectado pelo conteúdo (container ZIP), nunca pela extensão.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableSourceFormat {
    /// XLSX.
    Xlsx,
    /// ODS.
    Ods,
}

impl TableSourceFormat {
    /// Rótulo estável para apresentação e JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Ods => "ods",
        }
    }
}

/// Formato de entrada declarado para documentos e PDF.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentSourceFormat {
    /// PDF.
    Pdf,
    /// DOCX.
    Docx,
    /// ODT.
    Odt,
    /// RTF.
    Rtf,
    /// Texto UTF-8.
    Txt,
    /// Markdown.
    Markdown,
    /// EPUB.
    Epub,
    /// HTML sanitizado na entrada.
    Html,
}

impl DocumentSourceFormat {
    /// Rótulo estável para apresentação e JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Odt => "odt",
            Self::Rtf => "rtf",
            Self::Txt => "txt",
            Self::Markdown => "markdown",
            Self::Epub => "epub",
            Self::Html => "html",
        }
    }
}

/// Formato raster produzido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    /// AVIF.
    Avif,
    /// WebP.
    WebP,
    /// JPEG de fallback explícito.
    Jpeg,
}

/// Variante de imagem com dimensões reais e identidade forte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageVariant {
    /// Identificador da variante.
    pub variant: Box<str>,
    /// Largura em pixels.
    pub width: u32,
    /// Altura em pixels.
    pub height: u32,
    /// Formato raster.
    pub format: ImageFormat,
    /// Tamanho em bytes.
    pub bytes: u64,
    /// `SHA-256` do derivado.
    pub digest: Sha256,
}

/// Métrica de qualidade de imagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityMetric {
    /// Structural Similarity Index.
    Ssim,
}

/// Relatório de qualidade por variante (valores em milésimos 0..=1000).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityReport {
    /// Variante avaliada.
    pub variant: Box<str>,
    /// Métrica usada.
    pub metric: QualityMetric,
    /// Valor medido em milésimos.
    pub value_millis: u32,
    /// Limite mínimo exigido em milésimos.
    pub threshold_millis: u32,
    /// Se o limite foi aprovado.
    pub approved: bool,
}

/// Metadados puros de imagem; o consumidor monta `<picture>`/`srcset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageSet {
    /// Largura da origem.
    pub source_width: u32,
    /// Altura da origem.
    pub source_height: u32,
    /// Formato real detectado na origem.
    pub source_format: ImageSourceFormat,
    /// Tratamento de metadados embutidos (EXIF/XMP/GPS) na receita.
    pub metadata_handling: MetadataHandling,
    /// Variantes geradas.
    pub variants: Vec<ImageVariant>,
    /// Relatórios de qualidade.
    pub quality_reports: Vec<QualityReport>,
}

/// Container de áudio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioContainer {
    /// Ogg/Opus.
    OggOpus,
    /// WebM/Opus.
    WebmOpus,
}

/// Variante de áudio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioVariant {
    /// Identificador da variante.
    pub variant: Box<str>,
    /// Container.
    pub container: AudioContainer,
    /// Tamanho em bytes.
    pub bytes: u64,
    /// `SHA-256` do derivado.
    pub digest: Sha256,
    /// Sample rate em Hz.
    pub sample_rate: u32,
    /// Canais.
    pub channels: u8,
    /// Bitrate em kbps.
    pub bitrate_kbps: u32,
}

/// Formato de legenda/transcrição.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionFormat {
    /// `WebVTT`.
    Vtt,
    /// `SubRip`.
    Srt,
    /// Texto puro.
    Text,
    /// Markdown.
    Markdown,
}

/// Tipo de faixa textual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    /// Captions.
    Captions,
    /// Subtitles.
    Subtitles,
    /// Transcrição textual.
    Transcript,
}

/// Faixa textual para `<track>` ou transcrição acessível.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaTrack {
    /// Variante do derivado.
    pub variant: Box<str>,
    /// Tipo da faixa.
    pub kind: TrackKind,
    /// Idioma BCP-47 simplificado.
    pub language: Box<str>,
    /// Rótulo para consumidor.
    pub label: Box<str>,
    /// Formato.
    pub format: CaptionFormat,
}

/// Metadados puros de áudio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioSet {
    /// Duração em milissegundos.
    pub duration_ms: u64,
    /// Tratamento de metadados embutidos (tags/capa/comentários) na receita.
    pub metadata_handling: MetadataHandling,
    /// Variantes de áudio.
    pub variants: Vec<AudioVariant>,
    /// Faixas/transcrições.
    pub tracks: Vec<MediaTrack>,
}

/// Container de vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoContainer {
    /// `WebM AV1/Opus`.
    WebmAv1Opus,
    /// MP4 H.264/AAC.
    Mp4H264Aac,
}

/// Variante de vídeo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoVariant {
    /// Identificador.
    pub variant: Box<str>,
    /// Container.
    pub container: VideoContainer,
    /// Largura.
    pub width: u32,
    /// Altura.
    pub height: u32,
    /// Duração em milissegundos.
    pub duration_ms: u64,
    /// Tamanho em bytes.
    pub bytes: u64,
    /// `SHA-256` do derivado.
    pub digest: Sha256,
}

/// Metadados puros de vídeo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSet {
    /// Largura da origem.
    pub source_width: u32,
    /// Altura da origem.
    pub source_height: u32,
    /// Duração em milissegundos.
    pub duration_ms: u64,
    /// Tratamento de metadados embutidos (tags/container) na receita.
    pub metadata_handling: MetadataHandling,
    /// Variantes.
    pub variants: Vec<VideoVariant>,
    /// Faixas/legendas.
    pub tracks: Vec<MediaTrack>,
    /// Variante do poster, quando gerado.
    pub poster: Option<Box<str>>,
}

/// Tipo de variante tabular.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableFormat {
    /// CSV `RFC 4180`.
    Csv,
    /// HTML semântico via `html-auy`.
    Html,
}

/// Variante de aba tabular.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableVariant {
    /// Identificador.
    pub variant: Box<str>,
    /// Formato.
    pub format: TableFormat,
    /// Tamanho em bytes.
    pub bytes: u64,
    /// SHA-256.
    pub digest: Sha256,
    /// Linhas de dados.
    pub rows: u32,
    /// Colunas.
    pub columns: u32,
    /// Se a aba foi truncada por limite.
    pub truncated: bool,
}

/// Aba processada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSheet {
    /// Nome exibível da aba (texto puro; consumidor escapa).
    pub name: Box<str>,
    /// Linhas de dados.
    pub rows: u32,
    /// Colunas.
    pub columns: u32,
    /// Se truncada.
    pub truncated: bool,
    /// Variantes geradas.
    pub variants: Vec<TableVariant>,
}

/// Metadados puros de planilha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSet {
    /// Formato real do livro detectado pelo conteúdo.
    pub source_format: TableSourceFormat,
    /// Idioma do documento.
    pub language: Box<str>,
    /// Abas processadas.
    pub sheets: Vec<TableSheet>,
}

/// Metadados puros de código estático.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeSet {
    /// Título opcional (texto puro).
    pub title: Option<Box<str>>,
    /// Linguagem declarada ou `text`.
    pub language: Box<str>,
    /// Número de linhas.
    pub line_count: u32,
    /// Se truncado.
    pub truncated: bool,
    /// Variante HTML.
    pub variant: Box<str>,
}

/// Formato de documento de saída.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentFormat {
    /// Markdown escapado.
    Markdown,
    /// HTML sanitizado `server-side`.
    Html,
    /// PDF validado ou marcado `unverified`.
    Pdf,
    /// DOCX.
    Docx,
    /// ODT.
    Odt,
}

/// Metadados puros de documento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSet {
    /// Formato de entrada declarado/validado.
    pub source_format: DocumentSourceFormat,
    /// Título, quando presente e permitido pela política.
    pub title: Option<Box<str>>,
    /// Idioma, quando presente e permitido pela política.
    pub language: Option<Box<str>>,
    /// Páginas estimadas/observadas.
    pub page_count: Option<u32>,
    /// Perfil PDF alvo, em token estável (ex.: `pdfa-2b`), quando houver saída PDF.
    pub pdf_profile: Option<Box<str>>,
    /// Tratamento de metadados embutidos na receita.
    pub metadata_handling: MetadataHandling,
    /// Formatos gerados.
    pub formats: Vec<DocumentFormat>,
}

/// Estado de uma entrada de arquivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveEntryStatus {
    /// Extraída e publicada em quarentena.
    Extracted,
    /// Recusada por segurança/limite.
    Rejected,
    /// Ignorada explicitamente por política.
    Skipped,
}

/// Entrada de arquivo processada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Índice determinístico na ordem do arquivo.
    pub index: u32,
    /// Tamanho declarado/real.
    pub size: u64,
    /// Digest quando extraída.
    pub digest: Option<Sha256>,
    /// Estado.
    pub status: ArchiveEntryStatus,
    /// Variante publicada.
    pub variant: Option<Box<str>>,
}

/// Metadados puros de arquivo descompactado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveSet {
    /// Entradas processadas.
    pub entries: Vec<ArchiveEntry>,
    /// Se houve falha/recusa parcial.
    pub partial: bool,
}

/// Metadados de exportação com senha (sem nome original nem senha).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordExportSet {
    /// Formato de saída (ex.: `zip-aes256`).
    pub format: Box<str>,
    /// Entradas incluídas.
    pub entry_count: u32,
    /// Tamanho do ZIP.
    pub bytes: u64,
    /// SHA-256 do ZIP.
    pub digest: Sha256,
}

/// Metadados de receita core de cópia validada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopySet {
    /// Tamanho do derivado.
    pub bytes: u64,
    /// `SHA-256` do derivado.
    pub digest: Sha256,
}
