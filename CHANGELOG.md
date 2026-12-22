# Changelog

All notable changes to this project are documented here. Format follows Keep a Changelog and
Semantic Versioning.

## [0.3.0] - 2026-12-22

### Adicionado

- Metadados puros de apresentação por tipo (ADR 0019), sem expor metadados crus/PII:
  - `MetadataHandling` (`stripped`/`best_effort`/`preserved`/`not_controlled`),
    `ImageSourceFormat`, `TableSourceFormat` e `DocumentSourceFormat`, todos `#[non_exhaustive]`
    com `as_str`.
  - `ImageSet.source_format`/`metadata_handling`; `AudioSet`/`VideoSet.metadata_handling`;
    `TableSet.source_format`; `DocumentSet.source_format`/`pdf_profile`/`metadata_handling`.
- Global documentado (`docs/design/05`, `docs/design/12`, `USAGE.md`) e finalizado em `_fire2`.
- Instrumentação completa (ADR 0020): variantes internas `traced_sync!`/`traced_async!`/
  `traced_value_sync!` garantem evento `exit` com `outcome=err` em corpos com `?`/`return`;
  `required_ops` cobre 189 operações; testes de observabilidade, timing determinístico, custo
  zero, redação e fronteira; benchmarks `overhead`/`profile_ops` e evidência em
  `docs/evidence/overhead.md` (metas de ≤3% com `DEBUG` ativo não atingidas e registradas).

### Alterado

- Todo derivado continua em quarentena; PDF declara `metadata_handling = not_controlled` e expõe
  apenas título/idioma/perfil; conversão externa com remoção pedida declara `best_effort`.
- Versão do workspace elevada para `0.3.0`; SKILL, llms, llms-full, MODULE e README sincronizados.

## [0.2.0] - 2026-12-22

### Adicionado

- `DigestWorker::promote_outputs(&DigestOutcome)`: promove derivados `Quarantined` por ETag,
  reconfere `Ready` por `head` (ETag/tamanho/digest) e propaga `digest.output_conflict` sem
  apagar o que já foi promovido (ADR 0018).

### Corrigido

- Contagem de páginas PDF extraída para helper compartilhado entre `digest-pdf` e `digest-docs`,
  tolerante a `/Type/Page`, `/Type /Page` e whitespace, ignorando `/Pages`/lookalikes; saída sem
  contagem observável falha fechada em `max_pages` e entrada não observável registra limitação
  (ADR 0017).

### Alterado

- Versão do workspace elevada para `0.2.0`; README, SKILL, llms, USAGE, MODULE e evidências
  sincronizados com as etapas 0–5 e com `DigestWorker::promote_outputs`.

## [0.1.0] - 2026-12-22

### Added

- Precondição explícita `AbsencePrecondition` no port de escrita (`BothAreas`/`QuarantineOnly`),
  usada pela rotação em `Ready` para não sobrescrever quarentena concorrente.
- Limites de serviço aplicados a path lógico, metadata e paginação em `put`/`head`/`delete`/
  `promote`/`list`/`quarantine` e nas URLs assinadas.
- Contrato inicial `storage-auy 0.1.0`: `ObjectPath`, `Storage`, verbos de quarentena/promoção,
  limites e erros estáveis com `code`/`exit_code`/`retryable`.
- Backends `MemoryBackend` (`memory`) e `DiskBackend` (`disk`) com container atômico, lock por
  path, capacidades explícitas e redação de erros.
- Backend `S3Backend` (`s3`) com streaming sem multipart, `expected_size` obrigatório,
  `Capabilities` honestas (`range=true`, `digest=false`, `conditional_write=false`) e validação
  explícita de endpoint/bucket/prefixos/credenciais.
- URLs assinadas opacas (`links`): `StorageUrls`, `TokenCodec`, `AeadTokenCodec`, `Keyring` e
  rotação por `kid` com XChaCha20-Poly1305; relógio de parede `WallClock` injetado.
- Instrumentação `commons-auy` em toda operação pública/interna nomeada, gate
  `tools/check_instrumentation.sh --self-test`, contratos de fronteira derivados em
  `docs/ref/boundary-contracts.jsonl` e provas de compilação `tests/ui`.
- Plano de implementação em `docs/design/` (etapas 0–7).
- Etapa 5 (features opcionais, `default = []`):
  - `digest` base: `DigestWorker`/`DigestConfig`/`DigestLimits`/`DigestPlan`/`DigestOutcome`,
    receita `CopyRecipe`, fingerprint determinístico, origem fenced por ETag/tamanho, saída via
    quarentena/CAS, sandbox fail-closed com argv fixo, `env_clear`, rede negada e kill de grupo.
  - Receitas: `digest-image` (AVIF/WebP/JPEG explícito, 5 larguras, sem upscale, relatório de
    qualidade), `digest-audio` (+`digest-ai-transcribe`: Opus/Ogg e transcrição/VTT opcional sem
    rede por padrão), `digest-pdf` (perfis A/UA explícitos, Ghostscript, validação separada
    Validated/Unverified), `digest-sheets` (XLSX/ODS/CSV, fórmula não executada, HTML acessível com
    `html-auy`), `digest-video` (perfis WebM/MP4, poster, legendas), `digest-docs` (conversão e
    sanitização server-side), `digest-zip` (parser bounded, rejeita traversal/symlink/bomba),
    `digest-code` (HTML estático escapado, sem execução), `digest-password-export` (ZIP AES-256
    com senha opaca; não substitui `encrypt-at-rest`).
  - `encrypt-at-rest`: `EncryptedBackend`/`EncryptedConfig`/`EncryptedKeyring` com XChaCha20-
    Poly1305 por chunk, AAD/versão, nome físico PRF sem path/extensão/mídia/estado, rotação de
    chave e reencrypt explícito.
  - ADRs 0004–0015, evidências `docs/evidence/*.md`, UI `tests/ui_digest` (pass/compile-fail),
    provas de feature isolada e gate `feature.isolation`.
  - Limitações registradas: S3/RustFS real, `verapdf`/PDF-UA real, provedor de IA real, validação
    independente de players/Office e revisão manual de navegador/AT ficam `not_run` neste ambiente.

### Changed

- `S3Backend` falha fechado quando ETag ou tamanho observado estão ausentes/inválidos.
- Leitura interna da digestão usa `openat`/`NOFOLLOW` confinado ao workspace, sem caminhos livres.
