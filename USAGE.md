# USAGE — storage-auy

Guia de composição no root. O contrato normativo é `MODULE.md`; exemplos omitem segredos reais.

## 1. Construir limites, storage e backend

```rust
use std::sync::Arc;
use storage_auy::{
    MemoryBackend, Storage, StorageBackend, StorageLimits, StorageLimitsInput,
};

let limits = StorageLimits::new(StorageLimitsInput {
    max_object_size: 16 * 1024 * 1024,
    max_path_bytes: 512,
    max_metadata_entries: 8,
    max_metadata_key_bytes: 64,
    max_metadata_value_bytes: 256,
    max_metadata_total_bytes: 2048,
    max_list_limit: 1000,
    max_token_bytes: 4096,
    max_ttl_seconds: 86_400,
})?;
let backend: Arc<dyn StorageBackend> = Arc::new(MemoryBackend::new());
let storage = Storage::new(backend, limits);
```

Disco (`--features disk`):

```rust
use std::path::PathBuf;
use storage_auy::{DiskBackend, DiskConfig};

let backend = DiskBackend::open(DiskConfig {
    root: PathBuf::from("/var/lib/auy/store"),
    lock_dir: PathBuf::from("/var/lib/auy/locks"),
    create_missing: false,
    sync_on_commit: true,
    buffer_bytes: 64 * 1024,
})?;
```

S3/RustFS (`--features s3`): `S3Config` exige endpoint HTTPS (ou HTTP loopback explícito),
região, bucket, prefixos `quarantine/`/`ready/`, path-style, credenciais do root, timeout e
`S3TlsMode`; `connect` não lê ambiente. `Capabilities` atuais:
`{ range: true, digest: false, conditional_write: false }`; `put` exige `expected_size` explícito
e `promote` devolve `UnsupportedCapability`. A biblioteca nunca bufferiza o objeto inteiro.

## 2. Ciclo de vida do objeto

- `storage.put(path, Body::from_bytes(bytes), PutOptions { .. })` grava em quarentena, calcula
  SHA-256 e respeita limites/precondições; nunca devolve `Ready`.
- `storage.head(&path)` e `storage.list(ListOptions { .. })` priorizam quarentena sobre ready e
  ordenam por `ObjectPath`.
- `storage.get(&path, GetOptions { range: None })` devolve stream de bytes da quarentena/ready
  conforme precedência; use `GetOptions::full()` para o objeto inteiro.
- `storage.promote(&path, &observed_etag)` só aceita o ETag observado; troca concorrente falha com
  `StateConflict`; retry idêntico é idempotente.
- `storage.delete(&path)` remove quarentena e ready de forma idempotente.

## 3. URLs assinadas (`--features links`)

```rust
use std::sync::Arc;
use storage_auy::{
    AeadTokenCodec, Keyring, PublicBaseUrl, SigningKey, StorageUrls, Ttl, UrlPolicy,
    UrlPolicyParts, WallClock,
};

let keyring = Keyring::new(1, SigningKey::from_bytes(key_bytes))?;
let codec = Arc::new(AeadTokenCodec::new(keyring)?);
let policy = UrlPolicy::new(UrlPolicyParts {
    upload_ttl: Ttl::try_new(300)?,
    download_ttl: Ttl::try_new(60)?,
    max_ttl: Ttl::try_new(86_400)?,
    public_base: PublicBaseUrl::parse("https://files.example.test")?,
})?;
let urls = StorageUrls::new(storage, clock, codec, policy);
let url = urls.upload_url(path, UploadOptions { .. })?;
let claims = urls.verify_upload(url.as_str())?;
```

`UploadUrl`/`DownloadUrl` são opacas e redigidas em `Debug`; o token AEAD vincula operação,
path, expiração, tamanho e metadata. Validação falha antes de tocar o storage; entrega HTTP,
`Cache-Control`, CSP e limites de requisição pertencem ao `router-auy`/root.

## 4. Features e matriz

| Feature | Ativa | Dependências |
|---|---|---|
| `memory` | `MemoryBackend` e `bytes_stream` | nenhuma extra |
| `links` | `AeadTokenCodec`, `Keyring`, `SigningKey` | base64, chacha20poly1305, getrandom, postcard, serde, zeroize |
| `disk` | `DiskBackend`, container e locks | fs2, rustix |
| `s3` | `S3Backend`, streaming e cliente | aws-sdk-s3, tokio, http-body |
| `digest` | worker, plano/outcome, sandbox, `CopyRecipe` | tokio, rustix |
| `digest-image` | `ImageRecipe` (AVIF/WebP/JPEG, 5 larguras) | `digest` + `ffmpeg`/`ffprobe` configurados |
| `digest-audio` | `AudioRecipe` (Ogg/WebM Opus) | `digest` + `ffmpeg`/`ffprobe` |
| `digest-ai-transcribe` | transcrição/legendas opcionais | `digest-audio`, zeroize |
| `digest-pdf` | `PdfRecipe`/`PdfProfile` | `digest` + Ghostscript |
| `digest-sheets` | `SpreadsheetRecipe` (XLSX/ODS/CSV/HTML) | `digest`, calamine, html-auy |
| `digest-video` | `VideoRecipe`/`VideoProfile` | `digest` + `ffmpeg`/`ffprobe` |
| `digest-docs` | `DocumentRecipe` (sanitização/conversão) | `digest`, `digest-pdf`, html-auy |
| `digest-zip` | `ArchiveRecipe` (parser bounded) | `digest`, zip |
| `digest-code` | `CodeRecipe` (HTML estático escapado) | `digest`, html-auy |
| `digest-password-export` | `PasswordExportRecipe` (ZIP AES-256) | `digest`, zip, zeroize |
| `encrypt-at-rest` | `EncryptedBackend`/`EncryptedConfig` | base64, chacha20poly1305, getrandom, postcard, serde, zeroize |

`default = []`; todas as features compilam isoladas e em `--all-features`; `feature.isolation`
garante que `digest` sozinho não puxa calamine/zip/html-auy/aws-sdk-s3. Nenhuma feature muda a
semântica do núcleo; `digest-*` nunca ativa rede/IA sozinho.

## 5. Erros e redação

`Error` é `#[non_exhaustive]` com `code()`, `exit_code()`, `retryable()`, `reproduce()` e `hint()`;
`Display`/`Debug` não imprimem path, token, metadata, credencial ou mensagem do SDK. Em HTTP/CLI o
root projeta o erro no envelope canônico e remove `reproduce`/`hint`/detalhes de backend. O único
erro retentável é `Timeout`.

## 6. Operação

- Temporários de disco ficam em `.staging/` e são limpos em erro/cancelamento; após crash,
  apenas artefatos antigos podem ser removidos com o runbook (`docs/ops/runbook.md`).
- S3/RustFS exige teste de integração explícito (`tests/s3.rs`, `#[ignore]` e variáveis
  `STORAGE_S3_TEST_*` lidas somente no teste). Sem serviço, a evidência é `not_run`.
- Spans usam alvos `auy-storage`/`auy-storage.internal`, módulo `"storage"`, sem argumentos;
  o root instala subscriber/OTLP.


## 7. Digestão: configuração explícita e worker (`--features digest`)

A digestão é opcional e fora do request. O root elege lease, chama `DigestWorker::plan` e
`DigestWorker::execute`, reconcilia o outcome e decide scan/promoção. Nada tem `Default`:
limites, sandbox, ferramentas, paths e origem são explícitos.

```rust
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use storage_auy::{
    CopyRecipe, DigestConfig, DigestJob, DigestLimits, DigestLimitsInput, DigestRecipe,
    DigestWorker, MemoryBackend, NetworkPolicy, SandboxConfig, SandboxConfigInput, Sha256,
    SourceRef, Storage, StorageLimits, StorageLimitsInput,
};

async fn exemplo(path: storage_auy::ObjectPath) -> Result<(), Box<dyn std::error::Error>> {
let storage = Storage::new(
    Arc::new(MemoryBackend::new()),
    StorageLimits::new(StorageLimitsInput {
        max_object_size: 16 * 1024 * 1024,
        max_path_bytes: 512,
        max_metadata_entries: 8,
        max_metadata_key_bytes: 64,
        max_metadata_value_bytes: 256,
        max_metadata_total_bytes: 2048,
        max_list_limit: 100,
        max_token_bytes: 4096,
        max_ttl_seconds: 86_400,
    })?,
);

let limits = DigestLimits::new(DigestLimitsInput {
    max_input_bytes: 16 * 1024 * 1024,
    max_output_bytes: 16 * 1024 * 1024,
    max_total_output_bytes: 64 * 1024 * 1024,
    max_outputs: 32,
    max_workspace_bytes: 128 * 1024 * 1024,
    max_depth: 4,
    max_timeout: Duration::from_secs(120),
})?;

// `wrapper_sha256` é observado pelo root (nunca constante de exemplo em produção).
let wrapper_sha256: Sha256 = observa_sha256_bwrap()?;
let sandbox = SandboxConfig::new(SandboxConfigInput {
    wrapper: PathBuf::from("/usr/bin/bwrap"),
    wrapper_sha256,
    workspace_root: PathBuf::from("/var/lib/auy/digest"),
    network: NetworkPolicy::Deny,
    extra_ro_binds: Vec::new(),
})?;
let config = DigestConfig::new(limits, sandbox, Vec::new())?; // tools vazio para CopyRecipe
let worker = DigestWorker::new(storage.clone(), config)?;

// Origem observada no storage; ETag opaco não é hash.
let info = storage.head(&path).await?;
let source = SourceRef::new(path, info.etag, info.size, info.digest);
let recipe = DigestRecipe::Copy(CopyRecipe::new());
let plan = worker.plan(&source, &recipe)?; // fingerprint/paths determinísticos
let job = DigestJob::new(source, recipe);
let outcome = worker.execute(job).await?;
// `outcome.presentation` é dado puro; derivados ficam em quarentena via Storage::put/CAS.
Ok(())
}
```

- `DigestWorker::sweep_stale(&config)` limpa workspaces `digest-*` órfãos no boot.
- `DigestPlan` inclui `schema_version`, origem `(digest)` ou `(etag, size)`, receita/versão/spec e
  fingerprint; paths de saída são server-generated (sem nome original/extensão do usuário).
- `DigestOutcome` contém variantes, `presentation` pura, `validation` (`Validated` vs `Unverified`
  honesto), `warnings` sanitizados e `outputs` em quarentena (CAS/idempotência); conflito é
  `digest.output_conflict`. Depois do scan, use `DigestWorker::promote_outputs(&outcome)` — ele
  promove `Quarantined` por ETag e reconfere `Ready` por `head` (ETag/tamanho/digest), propagando
  `OutputConflict` sem apagar derivados já promovidos. `PdfRecipe::max_pages` falha fechado: saída
  sem contagem de páginas observável devolve `LimitExceeded` (ADR 0017/0018).
- Erros são `DigestError` sanitizados (`digest.*`, sem path/argv/segredo); `Display`/`Debug`
  redigem entradas sensíveis.
- Ferramentas externas: cada papel (`ffmpeg`, `ffprobe`, `gs`, `transcribe`, ...) exige
  `ToolConfig::new(ToolConfigInput { role, program, version, sha256, timeout, version_arg })`.
  O sandbox exige wrapper absoluto+hash, workspace absoluto, rede explícita e binds apenas
  leitura; ausência/divergência falha fechada, com `env_clear`, argv fixo e kill de grupo.

## 8. Receitas de digestão

Todas recebem origem já observada e publicam derivados por `Storage::put` em quarentena. Habilite só
o que o root precisa:

- **Imagem (`digest-image`)**: `ImageRecipe::mobile_to_2k()` é um preset explícito (AVIF+WebP,
  larguras 360/640/1024/1600/2048, SSIM ≥ 900‰, metadata removida, orientação normalizada);
  `ImageRecipe::try_new(ImageRecipeInput { formats, widths, jpeg_fallback, avif_quality,
  webp_quality, jpeg_quality, quality_threshold_millis, max_pixels, max_frames, strip_metadata,
  normalize_orientation })?` permite política própria. Sem upscale; JPEG só com fallback
  explícito; SVG/HTML/JS/truncado e origem acima de pixels/frames falham; `presentation` traz
  `ImageSet` com dimensões, `source_format` (detectado pelos bytes, nunca a extensão),
  `metadata_handling` (`stripped`/`preserved`) e relatório de qualidade (métrica, limiar,
  aprovação). Nunca expõe EXIF/XMP/GPS cru nem HTML.
- **Áudio (`digest-audio` + `digest-ai-transcribe`)**: `AudioRecipe` explícita escolhe container
  Ogg/WebM Opus e política de metadata (`metadata_handling` no `AudioSet`); transcrição é opcional, requer provider configurado e usa
  rede somente com política explícita. Sem provider, `NotConfigured`/erro honesto; VTT é escapado
  e validado; nenhum PII/prompt/transcript em log. A transcrição é best-effort ou `Require`
  conforme política explícita.
- **PDF (`digest-pdf`)**: `PdfRecipe` exige `PdfProfile` (`PdfA2b`/`PdfUa` etc.) e política
  explícita (`EncryptedInputPolicy`, remoção de conteúdo ativo, max páginas); Ghostscript roda em
  sandbox. Validação externa (`verapdf`/validador configurado) é separada: sem validador, o
  resultado é `Unverified`/`ValidationFailed`, nunca "conforme". Sem rasterização/OCR silenciosa.
  `DocumentSet` traz `source_format = pdf`, `pdf_profile` (token estável, ex.: `pdfa-2b`),
  `metadata_handling = not_controlled` e apenas título/idioma de apresentação; DocInfo/XMP crus
  não são expostos e as limitações ficam em `ValidationReport`.
- **Planilhas (`digest-sheets`)**: `SpreadsheetRecipe` explícita (formato, CSV policy, HTML);
  fórmulas não são executadas; CSV é RFC 4180 UTF-8 com policy de injeção explícita; HTML é
  renderizado com `html-auy` (tabela semântica, cabeçalhos/escopo, região focável, labels).
  Macros VBA rejeitadas; limites de abas/linhas/colunas/células/tamanho. `TableSet.source_format`
  é `xlsx`/`ods` detectado pelo container ZIP, não pela extensão.
- **Vídeo (`digest-video`)**: `VideoRecipe` explícita escolhe `VideoProfile` (WebM/AV1+Opus e/ou
  MP4/H.264+AAC), CRF/bitrate, poster opcional, limites de duração/frames/pixels e política de
  legendas/transcrição (`SubtitlePolicy`); sem upscale; WebVTT sanitizado e validado.
  `VideoSet.metadata_handling` distingue `stripped` de `preserved`.
- **Documentos (`digest-docs`)**: `DocumentRecipe` exige `DocumentInputFormat`, lista explícita de
  `DocumentOutput` (Markdown/HTML/PDF/DOCX/ODT), título/idioma, strip/sanitize e tetos; conversão
  externa em sandbox e HTML sanitizado server-side (sem script/on*/`javascript:`/`data:`), com
  headings/idioma/alt segundo política; `Unverified` para conformidade não validada.
  `DocumentSet` expõe `source_format`, `pdf_profile` quando há saída PDF e `metadata_handling`:
  `stripped`/`preserved` em caminhos puros e `best_effort` quando uma saída externa impede
  prometer remoção completa.
- **Metadados de apresentação (todos os tipos)**: somente allowlist fechada — `source_format`,
  `metadata_handling` (`stripped`/`best_effort`/`preserved`/`not_controlled`), `pdf_profile`,
  dimensões/duração/abas/faixas/qualidade. Metadados brutos/PII (EXIF/GPS/XMP/tags/container,
  nomes internos de ZIP, propriedades de planilha) nunca entram no outcome; o root decide o que
  projetar. Enums são `#[non_exhaustive]` e têm `as_str` estável (ADR 0019).
- **ZIP (`digest-zip`)**: `ArchiveRecipe`/`ArchivePolicy` explícitos (limites de entradas/bytes/
  razão/profundidade, política de cifra `Reject`/`SkipWithReport`, aninhamento); parser em
  processo bounded, sem executar entradas, rejeitando traversal/absoluto/symlink/duplicatas;
  extrai cada entrada como derivado em quarentena e relatório parcial em falha.
- **Código (`digest-code`)**: `CodeRecipe` explícita (título, linguagem allowlist, limites de
  bytes/linhas, números de linha, quebra/wrap); gera HTML estático escapado com `html-auy`, sem
  `<script>`, evento, `@import`/URL externa, `tabindex` com números de linha, contraste não
  dependente de cor; nunca executa o código.
- **Exportação com senha (`digest-password-export`)**: `PasswordExportRecipe::new(
  PasswordExportFormat::ZipAes256, ExportPassword::try_new(secret)?)?` gera ZIP AES-256 com
  entrada única `content.bin` em quarentena; senha é opaca/zeroizada, sem `Debug`/`Display`/
  `Clone`/`Default`/`From`; erro de senha errada/vazia é genérico e não ecoa segredo. É
  compatibilidade de exportação, **não** substitui `encrypt-at-rest`.

## 9. Criptografia em repouso (`--features encrypt-at-rest`)

`EncryptedBackend` implementa `StorageBackend` e envolve qualquer backend (inclusive
`MemoryBackend`/`DiskBackend`/`S3Backend`), sem alterar `Storage` nem o contrato de URLs:

```rust
use std::sync::Arc;
use storage_auy::{
    EncryptedBackend, EncryptedConfig, EncryptedConfigInput, EncryptedKeyring, MemoryBackend,
    Storage,
};

let keyring = EncryptedKeyring::new(1, chave_ativa_32b)?; // opcional: .with_previous(kid, chave)
let config = EncryptedConfig::new(EncryptedConfigInput {
    keyring,
    layout_key: chave_layout_32b, // separada; nunca reutilize a chave AEAD do token
    namespace: "default".into(),
    chunk_bytes: 64 * 1024,
    max_object_size: 64 * 1024 * 1024,
})?;
let backend = EncryptedBackend::new(Arc::new(MemoryBackend::new()), config)?;
let storage = Storage::new(Arc::new(backend), storage_limits);
```

- Cada chunk usa XChaCha20-Poly1305 com AAD/versão/kid; truncamento ou chunk adulterado falha;
  `range` decifra só chunks cobertos; `Debug` redige chaves/namespace.
- Nome físico é PRF (namespace+path lógico) sem path, nome, extensão, mídia ou estado; `head`/list
  devolvem metadados do plano lógico sem vazar plaintext. Teto v1 é `max_object_size` (buffer).
- Rotação: `EncryptedKeyring::with_previous(kid, chave)` mantém chave anterior para leitura;
  `reencrypt` explícito grava nova versão/kid. Em `Ready`, a rotação usa estágio em quarentena +
  `promote` com reconferência de ETag — janela de corrida residual documentada na ADR 0005.
- `encrypt-at-rest` é independente de `digest`: você pode cifrar `content` e publicar derivados
  também cifrados usando o mesmo backend; senha ZIP não ativa nem substitui esta feature.

## 10. Limitações e garantias explícitas

| Assunto | Garantia | Limitação/`not_run` |
|---|---|---|
| Sandbox | wrapper+hash+versão, stack fixo, `env_clear`, rede negada, kill de grupo | depende de `bwrap` presente; ausência falha fechada |
| Fencing | ETag/tamanho reconferidos antes/depois e antes de publicar | ETag S3 é opaco; sem CAS S3 real neste marco |
| Derivados | quarentena via `Storage::put`/CAS/idempotência; path server-generated; `DigestWorker::promote_outputs` promove/reconfere idempotente | scan/página são do root |
| HTML/IA | sanitização server-side, sem rede/IA por padrão, sem HTML/JS no storage | revisão AT/navegador e provedor IA real `not_run` |
| PDF/Office | perfis/validação explícitos; `Unverified` honesto | `verapdf`/PDF-UA real, LibreOffice real e compatibilidade Office `not_run`/ignorada |
| ZIP/senha | parser bounded; AES-256 compatível; senha opaca | decifração ZIP hostil fora; ZIP não é at-rest |
| At-rest | AEAD/chunk/AAD/rotação/PRF de nome | S3 real `not_run`; benchmark de overhead do núcleo/memória em `docs/evidence/overhead.md`, at-rest sem benchmark; bufferiza até `max_object_size` |
| Ferramentas | versão/licença/opções em ADR 0008–0015 | paths/versões/hashes são configuração do root/ambiente |

## 11. Testes e verificação

```sh
./tools/verify.sh        # fmt, clippy all/min, doc, tests all/min, UI core+digest, features 15, isolation, package dry-run
cargo test --locked --all-features --test digest_image   # exemplos por fatia: digest_{image,audio,pdf,sheets,video,docs,zip,code}
cargo test --locked --all-features --test encrypt_at_rest --test digest_export
cargo test --locked --all-features --test observability --test telemetry_timing \
  --test telemetry_zero_cost --test telemetry_redaction --test telemetry_boundary
cargo bench --locked --no-default-features --bench overhead   # evidência em docs/evidence/overhead.md
cargo bench --locked --features memory --bench profile_ops
```

Ferramentas reais que dependem do host ficam em testes `#[ignore]` (FFmpeg/ImageMagick/Ghostscript/
LibreOffice/`7z`); evidência de execução local por fatia está em `docs/evidence/`. S3/RustFS real
usa `STORAGE_S3_TEST_*` somente no teste `ignored`.
