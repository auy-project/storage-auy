# Etapa 7 — instrumentação, evidência, documentação e publicação

**Status: rascunho.** plano de implementação; não é contrato. Depende das etapas 0–6. Entrega: cobertura
completa de instrumentação, provas de custo/redação, documentação de crate, pacote e relatório
final de gates. Publicação (tag/push/crates.io) só acontece com autorização explícita e depois
de todos os gates verdes; nada neste documento afirma que já foi publicado.

## 1. Instrumentação completa

- Fechar `required_ops` em `tools/check_instrumentation.sh` contra
  `docs/design/04-padroes-e-commons.md` §3.2: toda função pública e interna com regra/I/O tem
  `auy_trace!`/`auy_trace_result!` com alvo `"storage"`,
  `public`/`internal` corretos, `elapsed_ns` do `commons_auy::telemetry::Clock` (nunca
  `Instant::now`/`WallClock`/`SystemTime`), sem capturar argumentos/path/metadata/token/chave.
- `tools/check_instrumentation.sh`:
  - modo projeto: lê `seams` do `MODULE.md` e a própria lista `required_ops`, varre módulos
    obrigatórios e exige cada op com o alvo `auy-storage`/`auy-storage.internal` correspondente;
    falha listando op/alvo/arquivo e o comando de correção; considera escopo de features
    (`disk`/`s3`/`links`/`digest-*`/`encrypt-at-rest` só quando compiladas;
    `--no-default-features` não exige ops de backend/extensão, mas exige as do core; sem skip
    silencioso);
  - `--self-test`: fixture `bad` (falta op/alvo) deve falhar e `good` deve passar; rodar no
    `verify.sh`; teste de remoção: desligar uma macro de op pública deve fazer o script falhar
    (não basta regex no vazio).
- Provas de comportamento em testes próprios (arquivo por prova para `OnceLock` de clock, como no
  router): `tests/observability.rs` (captura local vê `name=op`, alvo público/interno, par
  `phase=enter|exit`, `outcome`, só campos da allowlist), `tests/telemetry_timing.rs`
  (`elapsed_ns` = diferença do `set_clock` determinístico), `tests/telemetry_zero_cost.rs`
  (`PanicClock` com `DEBUG` desligado não é chamado, sem evento/alocação no caminho desligado),
  `tests/telemetry_redaction.rs` (token falso, URL, metadata sensível não aparecem em spans/erros/
  `Debug`/envelope), `tests/telemetry_boundary.rs` (sem `tracing_subscriber`/`opentelemetry`/
  `telemetry_otel`, sem `set_global_default`/`init`, sem `otlp`).
- `tracing` só em `dev-dependencies` para captura; biblioteca não instala subscriber, não lê
  `RUST_LOG`/`OTEL_*`, não abre socket; `--no-default-features` mantém instrumentação via
  `commons-auy` default.
- Nenhum `variant`/campo livre novo sem ADR e allowlist do commons; se um campo de bytes for
  necessário, propor extensão ao commons com dono/população/ADR, não inventar `storage.path` etc.

## 2. Overhead e perfis (medição real, não prosa)

- `benches/overhead.rs`: micro-benchmarks de operações grandes o suficiente para medir custo do
  macro (ex.: `ObjectPath::parse`, `Storage::head`/`put` em `MemoryBackend`, `verify_upload`),
  usando `criterion` apenas em `dev-dependencies` (ou harness equivalente justificado); `std::hint::black_box`;
  comparar `DEBUG` desligado vs ligado (capture layer local em binário de bench próprio, sem
  subscriber global); registrar versão Rust/commit/máquina/comando.
- Metas provisórias do guideline/design 04: overhead desligado ≤ 1% e ligado ≤ 3% (se a meta não
  for atingida, registrar número real, investigar alocação/relógio e decidir com ADR; não
  "arredondar" nem remover a medição). `benches/profile_ops.rs`: elapsed por op de domínio;
  `docs/evidence/` recebe tabela/arquivo com metodologia, população, ambiente e resultado.
- Perfis de build: release do workspace (`overflow-checks=true`, `lto="fat"`, `codegen-units=1`,
  `panic="abort"`, `strip="symbols"`); dev com overflow; sem `target-cpu=native`; PGO opcional só
  com perfil reproduzível e evidência (não entra por padrão). Bench não roda no `verify.sh` sem
  budget; roda manual/CI agendado e o resultado é anexado.
- Evitar otimização prematura: medir `Body`/stream/encode de token; não adicionar `#[inline]` em
  massa nem `unsafe`/allocador customizado sem número que justifique.

## 3. Documentação de crate e operação

- `README.md` enxuto (≤60 linhas) e objetivo: o que é, quando usar, exemplo mínimo (sem expor
  segredo), links para `USAGE.md`/docs e COMANDOS; `USAGE.md` detalhado: composição do root
  (backend, `WallClock`, codec, limites/política), upload/download/quarentena/promote, erros e
  redação, features e matriz `--no-default-features`; `CHANGELOG.md` inicial (Keep a Changelog/
  versão 0.1.0) sem narrativa de sessão; `MODULE.md` completo com `read_first`, comandos,
  invariantes com `oracle`, seams com `seam`/dono/gatilho e `public.contracts` exato;
  `docs/ref/boundary-contracts.jsonl` derivado com Contratos de Fronteira `boundary-contract/1`
  (nunca editado à mão); `SKILL.md`/`llms.txt`/`llms-full.txt` em inglês como material auxiliar
  para agentes (nunca normativo, sem metadado duplicado de `MODULE.md`).
- `docs/usage/` (web/root/agentes/operação) quando aplicável: fluxo de rotas do root (não
  duplicar `design/01`/`02`/`03`), exemplos de integração com `router-auy 0.3.0`, redação de logs,
  Caddy/edge, operação de quarentena/scanner/backends; `docs/ops/runbook.md` para plano
  adversarial, backup/limpeza de órfãos, rollback de artefato promovido/publicação/rotação de
  chave, incidente e diagnóstico; `docs/ops/telemetria.md` com ops/allowlist/redação e
  retenção no root; `docs/ref/glossario.md` quando houver vocabulário repetido; `docs/evidence/`
  com resultados de gates/bench/S3/RustFS.
- Documentação das extensões opcionais: como consumir `PresentationMetadata` (`<picture>`/
  `srcset`/`sizes`, `<video>`/`<track>`, tabela responsiva, código acessível), CSP por classe de
  HTML derivado, HTML sem JS, mídia lazy progressiva e limites/`not_run`; aviso explícito de que
  ZIP AES-256 é compatibilidade com KDF legado e não substitui `encrypt-at-rest`; sandbox
  fail-closed/licenças/hash de ferramentas; protobuf/MCP/A2A somente no root/adaptador.
- `cargo doc --no-deps --all-features` com `RUSTDOCFLAGS="-D warnings"`; exemplos de doc
  compilam (doc tests) ou são marcados `ignore` com motivo; links de docs verificados; `typos` se
  disponível; nenhum token/chave/path real/IP/host interno em docs, exemplos, golden ou fixtures.
- Documentação de erro/HTTP: envelope do root não expõe `reproduce`/`hint`/path/token; `USAGE.md`
  documenta essa projeção sem duplicar `Diagnostic`; `Capabilities` de cada backend e limitação
  (S3 digest/conditional, disco lock) explícitas.
- Exemplos públicos de HTML/HTTP/Web API usam elementos/atributos e nomes padrão (`title`/`lang`/
  `alt`, `width`/`height`, `srcset`/`sizes`, `loading`/`fetchpriority`, `track`/`controls`,
  `Range`/`If-*`/`Repr-Digest`/`Content-Range`) e não aplicam front matter/template de MDN aos
  documentos internos do projeto; `mdn-web-api-docs` é referência de documentação de API web,
  não de arquitetura do storage.
- `docs/README.md` atualizado com estado final; `design/` permanece plano histórico (não
  vira contrato); ADRs 0000–0007 (e as ADRs de ferramentas de mídia da etapa 5) linkadas no
  `MODULE.md`/README; `docs/usage/` descreve cada feature opcional e suas limitações/`not_run`;
  `docs/ops/runbook.md` descreve rollback, incidente e rotação de chave.

## 4. Gate final e empacotamento

Comandos mínimos no fechamento (após a última edição, sem edições pendentes):

```sh
./tools/verify.sh
./tools/verify.sh
cargo test --all-features --all-targets --locked
cargo test --no-default-features --locked
# matriz de features opcionais (cada uma isolada e combinações críticas)
cargo check --features digest,digest-image,digest-audio,digest-ai-transcribe,digest-pdf --locked
cargo check --features digest-sheets,digest-video,digest-docs,digest-zip,digest-code --locked
cargo check --features digest-password-export,encrypt-at-rest,memory --locked
cargo check --features links,disk,s3,memory --locked
cargo hack check --each-feature --locked
cargo public-api --diff-git-checkouts v0.1.0 HEAD
cargo package --allow-dirty --locked
cargo publish --dry-run --allow-dirty --locked
cargo deny check
cargo machete
typos
cargo doc --no-deps --all-features
bash tools/check_file_length.sh .
bash tools/check_instrumentation.sh --self-test
bash tools/check_instrumentation.sh
```

- `./tools/verify.sh` precisa passar **duas vezes seguidas** com mesmo resultado; registrar
  saída/commit/ambiente. Quando `repo`/CLI MAIA existir: `repo verify module=storage --strict`
  também é rodado e seu relatório (`pass|fail|not_verified|waived`, `claim`/`not_proven`) anexado;
  se ausente, `not_run` explícito (não substituir por "verde").
- `cargo package --list` confere `include` (sem `_ref/`, `draft/`, segredos, docs internas além
  das declaradas); `cargo publish --dry-run` valida empacotamento/registro local sem publicar;
  `cargo semver-checks` sem baseline é `not_measured`; `cargo audit`/`deny` sem ignores não
  justificados; MSRV 1.100 coerente com `rust-version`/CI; license files MIT/Apache-2.0 presentes
  conforme template; `Cargo.lock` é commitado no repositório (fora do pacote publicado) e todo
  comando Cargo do gate usa `--locked`; `docs/ref/api.txt` via `cargo public-api` fecha a superfície
  pública; plano adversarial/rollback em `docs/ops/runbook.md` e proveniência/licença das
  dependências e ferramentas estão anexadas às ADRs; liberação de toda entrega exige revisão humana e
  assinatura/convenção de release do workspace.
- CI (template `project-guidelines/templates/ci.yml`): fmt, clippy all/no-default, test
  all/no-default, doc, deny, machete, file length, instrumentation, UI; S3/RustFS em job/serviço
  ou `not_run` registrado; nenhum job de publicação sem secret configurado; crates.io só com
  autorização e token no ambiente/secret do repositório, nunca no diff/log.
- Publicação (quando autorizada): verificar nome/versão `0.1.0` no `Cargo.toml`, `CHANGELOG.md`,
  licença, repo URL, `README`; commit/tag assinados conforme convenção do workspace (C3 do MAIA
  16: liberação assinada em toda entrega); tag `v0.1.0`; `cargo publish --dry-run --locked` antes;
  publicar uma vez; verificar versão no crates.io/`cargo search` ou API; registrar resultado. Sem
  tag/push/publicação se qualquer gate obrigatório estiver vermelho/`not_verified` sem ADR humana.

## 5. Relatório final de gates (modelo)

| Gate | Comando/artefato | Resultado | Evidência |
|---|---|---|---|
| verify (2×) | `./tools/verify.sh` | `pass|fail|not_run` | saída/commit |
| UI | `cargo test --test ui` all/no-default | `pass|fail` | `.stderr` revisado |
| instrumentação | `tools/check_instrumentation.sh` + self-test | `pass|fail` | relatório de ops |
| overhead | `benches/overhead.rs` | medido/`not_run` | `docs/evidence/overhead.md` |
| S3/RustFS | testes de integração | `pass|not_run` | `docs/evidence/s3-rustfs.md` |
| digestão/cripto | testes por feature/matriz; ferramentas reais; suíte de backend do `EncryptedBackend`; sandbox/licença/hash; metadados/HTML a11y | `pass|not_run` | `docs/evidence/<feature>.md` |
| web/agente | aceite root/fire-test; CSP de HTML derivado; relatório de acessibilidade/AT; proto de fronteira se usado | `pass|planned|not_run|manual` | relatório do root |
| MAIA | `repo verify module=storage --strict` | `pass|not_verified|not_run` | gate report |
| contrato | `MODULE.md` + `docs/ref/boundary-contracts.jsonl` (`boundary-contract/1`) + `cargo public-api` | `pass|fail` | `docs/ref/api.txt` |
| pacote | `cargo package --locked`/`publish --dry-run --locked` | `pass|fail` | lista/arquivo |

- `not_run`/`not_measured`/`waived` são explícitos no relatório; `waived`/`not_verified` exige ADR
  humana conforme `project-guidelines/docs/02` §2.1/§2.3, nunca é selo de verde.
- O relatório final não contém segredo/token/path real; cita comandos e resultados observados.

## 6. DoD da etapa 7

1. `required_ops` completo em `tools/check_instrumentation.sh` e `check_instrumentation.sh` verde
   com self-test; captura/timing/zero cost/redação/fronteira verdes; nenhum campo fora da
   allowlist nem subscriber na biblioteca.
2. Medições de overhead registradas em `docs/evidence/` com ambiente/metodologia/resultado; metas
   fora atingidas têm número real + decisão/ADR, não omissão.
3. README/USAGE/CHANGELOG/MODULE/docs de uso/ops/evidence atualizados; `cargo doc -D warnings`;
   links verificados; nenhum segredo/PII/path real; `docs/README.md` mapa final.
4. `./tools/verify.sh` verde duas vezes; `cargo package --list --locked`/`cargo publish
   --dry-run --locked` verdes; `cargo deny`/`machete`/`typos`/`cargo hack check --each-feature
   --locked` sem violação; `cargo public-api`/`docs/ref/api.txt`, `MODULE.md`
   (`public.contracts`) e `docs/ref/boundary-contracts.jsonl` (`boundary-contract/1` derivado)
   verdes; MAIA `repo verify` verde ou `not_run` explícito; `docs/ops/runbook.md` com plano
   adversarial/rollback/release assinada e `docs/ops/telemetria.md` atualizado; teste de remoção
   dos gates tocados executado e registrado.
5. Nenhum arquivo > 500 linhas; nenhum `TODO`/stub/fake fallback; features todas verificadas
   (`--no-default-features`, `--all-features` e cada feature relevante); relatório final entregue.
   Publicação só após autorização explícita; até lá o estado é "pronto para publicar", não
   "publicado".
