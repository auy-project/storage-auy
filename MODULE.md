---
id: storage
token: object
name: Armazenamento com quarentena e URLs assinadas
owner: auy-storage
summary: Persiste objetos em quarentena, promove por ETag observado e emite URLs assinadas opacas sobre portas de backend explícitas.
adoption: critical
waivers: []
public:
  contracts: [
    Error, ObjectPath, ObjectState, ObjectInfo, Etag, Sha256, MediaType, Metadata, UnixTime,
    ByteRange, Capabilities, WritePrecondition, StorageLimits, StorageLimitsInput, ListLimit,
    Ttl, PublicBaseUrl, UrlPolicy, UrlPolicyParts, PutOptions, GetOptions, ListOptions,
    Storage, StorageBackend, BackendArea, BackendKey, BackendPut, AbsencePrecondition,
    BackendInfo, BackendEntry,
    BackendList, BackendGet, Body, BodyStream, BoxFuture, ListStream, WallClock, TokenOp,
    TokenClaims, TokenCodec, UploadPrecondition, UploadOptions, UploadClaims, DownloadClaims,
    UploadUrl, DownloadUrl, StorageUrls, MemoryBackend, DiskBackend, DiskConfig, S3Backend,
    S3Config, S3Credentials, S3TlsMode, AeadTokenCodec, Keyring, SigningKey,
    MAX_PATH_BYTES, MAX_PATH_SEGMENTS, MAX_METADATA_ENTRIES, MAX_METADATA_KEY_BYTES,
    MAX_METADATA_VALUE_BYTES, MAX_METADATA_TOTAL_BYTES, MAX_LIST_LIMIT, MAX_TTL_SECONDS,
    MAX_TOKEN_BYTES, EncryptedBackend, EncryptedConfig, EncryptedConfigInput, EncryptedKeyring,
    DigestConfig, DigestLimits, DigestLimitsInput, DigestError, DigestPlan, DigestOutcome,
    DigestOutput, DigestRecipe, DigestJob, CopyRecipe, DigestWorker, SourceRef, PlanVariant,
    PresentationMetadata, ImageSet, ImageVariant, ImageFormat, ImageSourceFormat, QualityReport,
    QualityMetric, MetadataHandling, AudioSet, AudioVariant, AudioContainer, AudioMetadataPolicy,
    MediaTrack, TrackKind, CaptionFormat, TranscriptionConfig, TranscriptionPolicy,
    TranscriptionProvider, VideoSet, VideoVariant, VideoContainer, VideoProfile, VideoRecipe,
    SubtitlePolicy, TableSet, TableSheet, TableVariant, TableFormat, TableSourceFormat,
    SpreadsheetRecipe, CsvPolicy, CodeSet, CodeRecipe, DocumentSet, DocumentFormat,
    DocumentSourceFormat, DocumentInputFormat, DocumentOutput,
    DocumentRecipe, PdfProfile, PdfRecipe, EncryptedInputPolicy, ArchiveSet, ArchiveEntry,
    ArchiveEntryStatus, ArchivePolicy, ArchiveRecipe, NestedArchivePolicy,
    EncryptedEntriesPolicy, PasswordExportSet, PasswordExportRecipe, PasswordExportFormat,
    ExportPassword, CopySet, ValidationReport, ValidationStatus, DigestWarning, BuiltOutput,
    RecipeExecution, SandboxConfig, SandboxConfigInput, ToolConfig, ToolConfigInput,
    NetworkPolicy, ImageRecipe, ImageRecipeInput, AudioRecipe, MAX_DIGEST_DEPTH,
    MAX_DIGEST_TIMEOUT_SECS, DIGEST_SCHEMA_VERSION
  ]
  events: []
data:
  tables: []
  migrations: []
commands:
  test: cargo test --all-features --locked
  verify: ./tools/verify.sh
  context: ./tools/verify.sh
  generate: python3 tools/gen_boundaries.py --check
read_first: [MODULE.md, README.md, src/lib.rs, src/port.rs, docs/README.md]
invariants:
  - id: storage.path.single_identity
    rule: "ObjectPath é a única chave; normalizado, sem travessia, sem controle e dentro dos limites."
    test: path_parse_rejects_traversal, path_parse_accepts_canonical
    oracle: derived
    counterexample: "../segredo, /abs, a//b ou a\\0b aceitos como chave."
  - id: storage.put.quarantine
    rule: "Todo put termina Quarantined; nenhum byte novo é servível antes de promote."
    test: put_is_never_ready_and_exposes_quarantine_precedence
    oracle: derived
    counterexample: "put deixa objeto em Ready ou a URL de download lê Quarantined."
  - id: storage.state.precedence
    rule: "head e list priorizam quarentena sobre ready e devolvem um único item por path em ordem lexical."
    test: put_is_never_ready_and_exposes_quarantine_precedence, list_uses_quarantine_over_ready_for_same_path
    oracle: derived
    counterexample: "quarentena existente é sombreada por ready ou list duplica o path."
  - id: storage.promote.observed
    rule: "promote exige ETag observado; troca concorrente falha sem efeito e retry idêntico é idempotente."
    test: promote_observed_semantics, disk_conditional_writes_and_stale_promote
    oracle: derived
    counterexample: "objeto trocado entre leitura e promote é promovido ou promote repetido falha."
  - id: storage.quarantine.isolated
    rule: "Nenhuma URL de cliente lê Quarantined; não existe claim administrativa."
    test: download_url_only_ready_and_absent_or_quarantine_is_not_found
    oracle: derived
    counterexample: "token de leitura comum acessa objeto em quarentena."
  - id: storage.token.opaque
    rule: "Token é AEAD opaco vinculado a operação, path, expiração e limite; operação divergente falha antes do I/O."
    test: upload_and_download_urls_and_claims_debug_are_redacted, verify_wrong_operation_and_expiry_boundary
    oracle: derived
    counterexample: "token contém path legível ou token de GET autoriza PUT."
  - id: storage.limits.bounded
    rule: "max_size, TTL, lista, metadata e token têm teto; excesso não deixa objeto parcial."
    test: put_limits_integrity_and_cancel_leave_no_object
    oracle: derived
    counterexample: "stream acima de max_size grava objeto parcial ou excede o teto de listagem."
  - id: storage.capability.explicit
    rule: "Backend sem conditional_write ou promote observado devolve UnsupportedCapability; WritePrecondition chega traduzido e nunca ambíguo."
    test: put_preconditions_and_capability_gate, s3_capabilities_are_honest
    oracle: derived
    counterexample: "backend ignora Match/CreateOnly/ETag e sobrescreve o objeto."
  - id: storage.config.explicit
    rule: "Limites, política, opções e capabilities não têm Default nem fallback de ambiente; UrlPolicy só nasce de UrlPolicyParts."
    test: defaults_are_not_impl, policy_requires_new, url_policy_literal_is_private, put_options_missing_precondition
    oracle: derived
    counterexample: "StorageLimits::default(), UrlPolicy::default(), literal UrlPolicy ou Storage::new(backend) compila."
  - id: storage.delivery.single_writer
    rule: "Entrega HTTP pertence ao router/root; media_type do upload é dica, nunca autoridade de resposta."
    test: content_type_from_upload_is_not_response
    oracle: derived
    counterexample: "upload declara text/html e storage emite resposta inline."
  - id: storage.disk.confined
    rule: "Disco usa capacidades openat com arquivos hash-flat e 0600; symlink ou cabeçalho inválido falham sem panic."
    test: disk_rejects_symlink_and_permissions_are_minimal, disk_invalid_header_is_error_and_orphan_is_hidden
    oracle: derived
    counterexample: "symlink escapa da raiz ou cabeçalho corrompido causa panic/leitura fora do arquivo."
  - id: storage.disk.atomic
    rule: "put de disco grava cabeçalho final e payload em staging e comita por rename sob lock; erro ou cancelamento limpa o temporário."
    test: disk_cancel_and_errors_clean_staging, disk_roundtrip_range_promote_delete_and_metadata
    oracle: derived
    counterexample: "cancelamento deixa temporário visível ou put concorrente perde a precondição."
  - id: storage.s3.honest
    rule: "S3 declara digest=false e conditional_write=false na v1; put exige expected_size e nunca bufferiza o objeto; promote responde UnsupportedCapability."
    test: s3_put_requires_expected_size_and_refuses_conditional_without_network, s3_promote_is_unsupported_without_source_condition, s3_endpoint_requires_https_or_explicit_loopback
    oracle: derived
    counterexample: "S3 declara conditional_write=true sem condição atômica ou faz upload sem Content-Length bufferizando tudo."
  - id: storage.aws.redaction
    rule: "Erro, Debug e span não carregam path de usuário, token, credencial, endpoint cru ou mensagem do SDK."
    test: errors_do_not_contain_path_or_metadata, s3_debug_redacts_endpoint_and_credentials, upload_and_download_urls_and_claims_debug_are_redacted
    oracle: derived
    counterexample: "Debug de S3Config expõe segredo ou erro contém path/ETag interno."
  - id: storage.digest.plan.deterministic
    rule: "DigestPlan inclui schema_version, origem (digest ou etag+size explícitos), receita/versão/spec e fingerprint estável; paths de saída são server-generated."
    test: plan_is_deterministic_and_versioned, source_digest_absent_uses_explicit_etag_size
    oracle: derived
    counterexample: "Dois planos iguais geram fingerprints/paths diferentes ou o path contém nome original."
  - id: storage.digest.source.fenced
    rule: "Origem é reconferida antes/depois da leitura e antes de publicar; troca vira digest.source_changed sem derivado parcial."
    test: job_rejects_changed_source_etag_without_output, concurrent_jobs_publish_one_output_and_conflict_without_overwrite
    oracle: derived
    counterexample: "ETag muda durante o job e algum derivado é publicado em quarentena."
  - id: storage.digest.sandbox.fail_closed
    rule: "Ferramenta externa só roda em wrapper sandbox com hash/versão conferidos, argv fixo, env limpo, rede negada e kill de grupo; ausência vira digest.sandbox_unavailable."
    test: image_sandbox_fail_closed_when_wrapper_missing, video_tool_runner_no_shell_no_network_by_default, pdf_fixed_args_and_sandbox_fail_closed
    oracle: derived
    counterexample: "Fake tool executa sem wrapper, herdando PATH/segredo ou recebendo nome original em argv."
  - id: storage.digest.output.quarantine
    rule: "Todo derivado entra por Storage::put em Quarantined com path server-generated e CAS/idempotência; divergência é digest.output_conflict; `promote_outputs` promove Quarantined por ETag, reconfere Ready por head e propaga OutputConflict sem apagar já promovidos."
    test: copy_outcome_metadata_is_pure_and_presentation_has_no_html, image_put_derivatives_are_quarantined, zip_extracts_entries_as_individual_quarantined_objects, promote_outputs_is_idempotent_and_rejects_tampered_outcome, promote_outputs_partial_failure_keeps_first_and_retry_is_idempotent
    oracle: derived
    counterexample: "Worker grava derivado em Ready, sobrescreve saída concorrente divergente ou promove Replay/Ready sem reconferir ETag/tamanho/digest."
  - id: storage.digest.pdf.max_pages
    rule: "Contagem de páginas PDF compartilhada tolera `/Type/Page` com ou sem whitespace e ignora `/Pages`/lookalikes; ausência de contagem observável na saída falha fechada com LimitExceeded e na entrada registra limitação sem inventar zero."
    test: pdf_page_scan_tolerates_spacing_and_ignores_pages_and_lookalikes, pdf_unobservable_input_uses_output_count_and_records_limitation, pdf_unobservable_output_fails_closed_for_max_pages, pdf_output_over_max_pages_is_rejected
    oracle: derived
    counterexample: "PDF `/Type/Page` conta zero e passa por max_pages; saída sem objetos de página é publicada sem limite."
  - id: storage.digest.presentation.pure
    rule: "PresentationMetadata é dado puro (sem HTML/srcset/sizes/track/JS/PII) com allowlist por tipo (formato de origem, política de metadados, perfil PDF token), e o consumidor decide página; validation distingue Validated de Unverified."
    test: image_metadata_is_presentation_only_without_html, image_preset_produces_five_widths_per_format, audio_metadata_policy_explicit, pdf_output_quarantined, pdf_validation_result_recorded_and_unverified_blocks_claim, docs_outputs_quarantined
    oracle: derived
    counterexample: "Outcome embute <picture>/srcset, metadado cru EXIF/container ou trata Unverified como conforme."
  - id: storage.encrypt.aead_keyed
    rule: "EncryptedBackend usa id físico PRF separado, chunks XChaCha20-Poly1305 com AAD/versão e keyring; nome físico não revela path/extensão/mídia/estado e adulteração falha."
    test: roundtrip_put_head_get_range_delete, physical_name_has_no_path_name_extension_media_or_state, tampered_chunk_or_truncated_is_error
    oracle: derived
    counterexample: "Backend cifrado expõe path no nome físico, aceita chunk adulterado ou decifra com chave errada."
  - id: storage.export.password_redacted
    rule: "ExportPassword é opaco/zeroizado, nunca aparece em Debug/Display/erro/metadata/nome; ZIP AES-256 é compatibilidade, não equivalência de encrypt-at-rest."
    test: password_export_does_not_claim_at_rest_equivalence, password_never_appears_in_files_names_metadata_logs_or_errors, wrong_or_empty_password_is_error_generic
    oracle: derived
    counterexample: "Erro/outcome contém senha ou validação anuncia at-rest garantido por senha ZIP."
  - id: storage.digest.html.sanitized
    rule: "HTML de documentos/código/planilhas escapa conteúdo não confiável server-side; payloads script/on*/javascript:/data:/mXSS não viram markup ativo."
    test: docs_html_sanitizer_is_server_side_and_blocks_mxss, code_escapes_xss_payloads_in_static_html, sheets_html_table_semantics_and_escape
    oracle: derived
    counterexample: "Célula/código/documento com <script> ou onerror aparece executável na saída."
  - id: storage.digest.zip.hostile
    rule: "Extração ZIP rejeita traversal/absoluto/symlink/duplicata e aplica limites de entradas/bytes/razão/profundidade sem escrever fora do workspace."
    test: zip_rejects_traversal_absolute_symlink_and_duplicates, zip_rejects_bomb_ratio_and_entry_limit, zip_cleanup_on_cancel_and_no_outside_write
    oracle: derived
    counterexample: "../escape é extraído, symlink é seguido ou zip bomb excede limites."
---

# Armazenamento com quarentena e URLs assinadas

> **Estado:** verificado (etapas 0–5). Camada: C3. Maturidade: L2. Evidência de produto: E1.
> Sinal do módulo: `./tools/verify.sh --strict`.

## A frase de forma

`ObjectPath` + `Body` → backend em quarentena sob limites e digest → `ObjectInfo` promovível por
ETag observado, ou token AEAD opaco que autoriza uma única operação de transferência.

## Ergonomia

- Entrada: `Storage::new(Arc<dyn StorageBackend>, StorageLimits)`; URLs por
  `StorageUrls::new(storage, clock, codec, policy)`.
- Contexto: `PutOptions`/`GetOptions`/`ListOptions` explícitos; `Ctx` HTTP fica no `router-auy`.
- Fuga explícita: `Storage::backend` não existe; o root escolhe o backend ao construir o `Arc`.
- Menor exemplo: `USAGE.md`.

## Costuras (seams)

| seam | dono | gatilho | ADR |
|---|---|---|---|
| `StorageBackend` (I/O trocável) | auy-storage | trocar memory/disco/S3 sem regra duplicada | 0007 |
| `WallClock` (tempo de parede de URL) | auy-storage | expiração determinística sem `SystemTime::now` no núcleo | 0001 |
| `TokenCodec` (fake/swap AEAD) | auy-storage | selar/abrir capabilities sem acoplar chave ao contrato | 0001 |
| `Random` | — | fora do núcleo; `AeadTokenCodec` usa RNG do sistema no mundo | 0001 |

## Fronteira

| Responsabilidade | Dono | Não faz |
|---|---|---|
| Regra de quarentena, precedência, limites, ETag | `Storage` | HTTP, headers de entrega, parser de protocolo |
| I/O de objetos | `StorageBackend` (`MemoryBackend`, `DiskBackend`, `S3Backend`) | decidir estado lógico ou autorização |
| URLs e tokens opacos | `StorageUrls` / `TokenCodec` | gravar objeto ou instalar subscriber |
| Rota HTTP, streaming, cache, CSP | `router-auy` / root | importar storage no contrato do router |
| Scanner/antivírus, fila, lease, confirmação | root | virar estado ou porta do storage |

## Como mudar

- Novo contrato público: atualize `public.contracts`, ADR, `docs/ref/boundary-contracts.jsonl`
  (`python3 tools/gen_boundaries.py`), UI e `./tools/verify.sh`.
- Nova invariante: adicione testemunha e contraexemplo em `MODULE.md`, cubra no teste nomeado e
  regenere o boundary contract.
- Nova operação instrumentada: adicione `auy_trace!`/`auy_trace_result!` (ou `traced_sync!`/
  `traced_async!`/`traced_value_sync!` quando o corpo tiver `?`/`return`; ADR 0020) com módulo
  `"storage"` e registre em `tools/check_instrumentation.sh` (rode `--self-test`).
- Novo backend: implemente `StorageBackend`, declare `Capabilities` honestas, ADR de dependência
  e teste de contrato sob feature.

## Extensões opcionais (etapa 5)

Features aditivas, `default = []`:

- `digest` (base pura/worker/sandbox) + `digest-image`, `digest-audio`, `digest-ai-transcribe`,
  `digest-pdf`, `digest-sheets`, `digest-video`, `digest-docs`, `digest-zip`, `digest-code`,
  `digest-password-export`.
- `encrypt-at-rest` (wrapper de backend independente do digest).
- Cada receita é config explícita sem `Default`; o root configura ferramentas (`ToolConfig`),
  sandbox (`SandboxConfig`), limites (`DigestLimits`) e chaves/segredos. Nenhuma porta pública
  nova: `DigestWorker` é struct concreta; `EncryptedBackend` implementa `StorageBackend`.
- Ferramentas externas rodam em bubblewrap fail-closed (wrapper/binário com SHA-256 e versão
  conferidos, `env_clear`, argv fixo, rede negada, timeout/kill de grupo); ADRs 0008–0015
  registram versão/licença/opções/limites. Tool ausente/validador ausente é `not_run`/`unverified`.
- Saídas sempre em quarentena via `Storage::put`/CAS com path server-generated; apresentação pura
  em `DigestOutcome.presentation`; nenhum HTML/JS/protocolo no storage. Depois do scan, o root chama
  `DigestWorker::promote_outputs(&outcome)` (ADR 0018); `PdfRecipe::max_pages` falha fechado quando a saída não tem contagem de páginas observável (ADR 0017).
- Evidência local: `docs/evidence/*.md` (ferramentas reais verificadas quando instaladas:
  FFmpeg/ImageMagick?—ver `image.md`/`video.md`, Ghostscript em `pdf.md`, LibreOffice em
  `docs.md`, `7z` em `password-export.md`; validador `verapdf`/S3 real/`cargo-public-api`/
  `cargo-semver-checks`/CLI MAIA permanecem `not_run`).
- Limitações explícitas: ZIP AES-256 não substitui `encrypt-at-rest`; PDF/UA e acessibilidade de
  páginas consumidoras exigem validador independente e revisão humana/AT; `encrypt-at-rest` v1
  bufferiza até `max_object_size`; OCR PDF não pinado retorna `UnsupportedInput`; decifração de
  ZIP hostil fica fora (política `Reject`/`SkipWithReport`).

## Estado de publicação

- `0.1.0` e `0.2.0` foram publicadas no crates.io em 2026-12-22; `0.3.0` é a árvore da tag
  `v0.3.0` e adiciona `MetadataHandling`/`ImageSourceFormat`/`TableSourceFormat`/
  `DocumentSourceFormat` e os campos de apresentação por tipo (ADR 0019); a instrumentação
  ganhou saída garantida em erro, cobertura de 189 ops, testes de captura/timing/custo/redação/
  fronteira e evidência de overhead (ADR 0020).
- Publicação manual/assinada pelo owner `auy-storage` após `./tools/verify.sh` verde 2×,
  `cargo package --locked` e `cargo publish --dry-run --locked`; procedimento em
  [`docs/ops/runbook.md`](docs/ops/runbook.md). O `min-publish-age` de `.cargo/config.toml` vale
  para o release no registry.

## Não fazer

- Não adicionar `Default`, `from_env` ou fallback de credencial em tipos de contrato/config.
- Não mover estado, headers ou roteamento para dentro de `StorageBackend`.
- Não declarar `conditional_write`/`digest` que o serviço não garante.
- Não logar path, token, metadata, endpoint ou credencial em span/erro/`Debug`.
- Não colocar SDK HTTP/S3 no contrato nem `unsafe` na biblioteca.
- Não escrever HTML/JS/protocolo agêntico no storage; projeção é do root.
