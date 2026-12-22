# storage-auy — digestão e otimização de assets (extensões opcionais)

**Status: implementado (etapa 5).** adendo de desenho histórico; decisões vigentes em `docs/adr/0004`–`0015` e evidências em `docs/evidence/`. Não é contrato. Depende de
[`00-superficie.md`](00-superficie.md), [`01-web.md`](01-web.md),
[`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md) e
[`04-padroes-e-commons.md`](04-padroes-e-commons.md). Contrato público e `MODULE.md` continuam
sendo a autoridade; a ordem executável está em
[`12-digestao-e-otimizacao.md`](12-digestao-e-otimizacao.md).

## 0. Decisão arquitetural

Digestão/otimização **não entra no contrato nem no caminho de request do storage**. O núcleo
continua sendo bytes, quarentena, capacidades, URLs e backends; ferramentas pesadas (AVIF/WebP,
FFmpeg, LibreOffice/Pandoc, Ghostscript/OCR, transcrição por IA) e execução de processos não podem
contaminar o contrato, a compilação padrão ou o orçamento de três costuras
(`StorageBackend`, `WallClock`, `TokenCodec`).

**Decisão:** extensões opcionais no mesmo crate, atrás de features **desligadas por padrão**, com:

- `digest` (base): tipos puros de receita/plano/limites/erros, sem I/O e sem ferramenta;
- `digest-*` (uma feature por mídia): adaptadores de mundo concretos e ferramentas externas
  explicitamente configuradas pelo root; nenhuma nova porta pública de contrato;
- `DigestWorker` (opcional, em `digest`): adaptador de mundo que recebe `Storage`, `DigestConfig`
  explícito e executa **um** trabalho já reivindicado pelo root; o root é dono de fila, lease,
  retry, quota, identidade, autorização, scanner e auditoria (`db-auy`/`log-auy`);
- `encrypt-at-rest`: `EncryptedBackend` envolvendo qualquer `StorageBackend` (mesma porta, sem
  costura nova);
- `digest-password-export`: geração de arquivo com senha de abertura usando container padrão,
  como trabalho opcional, sem guardar senha.

Se a extensão crescer em dependências, ownership ou necessidade de portas próprias, a extração
para crate/worker separado (com `MODULE.md` e orçamento de costuras próprios) é o gatilho de ADR;
não se adiciona uma quarta porta ao contrato do storage para "resolver" isso.

Consequências:

- `--no-default-features` continua compilando e testando o contrato sem nenhuma dependência de
  digestão/criptografia de assets; cada feature é aditiva e não muda semântica do núcleo.
- Dependências pesadas (bibliotecas de imagem/áudio/vídeo/PDF/planilha/zip/highlighting e
  `html-auy` para HTML de planilha/código/documento) ficam em features `digest-*`; o núcleo não
  importa `html-auy`/`router-auy`/`agent`. A exceção explicitada: os adaptadores `digest-sheets`,
  `digest-code` e `digest-docs` podem compor `html-auy` atrás da feature e de ADR, porque o
  adaptador é mundo e o contrato do storage não depende dele.
- Ferramentas externas são escolhidas no composition root (`ToolConfig` com caminho absoluto,
  versão esperada, hash do binário/wrapper e opções fixas); a biblioteca não procura binário em
  `PATH`, não usa shell, não recebe URL/caminho/credencial do chamador e não executa código do
  asset. O worker exige **sandbox fail-closed**: sem wrapper/isolamento disponível, falha com
  `digest.sandbox_unavailable`; nunca executa parser hostil sem contenção.
- Nenhum tipo de protocolo/HTML/telemetria proprietária entra no contrato: `DigestOutcome`
  devolve metadados puros; `html-auy`/root/template emitem HTML; protobuf, MCP/A2A/WebMCP/AG-UI
  e OTLP ficam no root/worker/adaptador (ver §5.2).
- O código da biblioteca continua `#![forbid(unsafe_code)]`; se um codec exigir FFI, `pre_exec`
  ou bindings C, ele vai para wrapper/processo externo ou crate/worker separado com ADR, nunca
  para o núcleo do storage.

## 1. Modelo de derivados, jobs e proveniência

- **Todo derivado é um objeto normal do storage.** Original e derivados passam por `Storage::put`
  → `Quarantined` → scanner/política do root → `Storage::promote(path, observed_etag)` →
  `Ready`. Não existe `DerivedState`, terceiro estado nem escrita direta em `Ready`. O root pode
  ter política de autoaprovação para uma transformação segura e validada, mas ela ainda usa
  `promote` observado; o storage não conhece "scanner" nem "receita".
- **Relação origem→derivado** fica no root (`db-auy`/manifesto), não no contrato do storage:
  `source_path`, `source_etag`, `source_digest` (quando observável), `recipe_id`/versão,
  `tool_version`/`args_hash`/hash do binário, `output_path`, `output_etag`, `status`,
  `validation`, `presentation` (metadados puros do §2.1). Nada de path de usuário em span/erro;
  nome original/extensão ficam em metadata do root, nunca no path canônico nem no nome físico
  com `encrypt-at-rest`.
- **Assíncrono e sob demanda:** o upload responde `Quarantined` cedo; o root enfileira um
  `DigestJob { source, observed_etag, recipe, options? }` ou chama o worker a partir de
  operação/política explícita. Nenhuma digestão roda dentro do request de upload/download. O root
  controla concorrência, lease, timeout, retry, cancelamento e quota; o storage não guarda fila.
- **Idempotência/dedup e publicação atômica:** a chave lógica é `(source_digest, recipe_id,
  recipe_version, variant_spec)`. Se `source_digest` não for observável, o plano registra
  explicitamente a alternativa `(source_etag, source_size)`; ETag opaco nunca é tratado como
  hash de conteúdo. A saída é escrita em staging próprio e publicada com `If-None-Match: *`/CAS
  equivalente, depois `promote(path, observed_etag)`. Dois workers concorrentes não sobrescrevem
  saída: um vence; o outro verifica manifesto/digest e devolve idempotência ou
  `digest.output_conflict`. Origem com ETag/digest mudado durante o trabalho falha com
  `digest.source_changed`, sem publicar saída parcial. `DigestPlan` e `DigestOutcome` têm
  `schema_version`; `DigestOutcome` inclui os metadados de apresentação/qualidade do §2.1.
- **Proveniência:** o `DigestOutcome` devolve manifesto com receita/versão, ferramenta/versão,
  hash de binário/argumentos, entradas/saídas, validação e avisos; o root persiste no
  `db-auy`/`log-auy`. O storage não cria `SemanticNode`, `ScanVerdict` ou tabela de derivados.
- **Limites explícitos:** `DigestLimits` (bytes de entrada/saída/temporários, pixels, duração,
  páginas, entradas de zip, linhas/células, CPU/tempo, concorrência, workspace, saídas totais)
  sem `Default`, finitos e validados no root; a receita não pode ampliá-los. Cancelamento/erro
  usa `DropGuard` para remover workspace/temporários e nunca deixa derivado parcial; crash/
  SIGKILL é coberto por varredura de workspaces antigos no boot do worker/root. Com
  `encrypt-at-rest`, temporários decifrados têm política explícita (tmpfs/volume cifrado, 0700,
  expurgo) e nunca usam nome original.
- **Modelo de ameaça:** parser/codec é hostil; considerar RCE/corrupção de memória, zip bomb,
  polyglot, mXSS, SSRF via provider, exaustão de CPU/RAM/disco, path traversal, symlink e
  exfiltração por logs/erros. A defesa é processo isolado, limites, allowlist e falha fechada
  (§5), não confiança no formato de entrada.

## 2. API opcional e erros

```rust
// feature `digest` (puro): sem I/O, sem ferramenta
pub struct DigestConfig { /* workspace, ToolConfigs, DigestLimits, TranscriptionConfig? */ }
pub struct DigestJob { /* source: SourceRef, recipe: DigestRecipe */ }
pub struct DigestRecipe { /* enum fechado: Image/Audio/Pdf/Spreadsheet/Video/Document/Archive/Code/PasswordExport */ }
pub struct DigestPlan { /* schema_version, source_fingerprint, recipe_id/versão, outputs esperados */ }
pub struct DigestOutcome {
    /* schema_version, plan, tool_versions, inputs, outputs, presentation, validation, warnings */
}
pub enum PresentationMetadata { /* Image(ImageSet)/Audio(AudioSet)/Video(VideoSet)/Table(TableSet)/Code(CodeSet)/Document(DocumentSet) */ }
pub enum DigestError { /* code estável digest.*, source opcional, sem path/segredo */ }

// feature `digest` (mundo concreto; sem porta pública nova)
pub struct DigestWorker { /* Storage, DigestConfig */ }
impl DigestWorker {
    pub fn new(storage: Storage, config: DigestConfig) -> Result<Self, DigestError>;
    pub fn plan(&self, job: &DigestJob) -> Result<DigestPlan, DigestError>;
    pub async fn execute(&self, job: &DigestJob) -> Result<DigestOutcome, DigestError>;
}
```

- `DigestWorker` é adaptador/worker, não um `Storage` alternativo: recebe `Storage` e configuração
  validada; não abre rota, não instala subscriber, não lê ambiente, não escolhe backend nem
  ferramenta por request. O root chama `execute` em worker/fila própria; testes injetam
  executáveis falsos/`DigestConfig` de teste via caminho explícito.
- Os tipos públicos desta seção são superfície da feature, não uma porta/trait nova: entram em
  `MODULE.md → public.contracts` e em `docs/ref/api.txt` com a feature correspondente; o gate
  `surface.exports` fecha a lista com `cargo public-api`.
- `DigestError` tem `code()` no formato `digest.*` (`digest.unsupported_recipe`,
  `digest.tool_unavailable`, `digest.tool_version_mismatch`, `digest.tool_failed`,
  `digest.tool_timeout`, `digest.sandbox_unavailable`, `digest.limit_exceeded`,
  `digest.validation_failed`, `digest.source_changed`, `digest.output_conflict`,
  `digest.cancelled`, `digest.transcription_failed`, `digest.export_failed`),
  `exit_code()`/`retryable()` coerentes com o padrão (retry só para timeout/tool transitória
  declarada), `reproduce()`/`hint()` sem segredo/path; não vaza stderr bruto da ferramenta. O
  envelope HTTP/CLI é projeção do root.
- **Sem defaults silenciosos:** todas as receitas/config/limites são escolhas explícitas; presets
  têm nome (`ImageRecipe::mobile_to_2k()`, `PdfRecipe::archive_a2b()`, etc.) e valores documentados,
  não são `Default`. Senha de exportação é `ExportPassword` opaco (sem `Debug`/`Display`/`Clone`,
  `try_new` rejeita vazio; zeroize); nunca é campo de metadata/log/span.
- **Versão e compatibilidade:** `DigestPlan`/`DigestOutcome` carregam `schema_version`; variantes
  de receita/erro adicionadas por feature usam caminho compatível (`#[non_exhaustive]` ou tipos
  por feature) e testes de contrato; o formato persistido no root é versionado, não inferido do
  nome do arquivo.
- **Provas de compilação:** `DigestConfig`/`DigestLimits`/receitas sem `Default`,
  `DigestWorker::new` exige `Storage`+`config`, `ExportPassword` não constrói de `&str` vazio,
  `EncryptedBackend::new` exige `inner`+`EncryptedConfig` (sem fallback); fixtures UI próprias da
  feature (`tests/ui_digest.rs`), com `--features` correspondentes e `.stderr` revisado sob
  `1.100.1`. Garantia de entrada dinâmica (arquivo malicioso, tamanho, senha errada) é runtime.

### 2.1 Metadados de entrega, HTML e acessibilidade

O worker **não emite HTML**; ele devolve dados puros para o root/`template-auy`/`html-auy`
montarem a apresentação. `PresentationMetadata` é parte do `DigestOutcome` (feature `digest`) e
não altera o contrato do storage. A base de apresentação segue `optimize-image-priority`,
`responsive-table`, `sanitize-untrusted-html` e `lazy-load-video-and-audio` do
`modern-web-guidance`, além de WCAG 2.2 AA/HTML semântico:

- `ImageSet { source_width, source_height, source_format, metadata_handling, variants,
  quality_reports }` com `ImageVariant { variant, format, width, height, bytes, path, media_type }`;
  `source_format` vem dos bytes/`ffprobe`; `quality_reports` registram métrica (SSIM/equivalente),
  valor, limiar e aprovação.
- `AudioSet { duration_ms, metadata_handling, variants, tracks }` e
  `VideoSet { source_width, source_height, duration_ms, metadata_handling, variants, tracks,
  poster }`; `MediaTrack` distingue legenda/transcrição com idioma, rótulo e path sanitizado.
  Texto de IA/OCR é dado não confiável.
- `TableSet { source_format, language, sheets }` com `TableSheet { name, rows, columns,
  truncated, variants }`; `CodeSet { language, title, line_count, truncated, path }`;
  `DocumentSet { source_format, title, language, page_count, pdf_profile, metadata_handling,
  formats }`, com validação/limitações em `ValidationReport`.
- Allowlist de apresentação (`MetadataHandling`, `ImageSourceFormat`, `TableSourceFormat`,
  `DocumentSourceFormat`; ADR 0019): formato real/declarado e política de metadados sem expor
  EXIF/XMP/GPS, DocInfo/XMP, tags/container ou nomes internos; enums `#[non_exhaustive]` com
  `as_str` estável. O root decide o que projetar em JSON/UI; HTML continua fora do worker.

Regras de consumo (root/template; não storage):

- Imagem: `<picture>` com `AVIF`/`WebP` (e `JPEG` só como fallback **explícito** da receita),
  `srcset` em largura, `sizes` definido pelo layout, `width`/`height` intrínsecos e `decoding=
  "async"`. `fetchpriority="high"` somente no candidato a LCP (no máximo 1–2), nunca junto com
  `loading="lazy"`; abaixo da dobra usar só `loading="lazy"`; não usar `fetchpriority="low"` em
  imagem lazy comum nem `fetchpriority="auto"`. `alt` vem do conteúdo/usuário, nunca é inventado
  pelo worker.
- Mídia: `<video width height controls poster preload>` com `<track kind="captions" srclang
  label>`; `<audio loading="lazy" controls>`; transcrição em texto/HTML acessível associada
  (`aria-details`/`details`). `loading="lazy"` em mídia é melhoria progressiva (Chrome/Edge 150;
  Firefox/Safari caem em `preload`), então o root deve usar `preload="none"`/`"metadata"` e,
  se exigir corte estrito, fallback `IntersectionObserver`. Autoplay só mudo/curto, com
  `prefers-reduced-motion` e controle de pausa/volume (WCAG 1.4.2).
- HTML gerado (planilha/código/documento): estático, sem JS/CodeMirror, sem recursos remotos;
  CSS fixo/hashed (inline só com hash CSP); tabela semântica/responsiva; código em `<pre><code>`;
  limites de linhas/colunas/páginas e chunking; compressão Brotli/gzip só para texto.
- CSP/headers: cada classe de HTML gerado tem CSP testada em navegador (ex.: `default-src 'none'`,
  `script-src 'none'`, `form-action 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`,
  `sandbox`; `style-src` com hash/`'self'` conforme o CSS emitido), `nosniff`,
  `Content-Disposition` coerente e `Referrer-Policy: no-referrer`. Não presumir que
  `sandbox` + `style-src 'self'` funciona sem prova de renderização.
- `sizes`, escolha de LCP, `alt`, `loading` e `fetchpriority` são decisões de página/layout; o
  storage/digest só fornece metadados determinísticos. PDF/UA, documentos e HTML gerados também
  registram `title`/`language`/alt/ordem de leitura ou marcam `unverified`.

## 3. Features e receitas iniciais

| Feature | Depende | Entrega | Dependências/ferramentas (opt-in, ADR) |
|---|---|---|---|
| `digest` | — | tipos puros, plano/outcome/limites/erros, `DigestConfig`/`DigestWorker`, runner sandbox fail-closed | sem codecs pesados; processo sem shell |
| `digest-image` | `digest` | AVIF + WebP (+ JPEG fallback explícito); 5 larguras ≤2048 px; metadados de apresentação/qualidade | biblioteca de imagem/AVIF/WebP ou ferramenta externa explícita |
| `digest-audio` | `digest` | Opus (Ogg/Opus; WebM/Opus opcional explícito), metadados limpos/tracks acessíveis | libopus/FFmpeg ou equivalente |
| `digest-ai-transcribe` | `digest` | transcrição + WebVTT sanitizado/plain/Markdown; provedor/egress explícitos | cliente HTTP/provider configurado no root; **sem rede por padrão** |
| `digest-pdf` | `digest` | PDF/A-2b, PDF/A-3b e PDF/UA (perfil explícito) com validação independente | Ghostscript/OCRmyPDF/vereador de conformidade ou equivalente |
| `digest-sheets` | `digest` (+ `html-auy` no adapter) | CSV por aba + tabela HTML semântica/responsiva | parser de planilha; `html-auy` |
| `digest-video` | `digest` | AV1/WebM (e MP4/H.264 explícito), resoluções, legendas VTT, poster, metadados | FFmpeg/ffprobe; sem DRM/multipart |
| `digest-docs` | `digest` (+ `html-auy` no adapter) | Markdown, HTML sanitizado server-side, PDF, DOCX, ODT | Pandoc/LibreOffice headless/validador |
| `digest-zip` | `digest` | extração segura; cada entrada entra no pipeline padrão do storage | parser de zip em stream; sem shell |
| `digest-code` | `digest` (+ `html-auy` no adapter) | HTML estático acessível do código, **sem executar/JS** | highlighter server-side |
| `digest-password-export` | `digest` | arquivo com senha de abertura (compatibilidade) | ZIP AES-256 padrão (`zip`/equivalente); KDF legado documentado |
| `encrypt-at-rest` | núcleo | `EncryptedBackend` opaco, sem nome/extensão/estado em claro | chunks AEAD + id físico via PRF/HMAC/SIV ou índice cifrado; zeroize |

Matriz de compilação: `--no-default-features` (contrato), cada `digest-*` individualmente,
`encrypt-at-rest`, `--all-features` e `cargo hack`/loop de features; ferramenta externa ausente
não vira teste verde — testes de adaptador real usam container/CI com ferramenta ou registram
`not_run` explícito; testes de orquestração usam executável falso temporário e argumentos fixos.

### 3.1 Imagens (`digest-image`)

- Receita explícita `ImageRecipe`: formatos `[Avif, Webp]` e fallback `Jpeg` opcional/explícito,
  larguras `ImageWidths` (preset nomeado `MOBILE_TO_2K` com 5 larguras: `360, 640, 1024, 1600,
  2048`; `2048` significa 2048 px reais, sem upscale e gerando menos variantes se a origem for
  menor), qualidade por formato explícita, `strip_metadata`, `normalize_orientation`; saída =
  cada largura × formato (`5×2 = 10` no preset), nome/path gerados pelo servidor, nunca o nome
  original. Mínima perda visual é requisito de avaliação: métrica (SSIM/Butteraugli/equivalente),
  limite e aprovação registrados em `ImageVariant.quality_report`, sem prometer bytes idênticos
  entre versões de encoder.
- Segurança: allowlist raster (PNG/JPEG/WebP/AVIF/GIF estático/animated com limite de frames);
  **rejeitar SVG/HTML/JS**; limite de pixels/dimensão/frames e memória; decoder isolado com
  timeout; rejeitar imagem truncada/bomba; EXIF/GPS removidos conforme receita explícita
  (preferir remoção no preset); nunca sobrescrever o original; saída em quarentena; `ImageSet`
  alimenta `<picture>`/`srcset`/`sizes`/`width`/`height` no consumidor (§2.1).

### 3.2 Áudio e transcrição (`digest-audio`, `digest-ai-transcribe`)

- `AudioRecipe` explícita: saída `OggOpus` (e `WebmOpus` se pedido), taxa de amostra/canais/bitrate
  ou VBR explícitos, limite de duração/tamanho, política de metadados; sem upscale de áudio;
  biblioteca/ferramenta fixada por versão. Opus moderno não promete compatibilidade com players
  antigos; o root decide se oferece fallback, não o adapter silenciosamente. `AudioSet` expõe
  duração/container/codec e `MediaTrack` para transcrição; o root emite `controls`, `loading=
  "lazy"` quando fora da dobra (progressivo) e transcrição acessível (`aria-details`/`details`).
- Transcrição é feature separada e **nunca implícita**: `TranscriptionConfig` exige provedor
  concreto (local ou endpoint HTTP), idioma/política de privacidade, timeout/limite, egress
  permitido e `TranscriptionPolicy::Require|BestEffort` explícito. `Require` falha o job se a
  transcrição falhar; `BestEffort` registra `transcription_failed` no manifesto e ainda entrega
  o áudio se a política permitir. Sem rede por padrão; credenciais vêm de provider do root;
  áudio/PII não entra em log/span; provedor/modelo/versão/retenção ficam no manifesto. Saídas:
  WebVTT (padrão web, cues sanitizados, `srclang`/`label` no consumo) e, explicitamente,
  SRT/texto/Markdown; texto da IA é dado não confiável, escapado/limitado, sem HTML ativo; IA
  não é determinística — idempotência usa manifesto/versão, não igualdade de bytes.

### 3.3 PDF (`digest-pdf`)

- Perfis explícitos `PdfProfile`: `PdfA2b`, `PdfA3b`, `PdfUa1`/`PdfUa2` conforme disponibilidade
  real do validador; "PDF/AB" não é norma — o consumidor escolhe PDF/A (arquivo) e/ou PDF/UA
  (acessibilidade). Cada perfil exige validação independente (ex.: veraPDF/validador declarado);
  sem validador, o manifesto marca `validation: unverified` e o derivado **não** é promovido como
  "acessível/arquivístico" pelo root (pode ficar em quarentena/reportado). Nunca se afirma
  conformidade sem artefato de validação.
- Acessibilidade não é só validador: PDF/UA exige conteúdo marcado, ordem de leitura, título,
  idioma e texto alternativo; conversão não inventa alt text nem corrige ordem de leitura. Se
  a receita/entrada não fornecer esses dados, registrar `unverified`/limitação e não anunciar
  conformidade; OCR não “resolve” estrutura/alt por si.
- Segurança: entrada somente PDF; PDF criptografado exige política/senha explícita ou é rejeitado;
  remover JavaScript, ações de launch, arquivos embutidos e formulários ativos; OCR opcional se
  receita pedir (idioma/qualidade explícitos); não rasterizar silenciosamente para "resolver";
  metadados/PII conforme política; preservar o original; executar ferramenta em sandbox/timeout;
  o texto/estrutura resultante é dado não confiável até validação.

### 3.4 Planilhas (`digest-sheets`)

- Receita explícita `SpreadsheetRecipe`: abas selecionadas ou todas, `CsvPerSheet` (UTF-8, RFC
  4180, delimitador/quoting explícitos; um CSV por aba, nomes server-generated) e/ou
  `AccessibleHtmlTable` (um documento/tabela por aba ou combinado, com `<caption>`, `<thead>`,
  `<tbody>`, `<th scope>`/cabeçalhos de linha, sem scripts/estilos livres, via `html-auy`).
- HTML acessível/responsivo: wrapper com `role="region"`, `aria-labelledby` apontando para o
  caption e `tabindex="0"` para rolagem por teclado; cabeçalhos fixos (`position: sticky`);
  adaptação por `@container` com layout empilhado e rótulos acessíveis associados às células,
  preservando `rowspan`/`colspan`, unidades e cabeçalhos de linha; testar com teclado e leitor
  de tela. `TableSet` registra caption, idioma, linhas/colunas, truncamento/chunking; tabelas
  muito grandes são divididas/rejeitadas por limite. CSV é entrega de dados, não equivalente
  acessível da tabela HTML.
- Segurança/acessibilidade: macros (`xlsm`/`docm`) rejeitadas; fórmulas **não** são executadas e
  não se busca conteúdo externo; ler valores/células limitadas (abas, linhas, colunas, células,
  bytes); escapar todo conteúdo; não confiar em links/HTML embutidos; ordem determinística;
  neutralização de CSV injection (células iniciadas por `= + - @`) é política explícita
  (`CsvPolicy`), não mutação silenciosa; HTML é tabela de dados, não planilha interativa; cor
  nunca é o único sinal.

### 3.5 Documentos gerais (`digest-docs`)

- Receita explícita `DocumentRecipe`: entradas allowlist (DOCX/ODT/RTF/TXT/Markdown/EPUB/HTML
  sanitizado; formatos com macro rejeitados ou convertidos com macros removidas — política
  explícita), saídas `Markdown`, `Html`, `Pdf(PdfProfile)`, `Docx`, `Odt` (OpenDocument; ODS/ODP
  só com receita própria/ADR). Usa ferramentas isoladas (Pandoc/LibreOffice headless/validador)
  com caminho/versão/hash explícitos, sem shell/rede e com diretório de trabalho temporário.
- HTML de saída é sanitizado **no servidor** por allowlist (sem scripts/iframes/forms/event
  handlers/recursos remotos), com parser/serializador dedicado e vetted, separado do builder
  `html-auy`; evitar parse→serialize repetido (mXSS) e nunca usar `innerHTML`. A Sanitizer API
  nativa (`setHTML()`/`Sanitizer`) é client-side e tem suporte limitado (Safari ausente); só
  pode ser fallback de preview com DOMPurify feature-detectado, nunca a única defesa. CSP/
  `nosniff`/`sandbox` são defesa adicional. `Markdown` desabilita HTML cru ou passa pelo mesmo
  allowlist; anexos/objetos embutidos removidos; links externos não são buscados; documentos
  cifrados exigem política explícita; limites de tamanho/páginas/tempo; metadados/PII conforme
  receita; PDF reaproveita `PdfProfile` e sua validação; original preservado.
- Acessibilidade do HTML/documento: `title`, `lang`, hierarquia de headings, landmarks, tabelas
  semânticas, alt text e links descritivos; DOCX/ODT/PDF registram limitações de acessibilidade
  quando o insumo não fornece estrutura/alt; não inventar conteúdo alternativo.

### 3.6 Vídeo (`digest-video`)

- Receita explícita `VideoRecipe`: saídas declaradas (inicialmente `WebmAv1Opus`; `Mp4H264Aac`
  só se pedido, sujeito a codecs disponíveis), escada de resoluções/bitrate/CRF explícita, sem
  upscale, `faststart` para MP4, limite de duração/resolução/frames/tamanho e concorrência;
  FFmpeg/ffprobe com caminho/versão/hash/args fixos, sandbox/timeout, sem GPU por padrão (GPU é
  configuração explícita/ADR). HLS/DASH/DRM ficam fora até ADR própria; `VideoSet` expõe
  dimensões, duração, codecs, poster e tracks para o root montar `<video>`/`<source>`/`<track>`.
- Legendas: faixas existentes são normalizadas para WebVTT sanitizado (sem HTML ativo); nova
  transcrição usa `digest-ai-transcribe` com política explícita; muxing WebM/MP4 ou sidecar VTT
  é escolha da receita; poster/thumbnail é derivado normal (imagem/still) quando pedido;
  metadados removidos conforme receita; original preservado; sem transcodificação em request.
- Consumo web: `<video width height controls poster preload>` com `<track kind="captions"
  srclang label>`; `loading="lazy"` só fora da dobra (progressivo, Chrome/Edge 150; fallback
  por `preload`/`IntersectionObserver`); autoplay apenas mudo/curto com `prefers-reduced-motion`
  e controle de pausa/volume (WCAG 1.4.2); sem JS de player próprio.

### 3.7 Arquivos ZIP (`digest-zip`)

- `ArchiveRecipe` explícita: extrair entradas como objetos normais (`Storage::put` em quarentena,
  depois scanner/promote), com nomes/paths gerados pelo servidor; nome original só metadata.
  Limites obrigatórios: número de entradas, bytes totais descompactados, razão de compressão,
  tamanho de nome, profundidade de zip aninhado (aninhado só se explicitamente permitido),
  timeout/memória, saídas totais; leitura em stream, sem carregar o arquivo inteiro.
- Segurança: rejeitar/skip com relatório para `..`, caminho absoluto/drive/UNC, `\`/controle,
  symlink/hardlink, duplicata ambígua, entrada cifrada sem política/senha explícita; nunca
  escrever fora do workspace; nunca executar conteúdo; cada entrada tem seu próprio estado e
  tipo detectado; falha de uma entrada registra resultado parcial/erro no manifesto, sem
  fingir extração completa nem all-or-nothing; ZIP malicioso/poliglota é dado não confiável;
  staging/CAS, `DropGuard` e varredura de crash/órfãos; não seguir symlink; saídas em quarentena.

### 3.8 Código (`digest-code`)

- `CodeRecipe` explícita: entrada textual UTF-8 (limite de bytes/linhas; binário/controle
  rejeitado ou escapado), linguagem declarada (ou mapeada explicitamente pelo root; desconhecida
  vira texto puro, sem adivinhação perigosa), saída HTML estático via `html-auy`/highlighter
  server-side: `<pre><code>` com spans de token e classes CSS estáticas, números de linha
  opcionais; **nunca** JavaScript/CodeMirror em runtime, nunca `innerHTML` sem escape, nunca
  executar/compilar o código, sem shell/rede, sem importar recursos externos; HTML final é dado
  (se servido, sandbox/CSP do router); CSS é estático e sem `@import`/URL livre; testar payloads
  `</code><script>`, atributos, Unicode/controle. A saída é um derivado em quarentena como
  qualquer outro; não há "preview executável" nem handler de execução.
- Acessibilidade do HTML de código: classes de token com contraste AA e sem cor como único sinal;
  números de linha `aria-hidden`/fora do texto copiado ou coluna separada; linhas longas em
  região rolável focável com nome acessível ou `pre-wrap` explícito; `lang`/classe de linguagem
  quando conhecida; `CodeSet` fornece `language`/`title`/`line_count`/truncamento.

## 4. Encriptação/obfuscação e exportação com senha

### 4.1 `encrypt-at-rest` (opcional; ingestão sempre cifrada/ofuscada)

- `EncryptedBackend` implementa `StorageBackend` envolvendo outro backend (disk/S3/memory);
  `Storage`/URLs/estado não mudam. Config explícita `EncryptedConfig` (keyring KEK, chave de
  layout separada, tamanho de chunk, rotação, limites) sem `Default`; chaves vêm do root, nunca
  de ambiente/log, `Debug` redigido, zeroize; sem fallback para texto claro.
- **Id físico opaco (ADR 0005 fecha a construção):** usar PRF determinístico com chave de layout
  separada (`HMAC-SHA-256(layout_key, "storage.id.v1\0" || namespace || ObjectPath)`) ou AEAD
  determinístico (AES-SIV) ou índice cifrado autenticado; **nunca** XChaCha20-Poly1305 comum com
  nonce fixo/reutilizado. `head`/`get` derivam o id lógico; `list` usa índice/header cifrado
  sob o keyring, com custo/paginação definidos no ADR. O namespace físico não revela `ObjectPath`,
  nome, extensão, media type, quarentena/ready nem classificação; cabeçalho/manifesto cifrado e
  autenticado; arquivo físico sem nome/extensão lógica.
- **Chaves e chunks:** separar `layout_key`, chave de payload e DEK por objeto/keyring; payload em
  chunks XChaCha20-Poly1305 com nonce/contador único por chave/objeto; `AAD` inclui versão, id
  opaco, índice, flag final e tamanho autenticado do objeto; `put` cifra em stream sem
  bufferizar; `get`/range decifra apenas chunks que cobrem o intervalo (memória limitada);
  `head` lê só cabeçalho autenticado; detecção de adulteração/chave errada/truncamento/ordem/
  troca de chunk; `Debug` redigido e zeroize.
- **ETag/digest/capabilities:** `ETag`, `Digest` e `Repr-Digest` do wrapper correspondem ao
  **plaintext** da representação completa; headers HTTP usam o tamanho plaintext autenticado. Se
  o backend interno (ex.: S3/multipart) não suportar condicional/range, `Capabilities` declara
  `false` e a operação devolve `UnsupportedCapability`, nunca finge 206/CAS. `promote` mantém
  fencing por ETag observado; `delete`/list/promote preservam semântica; compressão antes de
  cifrar só com análise (CRIME/zip); sem cripto caseira.
- **Atomicidade/rotação:** commit por staging/rename ou operação equivalente do backend; falha/
  crash não deixa objeto visível nem chunks órfãos (varredura explícita); rotação aceita keyring
  anterior e re-cifra em manutenção explícita com troca atômica/CAS; nunca fallback plaintext.
  ADR/testes: tamper/truncamento/chunk/range/wrong key/rotação/nomes físicos sem path/nome/
  extensão/estado, `list`, ETag plaintext, overhead medido e suíte de contrato sobre Memory/Disk/S3.

### 4.2 `digest-password-export` (opcional; arquivo com senha de abertura)

- Trabalho explícito `PasswordExportRecipe`: origem + `ExportPassword` opaco + formato padrão
  `PasswordExportFormat::ZipAes256` (WinZip AES; nenhuma criptografia caseira), KDF/parâmetros
  conforme padrão; senha nunca vai para metadata, nome, log, span, manifesto, URL ou banco; só
  em memória durante o trabalho (zeroize) e é fornecida pelo chamador autorizado. Saída em stream
  para workspace temporário protegido e `Storage::put` em quarentena (política de scanner/promote
  do root decide disponibilidade); nome de download genérico com extensão compatível (`.zip`),
  sem nome original; limites de tamanho/entradas/tempo; `DropGuard` limpa temporário; senha
  errada/arquivo corrompido falha sem parcial e com erro genérico.
- **Limite de garantia:** ZIP AES-256 é formato de **compatibilidade**, cujo KDF clássico é fraco
  contra ataque offline moderno; não substitui `encrypt-at-rest` nem promete proteção forte de
  senha. Um formato mais forte exige ADR/formato próprio, não criptografia caseira. Não bloquear
  colagem/gerenciador de senha nem impor composição/rotação; nunca armazenar senha/recuperação;
  rate limit/quota ficam no root.
- Compatibilidade de leitores é documentada e testada com ferramenta independente (7-Zip/unzip/
  equivalente) quando disponível; se não houver, registrar `not_run` — não afirmar
  interoperabilidade sem prova. ADR `0006` fixa o formato; 7z/outro formato só com ADR.

## 5. Segurança transversal, ferramentas e desempenho

- **Runner sandbox fail-closed:** `Command` direto (sem shell), binário absoluto/validado do
  `DigestConfig`, argumentos fixos por receita (nunca interpolados com nome/path do usuário),
  `env_clear` + ambiente mínimo fixo, cwd temporário por job, stdin/stdout/stderr controlados,
  timeout e kill da **árvore/grupo** de processos. Wrapper/container/sandbox (`bwrap`/`nsjail`/
  container equivalente) é configurado pelo root com caminho/versão/hash; se não estiver
  disponível, `DigestWorker::new`/`execute` falha com `digest.sandbox_unavailable`, sem execução
  degradada. Nada de `pre_exec`/`libc`/bindings C no crate (`#![forbid(unsafe_code)]`); isso vai
  para wrapper externo ou crate/worker separado com ADR. stderr bruto nunca vira erro/span.
- **Workspace e texto claro:** diretório `0700` por job, sem nome original, sem seguir symlink,
  `DropGuard` em erro/cancelamento e varredura no boot para crash/SIGKILL; cota de temporários e
  saídas totais. Com `encrypt-at-rest`, decifrados/temporários ficam em tmpfs/volume cifrado,
  com expurgo explícito; nunca há fallback para texto claro.
- **Ferramentas e supply chain:** `ToolConfig` verifica versão e hash do binário/wrapper; nada de
  `PATH` herdado; ADR por ferramenta registra licença (incluindo FFmpeg/Ghostscript/LibreOffice/
  validadores), versão, manutenção, opções fixas e riscos; `cargo deny`/advisories/SBOM para
  dependências; ferramenta sem rede por padrão, egress allowlist/TLS/timeout/retention/PII
  apenas para provider de transcrição explicitamente configurado; credenciais vêm do root.
  Requisição/agente nunca escolhem binário, URL, provider, path ou argumento.
- **Parser/HTML:** threat model de RCE/corrupção de memória, zip bomb, poliglota, mXSS, SSRF,
  exaustão de CPU/RAM/disco, traversal/symlink e exfiltração por log/erro; sanitização server-side
  por allowlist separada do builder de HTML, sem `innerHTML` nem parse→serialize duplicado;
  CSP/`nosniff`/`sandbox` são defesa em profundidade; fuzz/proptest para ZIP, VTT, HTML/Markdown
  e limites; parser externo é preferido a FFI.
- **Instrumentação:** ops `storage.digest.plan`, `storage.digest.execute`,
  `storage.digest.tool.run`, `storage.digest.transcribe`, `storage.digest.put_derivative`,
  `storage.encrypt_at_rest.*` (alvos `auy-storage`/`auy-storage.internal` via macros
  `commons-auy`); sem path/nome/transcript/prompt/senha/chave/bytes/manifesto em campos; um span
  por trabalho/ferramenta, não por chunk; métricas/OTLP no root via `commons-auy`, sem
  cardinalidade alta; overhead medido e remoção de gate testada.
- **Desempenho:** streaming ponta a ponta; sem carregar mídia inteira; uma passada de hash/IO
  quando possível; pool de ferramentas com concorrência limitada; dedup por conteúdo/receita;
  bench de overhead de encriptação/worker e orçamento de bytes/qualidade visual em
  `docs/evidence`; CPU/GPU/disco explícitos; compressão de texto só com `Vary`; não prometer
  bit-exatidão entre versões de encoder — receita/tool version no manifesto.
- **Falhas e limites:** cada parser/ferramenta devolve `DigestError` sanitizado; timeout vira
  `digest.tool_timeout` retryable só quando idempotente/replayable; cancelamento limpa temp; não
  há fallback silencioso para formato menos seguro, texto claro, bufferizar arquivo ou "sucesso
  parcial" sem manifesto.

### 5.1 Publicação, idempotência e versionamento

- Output em staging próprio + CAS/`If-None-Match: *`/operação equivalente; `promote` sempre com
  ETag observado. Dois workers não sobrescrevem: verificam manifesto/digest e devolvem
  idempotência ou `digest.output_conflict`; origem trocada falha `digest.source_changed`.
- `source_digest` ausente usa `(source_etag, source_size)` registrado no plano; nunca confundir
  ETag opaco com hash. `DigestPlan`/`DigestOutcome` têm `schema_version`; enums públicos usam
  `#[non_exhaustive]`/tipos por feature; formato persistido no root é versionado.

### 5.2 Fronteira protobuf, agentes e protocolos

- Núcleo/contrato do storage **não** importa protobuf, MCP, A2A, WebMCP, AG-UI nem OTLP. Se root
  e worker virarem processos separados, o schema protobuf fica na fronteira do root:
  `schema_version`, field numbers, `reserved`, `oneof` para receitas/artefatos, `bytes` para
  digests, `uint64` para tamanhos, WKT para tempo; sem `Any`, sem path/nome original/transcript/
  PII/senha/chave; limites de tamanho/recursão e validação após decode; teste de compatibilidade
  e redação. Sem schema novo de telemetria: OTLP vem de `commons-auy`.
- MCP/WebMCP/AG-UI/A2A ficam no root; operações fechadas (`media.*`), sem `ObjectPath`/URL/
  provider/argumento livre. `DigestWorker::plan` é consulta pura; `execute` é consequente (CPU,
  disco, rede/IA) e exige autorização, quota, auditoria e política de confirmação do root (para
  provider pago/rede/expensivo); `promote`/`delete` continuam fora da superfície do modelo.

## 6. Fora de escopo inicial / gatilhos de ADR

- HLS/DASH/DRM, transcodificação ao vivo, upload direto para S3, plugins/scripts arbitrários,
  execução de código do asset ou CodeMirror JS em runtime, HTML/JS/SVG ativo em derivados,
  OCR universal por padrão, reconhecimento biométrico, armazenamento de senhas/recuperação de
  senha, escrow de chaves, busca remota de recursos/URLs, formatos fora das allowlists,
  execução sem sandbox, sanitização somente no cliente, cripto caseira, protobuf no núcleo e
  tratar ZIP AES como equivalente a `encrypt-at-rest`.
- ADRs obrigatórias no diff: `0004` (extensão/runner/worker/sandbox), `0005` (encrypt-at-rest:
  chave, PRF/SIV/índice, chunks, range, `list`, ETag plaintext, rotação), `0006` (password
  format/KDF/limites), uma ADR por ferramenta/biblioteca (licença, versão, hash, sandbox,
  dependência pesada, validação PDF/UA, codecs/IA) e ADR de schema proto se houver processo
  separado.
- Critérios de aceite gerais: nenhuma feature muda o contrato/núcleo; `--no-default-features`
  intacto; nenhuma execução de asset/código; derivados em quarentena; sandbox fail-closed,
  redação/limites/limpeza (incluindo crash) provados; CAS/concorrência; suíte de backend para
  `EncryptedBackend`; metadados/HTML/acessibilidade testados; fuzz/mutation; ferramenta ausente
  é `not_run`, não verde; testes de remoção de cada gate; arquivos ≤ 500 linhas; documentação de
  uso/limitações por feature.
