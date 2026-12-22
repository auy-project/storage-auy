# Etapa 5 — digestão e otimização (features opcionais)

**Status: implementado (etapa 5).** plano histórico; decisões vigentes em `docs/adr/0004`–`0015` e evidências em `docs/evidence/`. Não é contrato. Depende das etapas 0–4. Entrega as
extensões descritas em [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md)
atrás de features **off por padrão**, sem alterar o contrato do storage, sem criar porta pública
nova e sem colocar ferramenta pesada no núcleo. O root continua dono da fila, lease, HTTP,
auth, scanner, confirmação e publicação.

## 1. Regras da etapa

- Features aditivas, sem `default`: `digest` (base pura/mundo mínimo), `digest-image`,
  `digest-audio`, `digest-ai-transcribe`, `digest-pdf`, `digest-sheets`, `digest-video`,
  `digest-docs`, `digest-zip`, `digest-code`, `digest-password-export`; `encrypt-at-rest` é
  feature de backend independente do `digest`. `digest-*` depende de `digest`; features não
  mudam semântica do núcleo nem ativam rede/IA por conta própria.
- **Sem novas costuras:** `DigestWorker` é adaptador de mundo concreto que recebe `Storage` +
  `DigestConfig`; não há trait público novo no contrato. `EncryptedBackend` implementa o
  `StorageBackend` existente. Se precisar de porta própria, extrair crate/worker e ADR `0004`.
- Todo derivado é objeto normal: `Storage::put` → `Quarantined` → scanner/política do root →
  `promote(path, observed_etag)` → `Ready`; nunca escrever direto em `Ready`, nunca estado novo
  no storage. Proveniência/manifesto no root (`db-auy`/`log-auy`), não no storage.
- Nada roda no request: root enfileira/elege lease e chama `DigestWorker::execute`. Idempotência
  por `(source_digest, recipe_id, recipe_version, variant_spec)`; sem digest observável, o plano
  registra `(source_etag, source_size)` — ETag opaco não é hash. Saída em staging + CAS/
  `If-None-Match: *`, depois `promote(observed_etag)`; dois workers concorrentes devolvem
  idempotência ou `digest.output_conflict`; origem trocada falha `digest.source_changed` sem
  publicar parcial. `DigestPlan`/`DigestOutcome` têm `schema_version`; enums públicos usam
  compatibilidade (`#[non_exhaustive]`/tipos por feature).
- **Apresentação fora do storage:** `DigestOutcome.presentation` carrega metadados puros
  (`ImageSet`/`AudioSet`/`VideoSet`/`TableSet`/`CodeSet`/`DocumentSet`, dimensões, tracks,
  quality report, caption/idioma/truncamento); o root/template emite `<picture>`, `srcset`/
  `sizes`, `<video>`/`<track>`, tabela responsiva e HTML estático. Nada de HTML no worker/storage;
  `sizes`, LCP, `alt`, `loading`/`fetchpriority` pertencem à página.
- **Allowlist de metadados de apresentação (ADR 0019):** `source_format` (`ImageSourceFormat`
  detectado por bytes/`ffprobe`, `TableSourceFormat` pelo container, `DocumentSourceFormat`
  declarado/validado), `metadata_handling` (`MetadataHandling`: `stripped`/`best_effort`/
  `preserved`/`not_controlled`) e `pdf_profile` em token estável. Nunca entram no outcome
  EXIF/GPS/XMP/tags/container, DocInfo/XMP crus, nomes internos de ZIP ou propriedades de
  planilha; PDF é `not_controlled` (só título/idioma e `ValidationReport`), conversão externa com
  remoção pedida é `best_effort`, e caminhos puros distinguem `stripped`/`preserved`.
- **Rust/unsafe:** `#![forbid(unsafe_code)]`; sem `unwrap`/`expect`/panic/índice/cast; codecs via
  ferramenta externa ou biblioteca segura; se exigir FFI/`pre_exec`, wrapper/processo externo ou
  crate/worker separado com ADR. `DigestWorker` async usa `tokio::process`/`spawn_blocking`,
  buffers limitados, contadores checados, cancellation e sem lock atravessando `.await`.
- **Runner sandbox fail-closed:** `Command` direto sem shell, binário absoluto/versão/hash do
  `DigestConfig`, argumentos fixos (nunca nome/path do usuário), `env_clear` + ambiente mínimo,
  workspace 0700 por job, stdin/stdout/stderr controlados, timeout e kill de árvore/grupo.
  Wrapper/container/sandbox (`bwrap`/`nsjail`/equivalente) é obrigatório; ausência devolve
  `digest.sandbox_unavailable` (nunca execução degradada). Sem rede salvo provider explícito;
  stderr bruto nunca em erro/span. `DropGuard` limpa em erro/cancelamento; varredura no boot
  remove workspaces de crash/SIGKILL; com `encrypt-at-rest`, temporários decifrados em
  tmpfs/volume cifrado, 0700, expurgo explícito.
- **Ferramentas/supply chain:** ADR por ferramenta registra licença (FFmpeg/Ghostscript/
  LibreOffice/validadores), versão/hash, manutenção, opções fixas e sandbox; `cargo deny`/
  advisories/SBOM para deps; nada de `PATH` herdado. Binário, provider, chave, senha, quota e
  destino vêm do root; request/agente não escolhem comando, URL, provider, path ou argumento.
- Sem defaults silenciosos: `DigestConfig`, `DigestLimits`, `DigestWorker::new`, receitas,
  `ToolConfig`, `EncryptedConfig`, `ExportPassword` exigem construção explícita; presets têm
  nome/documentação (`ImageRecipe::mobile_to_2k()`, `PdfRecipe::archive_a2b()` etc.), não `Default`.
- `DigestError` próprio (`digest.*`), sem path/nome/transcript/prompt/senha/chave/stderr bruto;
  `code/exit_code/retryable/reproduce/hint` coerentes; códigos novos
  `digest.sandbox_unavailable`, `digest.tool_version_mismatch`, `digest.output_conflict`;
  `digest.tool_timeout` é o único retryable automático quando replayable. Envelope HTTP/CLI é
  projeção do root.
- **Fronteira de protocolo:** protobuf/MCP/A2A/WebMCP/AG-UI/OTLP ficam no root/adaptador. Se
  root/worker forem processos separados, schema proto versionado na fronteira do root com
  `reserved`/`oneof`/`bytes`/`uint64`, sem path/PII/segredo, limites de mensagem/recursão e
  validação após decode; núcleo continua sem dependência de proto.

## 2. Subetapas e gates

| Subetapa | Feature(s) | Entrega | Gate principal |
|---|---|---|---|
| 5.0 | `digest` | tipos/plano/outcome/limites/erros, `DigestConfig`, runner sandbox, CAS, `DigestWorker` | UI + testes plano/limpeza/sandbox/CAS; `--no-default-features` intacto |
| 5.1 | `encrypt-at-rest` | `EncryptedBackend` com id opaco (PRF/SIV/índice) + chunks AEAD/keyring | suíte Memory/Disk/S3; tamper/range/rotação/nomes; ADR 0005 |
| 5.2 | `digest-password-export` | ZIP AES-256 compatível com `ExportPassword` e limite de KDF documentado | interop/erro genérico/zeroize/limpeza; ADR 0006 |
| 5.3 | `digest-image` | AVIF+WebP (+JPEG opcional), 5 larguras ≤2048 px, sem upscale, metadados | fixtures/limites/qualidade/metadados/XSS raster; ADR ferramenta |
| 5.4 | `digest-audio`, `digest-ai-transcribe` | Ogg/Opus, VTT/tracks/transcrição acessível, provider/egress explícitos | transcript fake/privacidade/`Require` vs `BestEffort`/AT |
| 5.5 | `digest-pdf` | PDF/A-2b/3b, PDF/UA com validação e limites de acessibilidade | validação real ou `unverified`; sem JS/embutidos; ADR |
| 5.6 | `digest-sheets` | CSV por aba + tabela HTML semântica/responsiva via `html-auy` | fórmulas não executadas, macros rejeitadas, teclado/AT |
| 5.7 | `digest-docs` | MD/HTML sanitizado server-side/PDF/DOCX/ODT | sanitização allowlist/mXSS, sem rede/macros, limites, a11y |
| 5.8 | `digest-video` | AV1/WebM, MP4/H.264 opcional, poster, VTT, metadados | sandbox/timeout/streaming/legendas/ADR codecs |
| 5.9 | `digest-zip` | extração segura + pipeline por entrada + CAS/limpeza | zip bomb/traversal/symlink/limites/parcial/CAS |
| 5.10 | `digest-code` | HTML estático acessível via `html-auy`, sem executar/JS | payloads XSS, contraste/rolagem, nenhum JS/runtime |
| 5.11 | todas | hardening, licenças/SBOM, docs/uso, matriz de features, evidência | `verify` 2×, `cargo hack`, all-features, ausente `not_run` |

### 5.0 Base `digest` e worker

- Arquivos: `src/digest.rs` (`DigestPlan`/`DigestOutcome`/`PresentationMetadata`/limites/erros,
  puro) e `src/digest_worker.rs` (mundo/runner) atrás de `#[cfg(feature = "digest")]`; dividir
  se > 500 linhas.
- `DigestRecipe` fechado, `DigestPlan` puro/determinístico com `schema_version`/fingerprint,
  `DigestOutcome` com manifesto + `presentation` + `validation` + `warnings`; `DigestConfig`/
  `DigestLimits`/`ToolConfig` explícitos; `DigestWorker::new` valida config sem I/O; `execute`
  recebe job já reivindicado e não abre fila/rota.
- Validação de `SourceRef` e fencing antes/depois de ler; output path server-generated/CAS
  (`ObjectPath` validado, nunca nome original); proveniência no root, não em
  `ObjectInfo.metadata`; conflito concorrente/digest divergente/fonte trocada tratados acima.
- Runner/sandbox: monta `Command` direto sem shell; argv fixo; `env_clear`; stdin/stdout/stderr
  controlados; timeout/kill do grupo; wrapper externo obrigatório e fail-closed; workspace 0700
  com `DropGuard` + varredura de boot; testa com executável falso registrando argv/env/cwd e
  wrapper falso provando recusa sem sandbox, ausência de shell, nome de usuário em args/env.
- UI `tests/ui_digest.rs` (`#[cfg(feature = "digest")]`): `DigestConfig::default()`/
  `DigestLimits::default()`/`DigestWorker::new(storage)` com aridade errada e
  `ImageRecipe::default()`/`ExportPassword::from("")` não compilam; `pass` constrói explícito.
  Rodar com `--features digest` e `--all-features`.
- Testes: `plan_is_deterministic_and_versioned` (schema incluído),
  `source_digest_absent_uses_explicit_etag_size`,
  `job_rejects_changed_source_etag_without_output`,
  `concurrent_jobs_publish_one_output_and_conflict_without_overwrite`,
  `worker_execute_leaves_no_temp_on_error_cancel_and_startup_sweeps_stale`,
  `sandbox_missing_is_error_not_unsandboxed_execution`,
  `tool_runner_never_uses_shell_or_user_args`, `tool_version_or_hash_mismatch_fails`,
  `presentation_metadata_is_pure_and_has_no_html`,
  `digest_error_redacts_paths_and_secrets`, `missing_feature_does_not_compile_adapter`.
- DoD 5.0: `cargo check/test --no-default-features` verde; `cargo test --features digest`
  verde; UI verde; `tools/check_instrumentation.sh` com ops `storage.digest.plan`/`execute`
  quando feature ligada; ADR 0004 (extensão sem nova costura/runner/sandbox) anexada; remoção
  de `env_clear`/arg fixo/sandbox/CAS/limpeza falha teste correspondente; workspace de crash é
  limpo no boot.

### 5.1 `encrypt-at-rest`

- `EncryptedBackend` em `src/encrypt_at_rest.rs` (`#[cfg(feature = "encrypt-at-rest")]`);
  implementa `StorageBackend` delegando ao backend interno; `EncryptedConfig` explícito (keyring
  KEK, `layout_key` separada, chave de payload/DEK por objeto, chunk bytes válido, rotação,
  limites), sem `Default`/env; chaves/segredos vêm do root, `Debug` redigido, zeroize.
- **Id físico (ADR 0005 fecha):** PRF determinístico com chave de layout separada
  (`HMAC-SHA-256(layout_key, "storage.id.v1\0" || namespace || ObjectPath)`) ou AEAD
  determinístico (AES-SIV) ou índice cifrado autenticado; **nunca** XChaCha20-Poly1305 comum com
  nonce fixo/reutilizado. `list` usa índice/header cifrado sob o keyring, com custo/paginação
  definidos; o nome físico não revela `ObjectPath`/nome/extensão/media type/quarentena-ready;
  colisão/tamper/wrong-key → erro sanitizado sem detalhe de chave.
- Payload: chunks XChaCha20-Poly1305 com nonce/contador único por chave/objeto e AAD versão+id
  opaco+índice+flag final+tamanho autenticado; `put` cifra em stream e commita por staging/rename
  ou equivalente; `get`/range decifra só chunks do intervalo; `head` lê header autenticado;
  `ETag`/`Digest`/tamanho correspondem ao **plaintext** da representação completa; `Capabilities`
  honestas (`range` só se decrypt de range funciona; `conditional_write`/promote só se o backend
  interno suporta); `delete`/`promote`/`list` preservam semântica; sem fallback plaintext.
- Atomicidade/rotação: falha/crash não deixa objeto visível/chunks órfãos (varredura explícita);
  rotação aceita keyring anterior e re-cifra com troca atômica/CAS; `delete` idempotente; sem
  compressão antes de cifrar sem análise (CRIME/zip); sem cripto caseira.
- Testes (`tests/encrypt_at_rest.rs` + suíte compartilhada de backend):
  `roundtrip_put_head_get_range_delete`, `backend_contract_suite_memory_disk_and_s3_wrapped`,
  `physical_name_has_no_path_name_extension_media_or_state` (inspeciona diretório/keys do backend
  fake), `tampered_chunk_or_truncated_is_error`, `wrong_key_or_wrong_layout_key_fails`,
  `range_decrypts_only_covering_chunks`, `plaintext_etag_size_and_digest_are_consistent`,
  `rotation_accepts_previous_key_and_reencrypt_explicit`,
  `concurrent_rotation_and_promote_do_not_mix_versions`,
  `no_plaintext_metadata_or_media_type_in_backend`, `debug_never_prints_keys`,
  `no_plaintext_fallback` (config/feature ausente não é usado silenciosamente), `overhead_measured`.
- DoD 5.1: ADR 0005 (wrapper/chave/formato id/índice/chunks/range/list/ETag/rotação/limites)
  anexada; `cargo test --features encrypt-at-rest,memory` e `--all-features` verdes; suíte de
  contrato sobre `Memory`/`Disk`/`S3`/RustFS verde ou `not_run` explícito; `--no-default-features`
  intacto; overhead medido em `docs/evidence/encrypt-at-rest.md`; remoção de AAD/wrong key/
  limpeza/CAS/índice falha os testes; `unsafe` proibido; nenhuma chave em span/erro.

### 5.2 `digest-password-export`

- `PasswordExportRecipe` + `ExportPassword` opaco (sem `Debug`/`Display`/`Clone`; `try_new`
  rejeita vazio; zeroize) e formato explícito `PasswordExportFormat::ZipAes256`; biblioteca
  padrão de ZIP AES (ADR 0006), sem cripto caseira; KDF/parâmetros do formato; senha nunca em
  metadata/nome/log/span/manifesto/URL/DB; origem lida como stream, saída em workspace temp
  protegido com `DropGuard`, depois `Storage::put` em quarentena; nome de download genérico `.zip`,
  sem nome original; limites de bytes/entradas/tempo; erro de senha/corrupção genérico, sem
  parcial; rate limit/quota no root.
- **Limite de garantia:** ZIP AES-256 é compatibilidade, com KDF legado fraco contra ataque
  offline; não substitui `encrypt-at-rest` nem promete senha forte. Documentar isso no `USAGE`
  e exigir ADR para formato mais forte (sem cripto caseira). Não bloquear colagem/gerenciador de
  senha nem impor composição/rotação; nunca guardar senha/recuperação.
- Testes: `password_export_roundtrip_with_standard_reader` (ferramenta independente quando
  disponível; se ausente `not_run` registrado), `wrong_or_empty_password_is_error_generic`,
  `password_never_appears_in_files_names_metadata_logs_or_errors`,
  `export_streaming_limits_and_cleanup_on_error_cancel`, `export_enters_quarantine`,
  `password_export_does_not_claim_at_rest_equivalence`; `tests/ui_digest.rs` prova
  `ExportPassword` sem `From<&str>` vazio/constructor privado e `PasswordExportRecipe` sem `Default`.
- DoD 5.2: ADR 0006 (formato, KDF/limite de garantia, compatibilidade, limites, não armazenar
  senha) anexada; `cargo test --features digest-password-export,memory` verde; interop com leitor
  independente executada ou `not_run` explícito; remoção de checagem de senha/limpeza falha os
  testes; nenhum segredo em fixture/doc/erro; arquivos ≤ 500 linhas.

### 5.3 `digest-image`

- `ImageRecipe` explícito: `formats` não vazio (AVIF/WebP), fallback `Jpeg` opcional/explícito,
  `widths` com preset nomeado `MOBILE_TO_2K` = `360, 640, 1024, 1600, 2048` (5 larguras; 2048 px
  reais; sem upscale e menos variantes se a origem for menor), qualidade por formato explícita,
  `strip_metadata`, `normalize_orientation`; saída = largura×formato (10 no preset com dois
  formatos), path server-generated; `ImageRecipe::mobile_to_2k()` documenta o preset, não é
  `Default`. Decoder/encoder via biblioteca ou ferramenta externa configurada (ADR); leitura em
  stream/arquivo temporário sem nome original.
- `PresentationMetadata::Image(ImageSet)`: `source_width`/`source_height`, `source_format`
  (bytes/`ffprobe`), `metadata_handling` (`stripped`/`preserved`), variantes com formato,
  dimensões, bytes, path, media type e `quality_reports` (métrica SSIM/equivalente, valor, limite,
  aprovação); nenhum EXIF/XMP/GPS cru, HTML/sizes/LCP decidido no worker. O consumidor
  (root/template) usa `srcset`/`sizes`/`<picture>`/`width`/`height`; fallback JPEG só se explícito.
- Segurança: allowlist raster (PNG/JPEG/WebP/AVIF/GIF com limite de frames), rejeita SVG/HTML/JS;
  limite de pixels/dimensão/frames/memória e timeout; imagem truncada/bomba → `digest.limit_exceeded`/
  `digest.tool_failed` sem crash; EXIF/GPS removidos quando receita pede (política explícita,
  preferir remover por padrão no preset); saída em quarentena; sem upscale; não sobrescrever
  original; nunca avaliar HTML/SVG.
- Testes: `image_preset_produces_five_widths_per_format`, `image_never_upscales`,
  `image_2048_means_pixels_and_small_source_emits_fewer_variants`,
  `image_quality_report_has_metric_threshold_and_approval`,
  `image_metadata_is_presentation_only_without_html`,
  `image_jpeg_fallback_only_when_explicit`,
  `image_strips_exif_orientation_normalized`, `image_rejects_svg_html_js`,
  `image_rejects_over_pixel_limit_and_truncated`, `image_output_paths_are_server_generated`,
  `image_put_derivatives_are_quarantined`; fixtures reais pequenas + ferramenta/fake quando
  aplicável; golden de dimensões/formato/qualidade, não de bytes do encoder (varia por versão).
- DoD 5.3: ADR de ferramenta/biblioteca (versão, licença, hash, opções, sandbox) anexada;
  `cargo test --features digest-image,memory` (e `--all-features`) verde; quality/overhead
  medidos em fixture representativa e registrados; remoção de limite de pixels/SVG/upscale/
  quality gate falha testes; ferramenta ausente = adaptador `not_run`, orquestração via fake.

### 5.4 `digest-audio` e `digest-ai-transcribe`

- `AudioRecipe`: saída `OggOpus` (e `WebmOpus` explícito), sample rate/canais/bitrate/VBR
  explícitos, limite de duração/bytes, metadados; ferramenta/libopus configurada; saída em
  quarentena; `AudioSet`/`MediaTrack` expõem duração/codec/transcrição e idioma/rótulo para o
  consumidor montar `controls`, transcrição acessível e `loading="lazy"` progressivo fora da
  dobra. `TranscriptionConfig`/`TranscriptionPolicy::Require|BestEffort` só na feature
  `digest-ai-transcribe`; provider local/HTTP concreto no root, credenciais via secret,
  sem rede por padrão, egress allowlist/TLS/timeout/retention/PII, idioma/limites explícitos;
  áudio/PII fora de log/span.
- Saídas de transcrição: WebVTT padrão e SRT/texto/Markdown quando receita pedir; texto da IA
  é dado não confiável, escapado/limitado, sem HTML ativo; timestamps validados/ordenados; VTT
  gerado com cabeçalho e cues sanitizados (`srclang`/`label` no consumo); provider/modelo/versão
  no manifesto; idempotência por manifesto/versão (IA não determinística); `Require` falha job
  em erro, `BestEffort` registra `digest.transcription_failed` no manifesto e entrega áudio se
  política permitir (sem silêncio).
- Testes: `audio_opus_recipe_outputs_selected_containers`,
  `audio_rejects_over_duration_and_invalid_input`, `audio_metadata_policy_explicit`,
  `audio_track_metadata_has_language_label_and_kind`,
  `transcription_require_fails_on_provider_error`, `transcription_best_effort_records_failure`,
  `transcription_never_uses_network_unless_configured` (provedor fake local),
  `transcription_vtt_is_escaped_and_valid`, `transcription_sends_no_pii_to_logs`,
  `audio_outputs_are_quarantined`; ferramenta externa real condicional e registrada.
- DoD 5.4: ADR de codec/ferramenta e de transcrição (privacidade, provider, rede, limites)
  anexadas; `cargo test --features digest-audio` e `--features digest-audio,digest-ai-transcribe`
  verdes; sem chamada externa em teste padrão; remoção de `Require`/sanitização VTT/limite de
  duração falha testes; `not_run` explícito para codec/ferramenta ausente.

### 5.5 `digest-pdf`

- `PdfRecipe`/`PdfProfile` explícitos (`PdfA2b`, `PdfA3b`, `PdfUa1`/`PdfUa2` conforme ferramenta
  e validador reais); conversão em ferramenta isolada (Ghostscript/OCRmyPDF/Pandoc/LibreOffice
  conforme ADR), sem shell/rede, timeout/limites; entrada PDF; PDF cifrado exige política/senha
  explícita ou rejeita; remover JS/launch/embutidos/formulários ativos; OCR só se receita pedir;
  não rasterizar silenciosamente; saída em quarentena.
- Validação obrigatória: cada perfil tem comando de validação independente (veraPDF/equivalente)
  configurado; resultado `validated|unverified|failed` no `DigestOutcome`/manifesto; `unverified`
  não vira `Ready` como "conforme" pelo root; falha de validação é `digest.validation_failed`;
  artefato/versão do validador registrado. PDF/UA não é "garantido" por conversão: só se prova
  com validador e fixture; sem validador = `not_run`/`unverified`, nunca verde implícito.
- **Limite de acessibilidade:** validação não prova título/idioma/alt text/ordem de leitura;
  `DocumentSet`/manifesto registram `title`, `language`, `source_format`, `pdf_profile` (token
  estável, ex.: `pdfa-2b`), `metadata_handling = not_controlled` e validação/limitações em
  `ValidationReport`; DocInfo/XMP crus não são expostos; quando a entrada não fornece
  alt/estrutura, marcar `unverified` e documentar; OCR não inventa alt; não anunciar
  “PDF/UA conforme” só pelo exit code do validador.
- Testes: `pdf_profiles_require_explicit_choice`, `pdf_removes_active_content_and_embeds`,
  `pdf_encrypted_input_policy_explicit`, `pdf_validation_result_recorded_and_unverified_blocks_claim`,
  `pdf_missing_alt_or_language_is_unverified_not_conformant`,
  `pdf_does_not_silently_rasterize`, `pdf_tool_timeout_cleans_temp`,
  `pdf_output_quarantined`; fixtures PDF/A/UA e validador real quando disponível (senão
  `not_run` documentado).
- DoD 5.5: ADR de ferramentas/validador/perfis e limitações de conformidade; testes de
  ferramenta fake + validação real/`not_run`; remoção da etapa de validação falha teste que exige
  `unverified`; relatório em `docs/evidence/pdf.md` com versões/artefatos; arquivos ≤ 500 linhas.

### 5.6 `digest-sheets`

- `SpreadsheetRecipe` explícito: abas selecionadas/todas, `CsvPerSheet` (UTF-8, RFC 4180,
  delimitador/quoting e `CsvPolicy` de neutralização explícitos), `AccessibleHtmlTable` via
  `html-auy` (caption/thead/tbody/th scope/scope row/col, sem scripts/estilos livres); output
  paths/nomes server-generated; parser de planilha em biblioteca/ferramenta sem shell/rede.
- Tabela responsiva/acessível: wrapper `role="region"` + `aria-labelledby` + `tabindex="0"`,
  cabeçalhos sticky, adaptação por `@container`/layout empilhado com rótulos acessíveis,
  preservação de `rowspan`/`colspan`/unidades/cabeçalhos de linha; `TableSet` com `source_format`
  (`xlsx`/`ods` detectado pelo container), caption,
  idioma, linhas/colunas, truncamento/chunking; limites de tamanho (tabela grande divide ou
  rejeita); CSV não é equivalente acessível; testar teclado/leitor de tela.
- Segurança/acessibilidade: rejeitar formatos com macro (`xlsm` etc.); não executar fórmulas,
  não buscar links externos; limites de abas/linhas/colunas/células/bytes; células escapadas;
  conteúdo embutido (HTML/imagens/links) não vira markup ativo; ordem de abas/células
  determinística; UTF-8 inválido tratado conforme receita (erro explícito); CSV injection é
  escolha documentada, HTML sempre escapa; cor nunca é único sinal.
- Testes: `sheets_csv_per_sheet_utf8_rfc4180`, `sheets_html_table_semantics_and_escape`,
  `sheets_responsive_region_headers_and_accessible_labels`,
  `sheets_large_table_is_chunked_or_rejected`, `sheets_macros_rejected`,
  `sheets_formulas_not_evaluated`, `sheets_limits_sheets_rows_cols_cells`,
  `sheets_csv_injection_policy_explicit`, `sheets_outputs_quarantined`,
  `sheets_html_uses_html_auy_without_active_content`.
- DoD 5.6: ADR da dependência de parser/`html-auy` (somente adapter/feature) anexada; testes
  com `--features digest-sheets,memory` e `--all-features`; remoção de escape/limite/macro
  rejeitada falha testes; `--no-default-features` sem `html-auy`; documentação de
  acessibilidade/limitações e verificação de teclado/AT registrada.

### 5.7 `digest-docs`

- `DocumentRecipe` explícito: entrada allowlist (DOCX/ODT/RTF/TXT/Markdown/EPUB/HTML sanitizado;
  formatos com macro rejeitados/limpos conforme política) e saídas declaradas (`Markdown`,
  `Html`, `Pdf(PdfProfile)`, `Docx`, `Odt`); ferramentas Pandoc/LibreOffice headless/validador
  configuradas com caminho/versão/hash, sem shell/rede, workspace isolado, limites de
  tamanho/páginas/tempo; PDF usa `PdfProfile`/validação da 5.5.
- **Sanitização server-side:** HTML de saída passa por parser/serializador allowlist dedicado e
  vetted, separado do builder `html-auy` (que não deve ser presumido sanitizador `[INFERENCE]`),
  sem scripts/iframes/forms/event handlers/URLs remotas, sem parse→serialize repetido (mXSS);
  nunca usar `innerHTML`. A Sanitizer API nativa é client-side/limitada (Safari ausente); só
  fallback de preview com DOMPurify feature-detectado, nunca defesa única. CSP/`nosniff`/
  `sandbox` são defesa adicional. `Markdown` desabilita HTML cru ou passa pelo allowlist;
  anexos/objetos embutidos removidos; links externos não buscados; documentos cifrados exigem
  política explícita; macros nunca executadas; metadados/PII conforme receita; conversão falha
  estruturada e limpa temp. HTML acessível: `title`, `lang`, headings/landmarks, tabelas
  semânticas, alt text e links descritivos; não inventar alt.
- Testes: `docs_formats_allowlist_and_macro_policy`, `docs_html_sanitized_no_active_content`,
  `docs_html_sanitizer_is_server_side_and_blocks_mxss`,
  `docs_html_has_title_lang_headings_and_alt_policy`,
  `docs_links_not_fetched_and_no_network`, `docs_limits_size_pages_timeout`,
  `docs_encrypted_input_explicit_policy`, `docs_markdown_escapes_untrusted`,
  `docs_outputs_quarantined`, `docs_pdf_reuses_pdf_validation`; ferramentas reais condicionais,
  fakes para orquestração; fixtures com scripts/embeds/macros.
- DoD 5.7: ADR de ferramentas/formatos/sanitização; testes `--features digest-docs,memory` e
  `--all-features`; ferramenta ausente `not_run`, nunca verde; remoção de sanitização/rede
  bloqueada/limites falha testes; docs de limitações; arquivos ≤ 500 linhas.

### 5.8 `digest-video`

- `VideoRecipe` explícito: saídas declaradas (`WebmAv1Opus`; `Mp4H264Aac` opcional sujeito a
  codecs), resolução/bitrate/CRF/escada explícitos, sem upscale, `faststart` para MP4, limites de
  duração/resolução/frames/bytes/concorrência; FFmpeg/ffprobe caminho/versão/hash/args fixos,
  sandbox/timeout, sem GPU por padrão; HLS/DASH/DRM fora até ADR; original preservado; saída
  quarentena; `VideoSet`/`MediaTrack` expõem dimensões/duração/codecs/poster/legendas para o
  consumidor emitir `<video width height controls poster preload>` e `<track kind="captions"
  srclang label>`.
- Legendas: normalizar faixas existentes para WebVTT sanitizado; transcrição nova via
  `digest-ai-transcribe` com política explícita; mux/sidecar decidido pela receita; poster/still
  é derivado normal (respeita limites de imagem); metadados removidos conforme receita; sem
  buffer do vídeo inteiro; ferramenta stderr sanitizado; prova de env/sem shell. Consumo web:
  `loading="lazy"` só fora da dobra (progressivo, Chrome/Edge 150; fallback por
  `preload`/`IntersectionObserver`); autoplay apenas mudo/curto com `prefers-reduced-motion` e
  controle de pausa/volume (WCAG 1.4.2).
- Testes: `video_outputs_selected_profiles_and_no_upscale`,
  `video_rejects_over_duration_resolution_and_malformed`,
  `video_metadata_has_dimensions_duration_poster_and_tracks`,
  `video_subtitles_sanitized_webvtt`, `video_requires_explicit_transcription_policy`,
  `video_frame_limits_and_timeout_cleanup`, `video_tool_runner_no_shell_no_network_by_default`,
  `video_outputs_quarantined`, `video_poster_limits_image_policy`; FFmpeg real em fixture
  pequena quando disponível, `not_run` documentado caso contrário.
- DoD 5.8: ADR de codecs/FFmpeg/sandbox/limites; testes `--features digest-video,memory` e
  `--all-features`; remoção de limite/sandbox/escape de legenda falha testes; evidência em
  `docs/evidence/video.md`; nenhuma promessa de bit-exatidão entre versões.

### 5.9 `digest-zip`

- `ArchiveRecipe` explícito: extração em stream para workspace isolado; cada entrada chamada por
  `Storage::put` (quarentena) com path server-generated/CAS; nome original só metadata; limites
  obrigatórios (entradas, bytes totais, razão de compressão, nome, profundidade de aninhado
  explícita, timeout/memória, saídas totais); ZIP aninhado só com permissão explícita; entrada
  cifrada só com política/senha explícita (senha nunca logada).
- Segurança: rejeitar/skip com relatório para `..`, absoluto/drive/UNC, `\`/controle,
  symlink/hardlink, duplicata ambígua; nunca escrever fora do workspace; nunca executar conteúdo;
  cada entrada tem tipo/estado próprios; falha parcial é `partial` no manifesto (não finge
  sucesso completo); staging/CAS; `DropGuard` e varredura de boot para crash/órfãos; zip bomb/
  poliglota é hostil; sem carregar arquivo inteiro; limite de saídas totais e por entrada.
- Testes: `zip_extracts_entries_as_individual_quarantined_objects`,
  `zip_rejects_traversal_absolute_symlink_and_duplicates`,
  `zip_rejects_bomb_ratio_and_entry_limit`, `zip_limits_total_bytes_and_nested_depth`,
  `zip_encrypted_requires_explicit_policy`, `zip_partial_report_on_entry_failure`,
  `zip_cleanup_on_cancel_and_no_outside_write`,
  `zip_startup_sweep_removes_crash_workspace`, `zip_concurrent_output_uses_cas`,
  `zip_never_executes_entries`; fixtures maliciosas construídas em teste.
- DoD 5.9: ADR de parser/limites; testes `--features digest-zip,memory` e `--all-features`;
  remoção de cada limite/rejeição/DropGuard/CAS falha teste correspondente; evidência de
  desempenho com arquivo grande sintético; arquivos ≤ 500 linhas.

### 5.10 `digest-code`

- `CodeRecipe` explícito: texto UTF-8 (limite de bytes/linhas; binário/controle rejeitado ou
  escapado explicitamente), linguagem declarada ou mapeada pelo root (desconhecida → texto
  puro), saída HTML estático via `html-auy`/highlighter server-side: `<pre><code>` com spans de
  token e classes CSS estáticas, line numbers opcionais; **sem JavaScript/CodeMirror em runtime,
  sem execução/compilação/shell/rede, sem recurso externo**; CSS sem `@import`/URL livre; saída em
  quarentena como derivado normal.
- Segurança/acessibilidade: escape obrigatório de `<`, `>`, `&`, aspas; highlighter não
  interpreta HTML do código; testar payloads `</code><script>`, `<img onerror>`, `<!--`,
  Unicode/controle, linha gigante; nenhum `style`/`on*`; HTML final é dado (se servido, CSP do
  router); sem preview executável. Token/contraste AA sem cor como único sinal; números de linha
  `aria-hidden`/fora do texto copiado ou coluna separada; linhas longas em região rolável focável
  com nome acessível ou `pre-wrap`; `lang`/classe quando conhecida; `CodeSet` com title/language/
  line_count/truncamento.
- Testes: `code_escapes_xss_payloads_in_static_html`, `code_unknown_language_is_plain_text`,
  `code_limits_bytes_lines_and_control_chars`, `code_output_has_no_script_or_event_attributes`,
  `code_no_external_css_import_or_url`, `code_line_numbers_are_hidden_from_copy_and_at`,
  `code_long_lines_are_keyboard_scrollable_or_wrapped`, `code_contrast_is_not_color_only`,
  `code_output_is_quarantined`, `code_only_utf8_text_input_accepted`; fixture com HTML/SVG/JS
  prova escape; nenhum processo executa código.
- DoD 5.10: ADR de highlighter/`html-auy`/CSS estático; `cargo test --features digest-code,memory`
  e `--all-features` verdes; remoção de escape/CSP/limite/rolagem falha testes;
  `--no-default-features` sem `html-auy`; docs de uso alertam que HTML é pre-styled estático e
  dado não confiável.

## 3. Matriz de testes, ferramentas e evidência

- Todo teste de adaptador externo que depende de ferramenta não instalada deve ser explicitamente
  `ignored`/`not_run` com motivo/versão no relatório; nunca retornar `ok`. CI pode ter job com
  container de ferramentas; `docs/evidence/<feature>.md` registra ferramenta/versão/args/fixture/
  resultado. Testes de orquestração usam executável falso temporário sem rede; testes de
  privacidade usam provider fake local.
- `tests/ui_digest.rs` roda com `--all-features`; `tests/ui.rs` continua all/no-default;
  `cargo check/test --no-default-features` não deve compilar nenhum módulo `digest-*`/
  `encrypt-at-rest`; `cargo hack`/loop explícito de features compila cada feature isolada e
  combinações críticas (`digest-image`, `digest-audio,digest-ai-transcribe`,
  `digest-docs,digest-pdf`, `encrypt-at-rest`, `digest-password-export`).
- **Gate transversal:** sandbox ausente falha antes de executar; varredura de boot limpa
  workspace de crash; `ToolConfig` rejeita versão/hash divergente e PATH/hostil; `cargo deny`/
  advisories/SBOM cobre deps e ADR de licença de ferramenta cobre binários; concorrência/CAS de
  saída tem teste; `EncryptedBackend` roda suíte de backend Memory/Disk/S3; `PresentationMetadata`
  é testado sem HTML e com smoke de consumo no root/`_fire-test` (`<picture>`/`srcset`/`sizes`,
  `<video>`/`<track>`, tabela responsiva, código); fuzz/proptest para ZIP/VTT/HTML/Markdown e
  mutation testing nos gates de limite/escape/sandbox/redaction; proto só na fronteira do root
  (se usada) com teste de schema/limites/redação; `--no-default-features` não compila proto.
- Instrumentação: fechar `required_ops` por feature em `tools/check_instrumentation.sh` (core não
  exige ops opcionais; com feature compilada, `check_instrumentation.sh` exige); spans sem
  nome/path/prompt/senha/chave/transcript/bytes/manifesto; zero-cost test; overhead de
  encrypt/worker em `benches/overhead_digest.rs` (criterion dev-dep) com evidência; `not_run`
  explícito onde ferramenta ausente.
- Segurança de dependências: cada feature pesada entra com ADR (licença, versão, manutenção,
  `deny`, `machete`, unsafe de terceiro avaliado); nenhuma dependência pesada no núcleo; sem
  `unsafe` no nosso código; sem shell; caminhos/argumentos fixos; permissões de workspace;
  remoção de gates (limites, escape, env_clear, DropGuard, senha, AEAD AAD, validação PDF,
  sandbox, CAS) muda teste para vermelho.

## 4. DoD da etapa 5

1. `MODULE.md` atualizado com features opcionais/seams inalterados (3), `public.contracts` dos
   tipos públicos sob feature (`DigestConfig`, `DigestJob`, `DigestRecipe`, `DigestPlan`,
   `DigestOutcome`, `PresentationMetadata`, `DigestError`, `DigestWorker`, `EncryptedBackend`
   etc. com a feature correspondente) e invariantes de cada receita com `oracle`;
   `docs/ref/boundary-contracts.jsonl` derivado com Contrato de Fronteira `boundary-contract/1`;
   `tools/check_instrumentation.sh` com `required_ops` por feature; `docs/design/05-...`
   referenciado; `docs/usage/` com uso/limitações por feature, performance/acessibilidade, avisos
   de KDF/senha e `not_run`; `docs/ref/api.txt` inclui a superfície das features.
2. ADRs `0004` (extensão/worker/runner/sandbox), `0005` (encrypt-at-rest/PRF-SIV-índice),
   `0006` (password format/KDF/limites), ADRs de ferramentas/licença/hash (imagem/áudio-IA/PDF/
   vídeo/docs/validador) e ADR de proto se houver processo separado, anexadas no mesmo diff;
   nenhuma porta/trait pública nova além da ADR 0007 (`StorageBackend`) e ADR 0001
   (`TokenCodec`).
3. `./tools/verify.sh` verde duas vezes; `cargo test --all-features --locked` verde; `cargo test
   --no-default-features --locked` verde; cada feature crítica compila/testa isolada com
   `--locked` (`cargo hack check --each-feature --locked`); UI digest verde;
   `tools/check_instrumentation.sh` verde por escopo de feature; `tools/check_file_length.sh .`
   sem arquivo > 500 linhas; `cargo public-api`/`docs/ref/api.txt` atualizado; ferramenta ausente
   `not_run` com versão/motivo.
4. Nenhuma execução de código do asset; todo derivado em `Quarantined` até `promote` observado;
   sandbox fail-closed, cleanup de cancelamento/crash e temporários decifrados protegidos;
   nenhum segredo/senha/chave/path/transcript/PII em erro/span/log/fixture/doc; metadados de
   apresentação puros e testados no consumidor; overhead/qualidade medidos/documentados.
5. **Teste de remoção:** desligar `DropGuard`/varredura de boot falha limpeza; desligar limite de
   zip/pixels/duração/tamanho falha teste de limite; desligar escape de HTML/código/VTT ou
   sanitização server-side falha teste de XSS/mXSS; desligar validação PDF/`unverified` falha
   teste de conformidade; desligar `env_clear`/args fixos/sandbox/CAS falha teste do runner/
   concorrência; desligar senha/AAD/redaction/PRF-índice falha testes de export/encrypt;
   desligar acessibilidade/rolamento/contraste falha teste correspondente. Reverter e registrar.
6. Nada da etapa 5 é publicado sem as etapas 6 (integração/aceite) e 7 (instrumentação final/
   publicação); features opcionais desligadas não alteram checksums/contrato do núcleo;
   protobuf/HTML/MCP/A2A não entram no contrato do storage.
