# storage-auy — sequência, gates e DoD

**Status: rascunho.** Plano de implementação; não é contrato. Autoridade: `MODULE.md` (etapa 0),
`docs/design/*.md` e ADRs. Este documento fixa a ordem executável, o comum a todas as etapas e
o baseline Rust 1.100; os detalhes de cada etapa ficam nos documentos `08`–`14`.

## 1. Regras que valem em todas as etapas

1. **Base antes do comportamento:** se `./tools/verify.sh` falhar, conserte a base antes de
   alterar contrato/caso de uso.
2. **Vermelho primeiro:** toda garantia nova nasce de teste/prova que falha pelo motivo certo
   (runtime ou compilação). Teste que passa sem a implementação não é prova.
3. **Gate medido:** etapa só fecha com o comando da etapa verde depois da última edição. O fechamento
   roda `./tools/verify.sh` duas vezes seguidas, sem flake; saída/artefato ficam registrados.
4. **Sem default silencioso:** nenhum tipo de segurança/configuração ganha `Default`, fallback de
   ambiente, valor mágico implícito ou `Option` que esconda escolha obrigatória. Constante nomeada
   é explícita e documentada; construtor validado devolve `Result`/newtype já válido.
5. **Sem `unsafe`:** `#![forbid(unsafe_code)]`; sem `unwrap`/`expect`/`panic`/índice/cast na
   biblioteca; aritmética checada; `get`/`try_reserve`; erros com `source` e `code` estável.
6. **Fronteira:** storage não importa `router-auy`, `axum`, `auth-auy`, `db-auy`, `log-auy`,
   `telemetry_otel` nem subscriber; HTTP e protocolo agêntico são root/router.
7. **Instrumentação desde o primeiro caso de uso:** toda função pública e interna com regra/I/O
   usa `commons_auy::auy_trace!`/`auy_trace_result!` com módulo `"storage"`; o alvo derivado é
   `auy-storage` (público) ou `auy-storage.internal` (interno). A biblioteca emite, nunca instala
   subscriber; `STATUS` não é inventado.
8. **ADR no mesmo diff** quando abrir costura, criar porta pública (incluindo persistência
   `StorageBackend`), mudar contrato/evento, introduzir dependência com decisão de segurança,
   mudar MSRV/toolchain, mudar gate ou publicar com `not_verified`/`waived`. Template:
   `docs/adr/TEMPLATE.md` (fonte: `project-guidelines/templates/docs-adr-TEMPLATE.md`). Em C3,
   `docs/ops/runbook.md` mantém plano adversarial, rollback e procedimento de incidente.
9. **Arquivos ≤ 500 linhas**; separar por responsabilidade em vez de criar pasta técnica global.
10. **Evidência:** medição/benchmark/gate reporta comando, commit, máquina e resultado; o que não
    foi executado é `not_run`/`not_measured`, nunca verde inferido.

## 2. Baseline Rust 1.100 e toolchain

- `rust-toolchain.toml`: `channel = "1.100.1"`, `components = ["clippy", "rustfmt"]`,
  `profile = "minimal"` — o patch exato congela o texto dos diagnósticos de `trybuild`.
- `Cargo.toml`: `edition = "2024"`, `resolver = "3"`, `rust-version = "1.100"`, `license = "MIT OR
  Apache-2.0"`, `include` restrito a `src/`, README, LICENSE, CHANGELOG; workspace/lints copiados
  do template (`project-guidelines/templates/Cargo-crate.toml`, `lints.toml`, `cargo-config.toml`,
  `clippy.toml`, `rustfmt.toml`, `deny.toml`, `typos.toml`).
- **MSRV 1.100 exige ADR** (`docs/adr/0000-msrv-toolchain-1.100.md`): crate novo sem baseline
  publicado; justifica `std::mem::DropGuard` para cleanup de staging e `Result<T, !>` em helper
  interno realmente infalível. Se a MSRV 1.92 for exigida depois, a ADR decide e o código remove
  `DropGuard`/`!`; não se usa feature 1.100 "por acidente" com MSRV 1.92.
- Perfil release do workspace: `overflow-checks = true`, `lto = "fat"`, `codegen-units = 1`,
  `panic = "abort"`, `strip = "symbols"`; dev mantém `overflow-checks = true`. Sem
  `target-cpu=native`; PGO só com perfil reproduzível e evidência (etapa 7).
- `[lints.cargo] unused_dependencies = "deny"` e `redundant_homepage = "deny"` conforme skill
  Cargo 1.100; `.cargo/config.toml` do template aplica `min-publish-age` na publicação.
- Lints são contrato: `forbid(unsafe_code)`, `deny(missing_docs, unreachable_pub)` na superfície,
  grupos clippy de correção/suspeita/estilo/complexidade/performance; allow só com `reason` e
  ADR quando contrariar o padrão estrito do corpus.

### 2.1 Otimização e determinismo do núcleo (Rust 1.100)

| Tema | Decisão para o storage |
|---|---|
| Cópia | `Bytes`/`Arc<[u8]>`/`Arc<str>` em payloads, paths e backend compartilhado; nada de `Vec<u8>` copiado por chunk; `BodyStream` entrega `Bytes` |
| Alocação | `try_reserve` para tamanho de entrada não confiável; nunca `with_capacity` de tamanho vindo de header/token; mapa de metadata/lista usa `BTreeMap`/ordem explícita, não `HashMap` |
| Futuro assíncrono | `BoxFuture`/`ListStream` boxed só na fronteira da porta `dyn`; operação interna evita box por chunk; medir `size_of_val`/`large_futures` se avisar; sem `Box::pin` por frame |
| Erro | `Error` `#[non_exhaustive]`; construtor de erro `#[cold]` + `#[inline(never)]`; orçamento `const _: () = assert!(size_of::<Error>() <= 128);` com prova de mutação (baixar para 0 deve quebrar `cargo check`) |
| Hot path | `#[inline]` só em helper pequeno de cruzamento de crate, guiado por bench; não anotar tudo; `black_box` em micro-bench; sem `unsafe`/allocador customizado sem perfil medido |
| Disco | container atômico em arquivo único (cabeçalho + payload) para commit por `rename`; `BufReader`/`BufWriter` com buffer explícito; `spawn_blocking`/pool limitado, nunca bloquear reactor; lock/arquivo temporário sem lock atravessando `.await` |
| Stream | `put` conta bytes e faz hash incremental; `get`/range abre só o intervalo; `list` pagina por `ListLimit`; nenhum `collect()` ilimitado; backpressure no canal/stream |
| Instrumentação | `auy_trace!`/`auy_trace_result!` sem capturar argumentos; DEBUG desligado não lê relógio/aloca; `elapsed_ns` do `commons_auy::telemetry::Clock`, nunca `Instant::now`/`WallClock` |
| Segurança | `DropGuard` para staging/temp em erro/cancelamento; chaves/tokens com `Debug` redigido e zeroização no codec; token limitado antes de decodificar AEAD; sem path/token em span/erro |

## 3. Ordem das etapas

| Etapa | Depende de | Entrega | Gate de saída (além do comum) |
|---|---|---|---|
| 0 | — | Scaffold, `MODULE.md` (campos obrigatórios, `adoption: critical`, invariantes com `oracle`), `docs/ref/boundary-contracts.jsonl` derivado, ADR 0000 (MSRV/toolchain), `README.md`, `tools/check_instrumentation.sh` com `required_ops` inicial, toolchain/perfil, `tools/verify.sh`, CI/docs canônicos | `./tools/verify.sh` verde 2×; `tools/check_file_length.sh .`; `tools/gen_boundaries.py --check` (ou `repo gen --check`); `check_instrumentation.sh --self-test`; `docs/adr/README.md` e `docs/ops/runbook.md` presentes |
| 1 | 0 | Contrato, erros, limites/política (`UrlPolicy` privada via `UrlPolicyParts`), `WritePrecondition`, provas UI | `cargo test --test ui --locked` (all/no-default); `check_instrumentation.sh` com `required_ops` do script não vazio; mutação do orçamento de `Error` |
| 2 | 1 | Backend port, ADR 0007 (`seam`/dono/gatilho), `MemoryBackend`, `Storage` e invariantes de estado | Testes de quarentena/promote/stream/limites; captura de spans; `--no-default-features` |
| 3 | 2 | `StorageUrls`, `UploadOptions`/`UploadPrecondition`, tipos de URL/claims, `TokenCodec`, AEAD/rotação, ADR 0001 | Testes de token/redação/expiração/rotação; UI de URL/claims; feature `links` |
| 4 | 2, 3 | `DiskBackend` (container + lock), `S3Backend`/RustFS, ADRs 0002/0003 | Testes de disco, concorrência, crash/cancelamento; evidência S3/RustFS; features |
| 5 | 3, 4 | Features opcionais de digestão/otimização, transcrição, `encrypt-at-rest` e exportação com senha; ADRs 0004–0006 (+ ferramenta/licença/hash); tipos públicos em `public.contracts`/`docs/ref/api.txt` | Testes por feature, UI digest, limites/redação/sandbox fail-closed/CAS/metadados+HTML acessível; suíte de backend para `EncryptedBackend`; ferramenta real ou `not_run`; `--no-default-features` intacto |
| 6 | 3, 4, 5 | Contrato de integração router/root e projeção agêntica (sem HTTP no crate) | Revisão contra `router-auy 0.3.0`; aceite no root/fire-test; `not_run` explícito do que não rodou |
| 7 | 0–6 | Instrumentação completa, benchmarks, docs, empacotamento, runbook/rollback e relatório final | `verify.sh` 2×; `check_instrumentation.sh`; `cargo package`/`publish --dry-run --locked`; evidência de overhead; liberação assinada/ADR |

## 4. Comandos e gates

Criar `tools/verify.sh` na etapa 0 com `set -euo pipefail`, falhando com mensagem (não pulando)
se ferramenta exigida faltar. Conteúdo mínimo:

```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo clippy --all-targets --no-default-features --locked -- -D warnings
cargo test --all-features --locked
cargo test --no-default-features --locked
cargo test --test ui --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo hack check --each-feature --locked
typos
bash tools/check_instrumentation.sh
bash tools/check_file_length.sh .
cargo deny check
cargo machete
```

- `cargo test --all-features --locked` inclui doc tests; repetir `--test ui` explicitamente para
  deixar a prova de compilação visível no relatório. `Cargo.lock` é commitado em biblioteca e
  `--locked` é obrigatório em todos os comandos Cargo do gate; `typos` e
  `cargo hack check --each-feature --locked` (quando houver 2+ features) também são gates.
- `docs/ref/api.txt` é gerado por `cargo public-api` e revisado no diff; `docs/ref/divergencias.md`
  e `docs/ref/matriz-aceitacao.md` são derivados das operações reais, não escritos à mão.
- `tools/check_instrumentation.sh` nasce com `--self-test` (par `bad`/`good`) e modo projeto lê
  a própria lista `required_ops` e os `seams` do `MODULE.md`; na etapa 0 a lista pode ser vazia
  (medido 0/0), a partir da etapa 1 a lista é não vazia e cobertura ausente falha. Não há skip
  silencioso.
- `cargo deny`/`cargo machete`/`typos`/`rustfmt`/`clippy` são gates do template; se ausentes no
  ambiente, reportar `not_run` no relatório e instalar no CI — não remover o gate do `verify`.
- Quando o CLI MAIA existir: `cargo run -p auy -- verify module=storage --strict` (ou
  `repo verify module=storage --strict`) é o gate final; até lá, `./tools/verify.sh` é o gate
  declarado no `MODULE.md`. Gate reporta `pass|fail|not_verified|waived`, não booleano.
- `tests/ui` roda com toolchain pinada `1.100.1`; `TRYBUILD=overwrite` só local e o `.stderr`
  alterado é revisado linha a linha. Nunca regenerar `.stderr` para "passar" sem investigar.
- Features opcionais (`digest-*`, `encrypt-at-rest`) entram a partir da etapa 5: cada uma compila
  isolada e em `--all-features` (`cargo hack`/loop) e o núcleo continua verde em
  `--no-default-features`; sem protobuf/HTML/MCP/A2A no contrato do storage. Teste que depende
  de ferramenta externa ausente (FFmpeg, Ghostscript, LibreOffice, validador PDF, leitor ZIP
  independente) fica `not_run`/`ignored` com motivo/versão; não é sucesso implícito nem motivo
  para remover a feature do `verify`. Ferramenta exige ADR de licença/versão/hash/sandbox;
  ausência de sandbox é falha (`digest.sandbox_unavailable`), não execução degradada; workspace
  de crash/órfão tem varredura de boot; metadados de apresentação/HTML do consumidor e KDF
  limitado de ZIP AES são documentados e testados.

## 5. Explicitismo: matriz de `Default` e construtores

| Tipo | `Default`? | Construção obrigatória | Por que |
|---|---|---|---|
| `StorageLimits` | Não | `StorageLimits::new(...) -> Result<_, Error>` | limites finitos (objeto, metadata, path, token, list) sem fallback |
| `Storage` | Não | `Storage::new(Arc<dyn StorageBackend>, StorageLimits)` | backend e limites explícitos; sem I/O ou ambiente |
| `PutOptions` / `ListOptions` / `GetOptions` | Não | literal completo (`PutOptions.precondition` único; `GetOptions::full()`) | nenhuma opção de segurança preenchida por omissão |
| `UploadOptions` | Não | literal completo; `UploadPrecondition` sem `Match` | capability URL não substitui objeto publicado |
| `ListLimit` / `Ttl` / `PublicBaseUrl` / `UrlPolicy` / `UrlPolicyParts` | Não | `try_new`/`new(parts)` validado; `UrlPolicy` privada (E0451) | evita 0, infinito, HTTP, base livre, TTL trocado/inválido |
| `WritePrecondition` / `UploadPrecondition` | Não | variantes nomeadas; sem flag par | elimina a combinação contraditória `if_match` + `if_none_match` |
| `Capabilities` / `ObjectState` | Não | literal nomeado com os três campos (sem `Default`); enum fechado | backend declara recursos; estado nasce explícito |
| `Metadata` | Não | `try_new(BTreeMap<...>)` validado | chaves/valores limitados e ordenados |
| `StorageUrls` | Não | `StorageUrls::new(Storage, Arc<dyn WallClock>, Arc<dyn TokenCodec>, UrlPolicy)` | chave/codec/relógio/política no root |
| `UploadUrl` / `DownloadUrl` | Não | só `StorageUrls` emite | newtypes opacos e distintos |

Nenhum tipo acima tem `from_env`, `load`, `default_for_tests` público ou `Option` que signifique
"use o padrão inseguro". Testes usam construtores explícitos.

## 6. Prova de compilação: regra e limites

- **O que é garantido pelo compilador** (newtype opaco, operação tipada, ausência de `Default`,
  argumento obrigatório, `Error` não exaustivo externamente, `forbid(unsafe_code)`) tem fixture
  `tests/ui/fail/*.rs` com `// invariant:`/`// expected:` e `.stderr` revisado; um `pass/` pareado
  garante que o uso correto compila. Lista detalhada nas etapas 1/3; inclui `UrlPolicy` literal
  privado (E0451), `UrlPolicyParts`/`PutOptions`/`UploadOptions` sem campo obrigatório (E0063),
  `PutOptions` com flags antigas (E0560), `upload_url(PutOptions)` (E0308) e argumentos faltantes
  de `Storage::new`/`StorageUrls::new` (E0061), cada um com `pass/` pareado.
- **O que depende de entrada dinâmica** (path inválido, token expirado/adulterado, stream acima
  do limite, ETag concorrente) é validação runtime com erro estruturado e teste nomeado; o desenho
  não chama isso de erro de compilação. A fronteira de compilação é o tipo: não se constrói
  `ObjectPath`/`UploadUrl`/`DownloadUrl`/`StorageLimits` inválido fora do construtor.
- **Asserção `const`** (`size_of::<Error>() <= 128`) é verificada em `cargo check`; a prova de
  mutação reduz o limite a 0 e exige falha do compilador; depois reverte. Registrar no relatório.
- Fixtures não usam `unsafe`, `unwrap`/`expect` para "facilitar"; o harness `tests/ui.rs` é
  externo ao crate e compila com as features do comando. Snapshots só sob `1.100.1`.

## 7. Definição de pronto comum (checklist de etapa)

- [ ] Testes/provas falharam antes e passam depois; nenhum teste foi afrouxado para passar.
- [ ] `MODULE.md`/`docs/ref/boundary-contracts.jsonl` atualizados quando `public`, invariantes,
      comandos ou seams mudaram; `tools/check_instrumentation.sh` atualizado quando operação
      obrigatória mudou (derivados regenerados, nunca editados à mão).
- [ ] ADR anexada no mesmo diff quando o gatilho disparou (MSRV, costura, dependência, gate).
- [ ] `./tools/verify.sh` verde duas vezes seguidas depois da última edição; comando e resultado
      no relatório; `not_run`/`not_measured` explícitos.
- [ ] `tools/check_file_length.sh .` sem arquivo > 500 linhas; `tools/check_instrumentation.sh`
      cobre `required_ops` do script; remoção de cada gate tocado muda o resultado (teste de
      remoção).
- [ ] Nenhum segredo/token/path de usuário em span, erro, fixture, golden ou doc.
- [ ] Documentação de uso/CHANGELOG atualizada só quando o comportamento/contrato mudou; sem
      narrativa de sessão nem timestamp gerado.
