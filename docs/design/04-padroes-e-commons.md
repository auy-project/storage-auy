# storage-auy — padrões do projeto, instrumentação e `commons-auy`

**Status: rascunho.** revisão de desenho, adendo a [`00-superficie.md`](00-superficie.md); não é
`MODULE.md`, contrato congelado nem autorização de implementação.
**Fontes:** `project-guidelines/docs/05-observabilidade.md`, `06-superficie-publica.md`,
`07-estrutura.md`, `09-ergonomia.md`, `13-otimizacao-determinismo-e-garantia.md`,
`16-limite-de-500-linhas.md`, `checklists/crate-ready.md`; `commons-auy/MODULE.md` e os
`MODULE.md`/`USAGE.md` de `operation`, `diagnostic`, `telemetry`, `telemetry_otel`, `agent`,
`cache`, `semantic`, `audit`, `trust`, `parity` e `spec`; `router-auy/docs/adr/0001-telemetria-via-commons-auy.md`
e os testes de observabilidade do router; [`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md).

## 0. Veredito

O `storage-auy` deve nascer alinhado ao modelo MAIA em C3 (`adoption: critical`), com três
decisões estruturais que valem desde o primeiro arquivo:

1. **`commons-auy` é a única dependência de contrato compartilhado.** O crate consumidor declara
   `commons-auy = "0.1.1"` nas features padrão (`default = []`); não há cópia paralela de
   `OperationId`, `Code`, `CacheClass`, vocabulário de agente ou macros de telemetria. O
   `otlp` e o `telemetry_otel` são do composition root, nunca do storage.
2. **Instrumentação de função é contrato.** Toda função pública e toda função interna com regra
   ou I/O usa `commons_auy::auy_trace!` ou `commons_auy::auy_trace_result!`, com alvos
   `auy-storage` (público) e `auy-storage.internal` (interior). A biblioteca emite; o root
   instala o subscriber. Nada de `#[instrument]`, `Instant::now`, subscriber global, exporter
   ou campo livre.
3. **Há dois relógios, com nomes diferentes.** `commons_auy::telemetry::Clock` é a costura
   monotônica de `elapsed_ns` para spans; a expiração de URL precisa de tempo de parede e deve
   ser a porta `WallClock` (ou `TimeSource`) injetada em `StorageUrls`. O desenho
   [`00-superficie.md`](00-superficie.md) passa a usar `WallClock`; não se injeta
   `telemetry::Clock` em `Storage` nem se usa `WallClock` para medir span.

O restante deste documento fixa onde cada namespace entra, quais operações são instrumentadas,
como a redação e os erros seguem o padrão e quais provas são exigidas antes de `verify --strict`.

## 1. Dependências, papéis e fronteira

| Dependência / papel | Pode | Não pode |
|---|---|---|
| `commons-auy` (`default`) | `operation`, `diagnostic`, `telemetry`, `agent`/`cache`/`semantic` só no adaptador/root quando couber | Habilitar `otlp` na biblioteca; chamar `telemetry_otel::init`; importar `tracing-subscriber`/`opentelemetry` no crate |
| Contrato (`src/contract.rs`, tipos) | `ObjectPath`, `ObjectInfo`, `ObjectState`, `Etag`, `MediaType`, `StorageLimits`, portas | I/O, framework HTTP, SDK S3, relógio do sistema, ambiente |
| Casos de uso (um verbo por arquivo) | `put`, `get`, `head`, `delete`, `list`, `quarantine`, `promote`, emissão/validação de URL | `new`/`resolve`/`std::env`/`SystemTime::now`; regra de outro módulo |
| Mundo (adaptadores) | `disk.rs`, `s3.rs`, `memory.rs` (fake), codec/criptografia, leitura/escrita de stream | Regra de quarentena, transição de estado, autorização, headers de usuário |
| Composition root (fora do storage) | Escolher backend, credenciais, chave AEAD, `WallClock`, `StorageLimits`, subscriber, OTLP, scanner e rotas | Ser chamado pelo caso de uso |
| Outros módulos | `router-auy` entrega HTTP; `auth-auy` identifica; `db-auy`/`log-auy` guardam fatos; `html/template` mostram | Ser importados pelo contrato/núcleo do storage; exceção explícita: adaptadores opcionais `digest-sheets`/`digest-code`/`digest-docs` podem compor `html-auy` atrás de feature + ADR (ver [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md)); `storage-auy` não depende de `router-auy`/`axum` |

Consequências diretas:

- O contrato não conhece `axum`, `router-auy`, `rust-s3`, SDK AWS nem `tokio` como tipo público;
  `Body`/`BodyStream` e `BoxFuture` são tipos neutros, como no router.
- `Storage::new` recebe backend já aberto e limites explícitos, sem I/O. `DiskBackend::open` e
  `S3Backend::connect` são construtores de mundo chamados no root; `.env` e segredos ficam no root.
- O orçamento de costuras é explícito: `StorageBackend` (troca disk/S3/memory), `WallClock`
  (tempo de parede) e `TokenCodec` (terceira costura pública `fake|swap`, com ADR no mesmo
  diff). `Scanner` não é costura do storage: é porta do root/worker, ligada por `Storage::get` e
  `promote`.
- Nada de estado global mutável, `OnceLock` de configuração ou `lazy_static`; o único relógio
  global é o de telemetria do `commons-auy`, instalado pelo root/teste, não pelo storage.
- Extensões opcionais (`digest-*`, `encrypt-at-rest`) não adicionam costura nem importam HTML/
  protocolo/protobuf no contrato; ferramentas externas, wrapper de sandbox, provider de IA,
  protobuf de fila e HTML de consumo ficam em features de mundo/root/adaptador. FFI/`pre_exec`/
  bindings C que exijam `unsafe` não entram na biblioteca: vão para processo/wrapper externo ou
  crate/worker separado com ADR. Ferramentas exigem ADR de licença/versão/hash/sandbox e
  temporários em texto claro têm política explícita (0700/tmpfs/volume cifrado/expurgo).

## 2. Matriz de uso do `commons-auy`

| Namespace | Onde entra | Uso concreto no storage | O que não entra / prova |
|---|---|---|---|
| `operation` | Código do storage (nomes de span) e adaptador/root | Ops de span `storage.<op>` e ops de root `media.<verb>` são validadas por `OperationId::try_new` em teste; um único texto atravessa span, erro, log e tool | Não é registry nem autorização; storage não constrói `OperationId` por concatenação livre. Prova: todo literal de op aceito por `OperationId`. |
| `diagnostic` | Erro público e adaptador HTTP/CLI | `Error` do crate é `thiserror` + `#[non_exhaustive]`, com `code()`, `exit_code()`, `retryable()`, `reproduce()` e `hint()`; o adaptador monta `Diagnostic`/`DiagnosticInput` com `Code` validado. `Retryability::Timeout` só em `storage.timeout` | O erro de biblioteca não carrega `Diagnostic` necessariamente; não há `&str` cru em `Code`/`Message`/`Hint`/`Reproduce`; nada de segredo em mensagem/dica. Prova: todos os códigos validam em `Code::try_new`; envelope redigido. |
| `telemetry` | Toda função pública e interna com regra/I/O | `auy_trace!`/`auy_trace_result!` com `public`/`internal`, alvo `auy-storage`/`auy-storage.internal`, `elapsed_ns` pela costura do commons; `variant` só se declarado no `MODULE.md` | Não instala subscriber; não lê clock sem DEBUG; não usa `#[instrument]`; não captura argumentos; campos fora da allowlist do commons (`phase`, `op`, `outcome`, `variant`, `elapsed_ns`, `error.type`, `lang`, `status`) não são inventados. |
| `telemetry_otel` | Só composition root | Root habilita `otlp`, constrói `Config::from_env()` e chama `init` uma vez; storage não depende dessa feature | Storage não importa `telemetry_otel`, não lê `OTEL_*`, não abre socket. Prova: teste de fronteira/`cargo machete`/`deny`. |
| `agent` | Só adaptador/root de agente | `ToolId` derivado do registro de operações, `AgentToolState`, `AgentStreamEvent`, `ConfirmationId`/`ConfirmationDecision`/`ConfirmationOutcome` na projeção; `ConfirmationDecision` é dado, não autorização | Storage não importa `commons_auy::agent`; não há `bool` de confirmação nem enum paralelo; `ToolId` é validado pelo adaptador, não pelo storage. |
| `cache` | Root/`router-auy` | Vocabulário mínimo quando a superfície de resposta usa classe; capability URL é `NoStore` | Storage não emite `Cache-Control`; `CacheClass::Private` não vira automaticamente `private, no-store`; a política final é `CachePlan`/root. Prova: nenhum header HTTP no storage. |
| `semantic` | Root/projeção de agente/UI | Root pode projetar `ObjectInfo`/estado em `SemanticNode` para status, resumo, trace e visual | Storage não cria `SemanticNode` nem campo `a11y.*`/`security.*`; `status` de telemetria só vem da projeção semântica, não de invenção local. |
| `audit` | Futuro self-audit de configuração/regras, se houver | `Finding`/`Report` ordenados por posição e ordem de regra | Não é envelope de erro; storage não transforma `Error` em relatório de auditoria nem inventa regras sem dono. |
| `trust` | Root/política de allowlist | `PolicyRecord` com dono, versão e gatilho para allowlist de mídia/scanner no root | Não é autorização nem conteúdo da allowlist; storage não decide `DetectedType` nem libera tipo. |
| `parity` | Testes de paridade/golden | Comparação de bytes de saída determinística e `Manual` explícito quando aplicável | Não entra no runtime; não promove julgamento manual a verde. |
| `spec` | Só se houver tabela gerada no futuro | Cabeçalho `@generated` + SHA-256 de insumo TOML, se o storage criar tabela derivada | `spec::digest` não é digest de objeto; o digest de conteúdo é `Sha256` do storage. Não há tabela gerada hoje. |

O storage não precisa importar todos os namespaces para “usar o commons”: ele usa o que a
responsabilidade exige (`operation`, `diagnostic`, `telemetry`) e deixa `agent`, `cache`,
`semantic`, `audit`, `trust`, `parity` e `spec` para o papel que os possui. Isso evita um
segundo contrato de agente, cache ou semântica dentro do storage.

## 3. Instrumentação por função

### 3.1 Forma obrigatória

```rust
use commons_auy::{auy_trace, auy_trace_result};

pub fn parse(raw: &str) -> Result<ObjectPath, Error> {
    auy_trace_result!(public, "storage", "storage.object_path.parse", {
        validate_path(raw)
    })
}

fn validate_path(raw: &str) -> Result<ObjectPath, Error> {
    auy_trace_result!(internal, "storage", "storage.object_path.validate", {
        // regra de segmento/travessia; o laço interno não é instrumentado
        check_segments(raw)
    })
}

pub fn new(backend: Arc<dyn StorageBackend>, limits: StorageLimits) -> Self {
    auy_trace!(public, "storage", "storage.service.new", {
        Self { backend, limits }
    })
}
```

Regras:

- O segundo argumento é sempre `"storage"`; o alvo é derivado pela macro
  (`auy-storage` para `public`, `auy-storage.internal` para `internal`). Não existe target por
  função nem por arquivo.
- `auy_trace_result!` para `Result`; `auy_trace!` para retorno direto. Em `Result`, a macro
  registra `outcome=ok|err` e o campo de erro definido pelo `commons-auy`; o nome do erro de
  domínio não vai para o span.
- Corpos com `?` ou `return` antecipado usam `traced_sync!`/`traced_async!` (ou
  `traced_value_sync!` para retorno direto): o macro do commons expande o corpo diretamente e
  uma saída antecipada pularia o evento `exit`; a variante interna isola o corpo em closure ou
  bloco assíncrono para preservar `enter`/`exit` com `outcome=err` (ADR 0020). Os macros do
  commons continuam a forma preferida em corpos lineares.
- O span cobre a função que **possui** a operação/regra, não o laço de chunks, o parser de um
  linha ou um helper sem decisão. Em operação de stream, o span cobre a admissão/operação, não
  cada frame lido.
- `variant` A/B não existe na primeira versão. Se for introduzido, é enum/token declarado no
  `MODULE.md`, derivado da mesma operação, e a comparação de `elapsed_ns` é feita no adapter;
  nunca `variant = "control"`/`"novo"` livre fora do manifesto.
- A macro não captura argumentos (`skip_all` é implícito). Nunca use `#[instrument]` para
  “completar” um campo; se um campo novo for realmente necessário, ele entra na allowlist do
  `commons-auy` com dono, população e ADR — não no storage.
- `elapsed_ns` vem de `commons_auy::telemetry::Clock::now_ns`; o storage não chama
  `Instant::now()` nem usa `WallClock` para medir. Em teste, `set_clock` é instalado uma vez em
  binário de teste próprio, como no router; a biblioteca nunca chama `set_clock`.

### 3.2 Operações planejadas (lista em `tools/check_instrumentation.sh`)

Nomes abaixo são o mínimo para que o gate estrutural possa exigir cobertura sem ambiguidade. A
lista final é fixada em `tools/check_instrumentation.sh` (`required_ops`); nomes mudam só com
ADR, coerentes com a cobertura de `obs.instrument.coverage`.

| Função / papel | Alvo | `op` |
|---|---|---|
| `ObjectPath::parse` | `public` | `storage.object_path.parse` |
| validação interna de path | `internal` | `storage.object_path.validate` |
| `MediaType::try_new` (se público) | `public` | `storage.media_type.try_new` |
| validação de metadata | `internal` | `storage.metadata.validate` |
| `StorageLimits::new` | `public` | `storage.limits.new` |
| `Storage::new` | `public` | `storage.service.new` |
| `Storage::capabilities` | `public` | `storage.service.capabilities` |
| `Storage::put` | `public` | `storage.put` |
| `Storage::get` | `public` | `storage.get` |
| `Storage::head` | `public` | `storage.head` |
| `Storage::delete` | `public` | `storage.delete` |
| `Storage::list` | `public` | `storage.list` |
| `Storage::quarantine` | `public` | `storage.quarantine` |
| `Storage::promote` | `public` | `storage.promote` |
| `StorageUrls::new` | `public` | `storage.urls.new` |
| `StorageUrls::upload_url` | `public` | `storage.urls.upload_url` |
| `StorageUrls::download_url` | `public` | `storage.urls.download_url` |
| `StorageUrls::verify_upload` / `verify_download` | `public` | `storage.urls.verify_upload` / `storage.urls.verify_download` |
| validar política de URL | `internal` | `storage.urls.policy_validate` |
| selar/abrir AEAD | `internal` | `storage.crypto.seal` / `storage.crypto.open` |
| contar/limitar stream de upload | `internal` | `storage.put.stream_limit` |
| staging e limpeza de put | `internal` | `storage.put.stage` |
| transição com ETag observado | `internal` | `storage.promote.fence` |
| paginação de lista/quarentena | `internal` | `storage.list.page` |
| abrir range/stream | `internal` | `storage.get.stream` |
| I/O de backend por operação | `internal` | `storage.disk.put`, `storage.disk.get`, `storage.disk.head`, `storage.disk.delete`, `storage.disk.list`; `storage.s3.put`, `storage.s3.get`, `storage.s3.head`, `storage.s3.delete`, `storage.s3.list` |
| abertura de mundos | `public` | `storage.disk.open`, `storage.s3.connect` |

- Cada operação de backend é um span por chamada lógica; **não** instrumente leitura de chunk,
  `poll`, loop de hash ou cada item de lista. Extensões opcionais têm ops definidas em
  [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md) §5
  (`storage.digest.*`, `storage.encrypt_at_rest.*`) e entram na lista `required_ops` de
  `tools/check_instrumentation.sh` por feature, mantendo o core em `--no-default-features`.
- `StorageBackend` é porta injetada; a regra de estado fica no caso de uso (`Storage`), então o
  mundo não acrescenta spans de decisão de quarentena.
- A lista pode ser adiada para implementação, mas `tools/check_instrumentation.sh` nasce com os
  `required_ops` que o gate vai cobrar; cobertura `not_measured` não é verde.

### 3.3 Async, stream e `spawn_blocking`

`Storage::put/get/head/delete/promote` são assíncronos porque a porta é de I/O. A macro de
`commons-auy` é a estrutura canônica, inclusive em função async (como em
`router-auy/src/form_method.rs`), mas o span deve ser curto e sem capturar argumentos. A espera
das próprias portas do storage faz parte da operação; não se abre span manualmente para
envolver `await` de tarefa alheia, `poll` ou `spawn_blocking`.

- não leve `Span`/`Entered` para dentro de `spawn_blocking`; passe dados e instrumente a
  chamada de fora;
- não abra span por frame de `BodyStream` ou por item de `ListStream`; o `op` é a operação;
- não segure lock atravessando `.await`; o `elapsed_ns` pertence à operação, não ao tempo de
  espera de um lock ou de uma tarefa alheia;
- timeout/retry de backend, se existir, tem teste determinístico próprio; não vire campo de
  erro livre no span.

## 4. Redação e custo

### 4.1 O que nunca entra em span, erro ou envelope

- token de capability, `UploadUrl`/`DownloadUrl`, chave AEAD, `kid` secreto;
- `ObjectPath` de usuário, nome original, metadata, corpo, header, query ou URI crua;
- mensagem de erro do backend, caminho absoluto, credencial S3/RustFS;
- e-mail, IP cru, id de usuário ou qualquer valor de alta cardinalidade.

`UploadUrl`/`DownloadUrl` têm `Debug`/`Display` manuais com `<redacted:...>`; `Error` não
repete segredo em `Display`/`hint`/`reproduce`. O envelope comum (HTTP) remove `reproduce`/`hint`
e path; a auditoria de negócio registra `ObjectPath` no root/`log-auy` com redação própria, fora
do span. A allowlist fechada de `commons_auy::telemetry::Field` é a única fonte de campos de
span: `phase`, `op`, `outcome`, `variant`, `elapsed_ns`, `error.type`, `lang` e `status` (estes
dois últimos quando houver projeção semântica no root). Não crie `storage.path`,
`storage.token` ou `storage.bytes` no span; se uma métrica de bytes for necessária, conte-a no
adapter/root a partir do resultado da operação ou proponha extensão ao `commons-auy` com ADR.

### 4.2 Custo zero com DEBUG desligado

- Sem subscriber que aceite `DEBUG`, a macro não lê o relógio, não aloca e não emite evento; o
  teste usa `PanicClock` como no router e deve passar.
- O storage não instala subscriber, não lê `RUST_LOG`/`OTEL_*`, não abre socket e não depende de
  `tracing-subscriber`.
- `RUST_LOG=auy-storage=debug` mostra a superfície; `auy-storage.internal=debug` acrescenta o
  interior. Não existe target por função.

## 5. Erro e diagnóstico

O erro de biblioteca é um `enum Error` público, `#[non_exhaustive]`, `Send + Sync + 'static`,
`thiserror`, com `source` encadeado e **sem** `ObjectPath`/token/credencial; o contexto lógico
fica no chamador/auditoria redigida do root. O envelope é uma projeção de adaptador/CLI/HTTP:

| Requisito | Forma |
|---|---|
| Código estável | `Error::code() -> &'static str` no formato `storage.*`; todo código passa por `commons_auy::diagnostic::Code::try_new` em teste |
| Saída de processo | `Error::exit_code() -> u8` conforme canônico: `2` inválido, `3` não encontrado, `4` conflito, `5` I/O, `6` timeout, `7` config |
| Retentativa | `Error::retryable()` verdadeiro **só** em `Timeout`; `TokenExpired`, `TooLarge` e `PreconditionFailed` não são retry automático |
| Reprodução/dica | `Error::reproduce()`/`hint()` em uma linha, sem segredo; o adapter converte para `DiagnosticInput` |
| Envelope | `commons_auy::diagnostic::{Code, Message, Reproduce, Hint, Severity, Retryability, Diagnostic}` no adaptador; não no núcleo como texto |
| Redação | `Display`/`Debug` sem token/key/URL assinada; erro HTTP sem `reproduce`/`hint`/path absoluto |

Códigos iniciais seguem [`00-superficie.md`](00-superficie.md) e
[`01-web.md`](01-web.md): `storage.invalid_path`, `storage.not_found`, `storage.state_conflict`,
`storage.precondition_failed`, `storage.invalid_range`, `storage.too_large`, `storage.unsupported`, `storage.io`,
`storage.timeout`, `storage.integrity_mismatch`, `storage.token_invalid`,
`storage.token_expired`, `storage.wrong_operation` e `storage.config_invalid`. `unsupported`
para capacidade de backend não suportada (`range`, `WritePrecondition`/conditional, `digest`); `unsupported` não deve
ser confundido com erro de I/O.

## 6. Provas, gates e evidência

Antes de `verify --strict`, o storage deve ter:

| Prova | O que afirma |
|---|---|
| `tests/observability.rs` | capture local (sem subscriber global) vê span `name=op`, alvo `auy-storage`/`auy-storage.internal`, par `phase=enter|exit`, `outcome` e só campos da allowlist; operação pública e interna produzem alvos distintos |
| `tests/telemetry_timing.rs` | com `set_clock` determinístico (arquivo próprio por `OnceLock`), `elapsed_ns` é a diferença entre as leituras; não usa `WallClock` |
| `tests/telemetry_zero_cost.rs` | `PanicClock` com `DEBUG` desligado não é chamado; sem alocação/evento |
| `tests/telemetry_redaction.rs` | token falso, `UploadUrl`/`DownloadUrl` falsas e metadata sensível não aparecem em spans, erros, `Debug` ou envelope; URLs redigem |
| `tests/telemetry_boundary.rs` | storage não importa `tracing_subscriber`/`opentelemetry`/`telemetry_otel`, não chama `set_global_default`/`init`, não habilita `otlp` |
| `tools/check_instrumentation.sh` | estrutura: todo módulo obrigatório tem macro `"storage"`, cada `required_ops` está presente com alvo `public|internal` e os dois alvos aparecem; falha lista operação/alvo e comando de correção |
| `benches/overhead.rs` / `benches/profile_ops.rs` | overhead desligado ≤1% e ligado ≤3% (metas provisórias do guideline), medição de `elapsed_ns` por op; registrado em `docs/evidence/` com commit, máquina e população |
| `tests/ui/` | `ObjectPath` não aceita `String`/`&str` solto; `UploadUrl`/`DownloadUrl` não convertem entre si nem vazam construtor; `StorageLimits`/`UrlPolicy`/`UrlPolicyParts`/`UploadOptions`/`PutOptions`/`ListOptions`/`Capabilities` não têm `Default`; `UrlPolicy` literal é E0451; `PutOptions` sem `precondition` é E0063; `upload_url(PutOptions)` é E0308; `Storage::new`/`StorageUrls::new` exigem todos os argumentos; `Error` é não exaustivo externamente |
| `tests` de contrato | invariantes de [`00-superficie.md`](00-superficie.md): quarentena, fencing por ETag, limite de stream sem objeto parcial, op trocada, capability sem admin, path travessia |

Regras de gate:

- Toda garantia que o desenho atribui ao compilador (newtype opaco, operação tipada, ausência de
  `Default`, construtor obrigatório, `Error` não exaustivo externamente) tem fixture
  `tests/ui/*.rs` com `// invariant:`/`// expected:` e `.stderr` revisado sob `rust-toolchain.toml`
  1.100.1; a lista e o comando `TRYBUILD=overwrite` local estão em
  [`08-contrato-e-provas.md`](08-contrato-e-provas.md).
  Garantia de entrada dinâmica (path inválido, stream grande) é runtime com erro estruturado; não
  se chama isso de erro de compilação.
- `tools/check_instrumentation.sh` é o gate estrutural; passa pelo teste de remoção (desligado,
  alguma função/op muda de estado) antes de entrar no `verify`. Não provar comportamento por
  regex: comportamento fica nos testes de captura.
- `--no-default-features` compila e testa o contrato sem `memory`/`disk`/`s3`/`links` nem
  `digest-*`/`encrypt-at-rest`; a instrumentação continua ativa via `commons-auy` default. As
  extensões opcionais ligam sob demanda e entram no escopo do gate por feature (sem skip
  silencioso). O crate não tem feature HTTP nem handler; `router-auy`/root são a borda.
  `cargo test --no-default-features` também roda.
- `cargo fmt`, `cargo clippy --all-targets --all-features --locked -- -D warnings`, `cargo clippy
  --all-targets --no-default-features --locked -- -D warnings`, `cargo test --all-features
  --locked`, `cargo test --no-default-features --locked`, `cargo doc`, `cargo deny`, `cargo
  machete`, `typos`, `cargo hack check --each-feature` (com 2+ features), `cargo public-api`/
  `docs/ref/api.txt`, `cargo semver-checks` contra baseline publicado e `size.file_length` (≤500
  linhas por arquivo editável) seguem o template do workspace e o `checklists/crate-ready.md`;
  `Cargo.lock` é commitado e `--locked` é sempre usado.
- Testes de telemetria usam `tracing` apenas em `dev-dependencies` (capture layer), nunca como
  dependência de biblioteca; `commons-auy` já resolve a expansão das macros.
- O que ainda não foi medido (cobertura de cada operação, overhead real, `cargo semver-checks`
  sem baseline) aparece como `not_measured`/`not_run`, nunca como verde implícito.

## 7. Estrutura, seams e próximo passo

Estrutura inicial prevista, sem criar pastas técnicas globais:

```text
storage-auy/
├── MODULE.md                 # campos obrigatórios, adoption: critical, contratos/invariantes
├── README.md, USAGE.md, CHANGELOG.md
├── SKILL.md, llms.txt, llms-full.txt
├── Cargo.toml, Cargo.lock, rust-toolchain.toml, rustfmt.toml, clippy.toml, deny.toml
├── src/
│   ├── lib.rs                # porta, docs, reexport
│   ├── contract.rs           # ObjectPath/ObjectInfo/ObjectState/Etag/MediaType/Capabilities/WritePrecondition/portas
│   ├── error.rs              # Error, codes, exit_code/retryable/reproduce/hint
│   ├── put.rs, get.rs, head.rs, delete.rs, list.rs, quarantine.rs, promote.rs
│   ├── urls.rs               # StorageUrls/UploadOptions/UploadPrecondition/UrlPolicy(Parts)/claims/UploadUrl/DownloadUrl
│   ├── links.rs              # codec AEAD concreto (feature `links`), chave/RNG no root
│   ├── disk.rs, s3.rs        # mundo, atrás de feature
│   ├── memory.rs             # backend fake/testkit (feature `memory`)
│   └── *.test.rs             # prova colocalizada por comportamento
├── tools/{verify.sh,check_file_length.sh,check_instrumentation.sh,gen_boundaries.py}
├── benches/overhead.rs, benches/profile_ops.rs
├── tests/                    # integração/observabilidade/redação/fronteira; ui/
└── docs/
    ├── README.md
    ├── design/               # plano e desenho (não é contrato)
    ├── adr/                  # README.md, TEMPLATE.md, NNNN-*.md
    ├── ref/                  # api.txt, boundary-contracts.jsonl, divergencias.md, matriz-aceitacao.md, glossario.md, referencias-*.md
    ├── usage/                # uso, receitas, integração
    ├── ops/                  # runbook.md, telemetria.md
    └── evidence/             # medições com instrumento, commit e população
```

- O `MODULE.md` nasce antes do código com todos os campos obrigatórios (`id`, `token`, `name`,
  `owner`, `summary`, `public`, `data`, `commands`, `read_first`, `invariants`), `adoption:
  critical`, `public.contracts` fechado e invariante `id`/`rule`/`test`/`oracle`/
  `counterexample`. Cada operação pública e invariante nomeada tem Contrato de Fronteira
  `boundary-contract/1` em `docs/ref/boundary-contracts.jsonl`, derivado de `MODULE.md` por
  `tools/gen_boundaries.py` e conferido por `--check`/`repo gen --check` (nunca editado à mão;
  cobre `schema`/`unit`/`id`/`claim`/`relations`, `oracle`/`oracle_ref`/`adoption`, forma,
  limites, `witness`/`counterexample`/`counterexample_kind`, `ceiling`/`adr`/`revalidate_at`).
  A lista `required_ops` de instrumentação fica em `tools/check_instrumentation.sh`. Nenhum
  arquivo passa de 500 linhas; separar por responsabilidade é preferível a criar pastas sem
  gatilho.
- Seams orçadas: `StorageBackend` (troca de backend; porta de persistência com ADR própria e
  `seam` explícito), `WallClock` (tempo de parede/TTL) e `TokenCodec` (terceira costura pública,
  ADR no mesmo diff). `Telemetry`/`telemetry_otel`/subscriber e `Scanner` não são seams do
  storage; não há costura `Random` no núcleo (o codec concreto lê RNG no mundo e a porta
  `TokenCodec` mantém o caso de uso determinístico).
- Em C3, o módulo também mantém `docs/ops/runbook.md` com plano adversarial, runbook operacional,
  rollback (artefato promovido, publicação e rotação de chave), proveniência de dependência e
  liberação assinada em toda entrega (C3/MAIA 16); waivers/`not_verified` exigem ADR humana
  com dono, validade e risco residual.
- Configuração e segredos ficam no root: backend aberto, chave AEAD, base HTTPS, limites,
  `WallClock`, subscriber/OTLP e policy de scanner. `Storage::new` não lê ambiente nem faz I/O.
- Decisões registradas em [`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md) continuam
  válidas: primitivo no storage, protocolo no adaptador; `agent` não é importado pelo núcleo.
- Extensões opcionais de digestão/otimização/at-rest/exportação (`design/05-...`) são módulos de
  mundo atrás de features `digest-*`/`encrypt-at-rest`, sem novas **portas/traits** públicas;
  `DigestWorker` é concreto e o root é dono de fila/HTTP/scanner/auditoria. Tipos públicos
  opcionais (`DigestConfig`, `DigestJob`, `DigestRecipe`, `DigestPlan`, `DigestOutcome`,
  `PresentationMetadata`, `DigestError`, `DigestWorker`, `EncryptedBackend`, etc.) devem constar
  em `public.contracts` com a feature correspondente e no snapshot `docs/ref/api.txt`, para que
  `surface.exports` feche; não se cria segunda família de tipos no núcleo. Nenhum derivado escapa
  da quarentena/`promote`; ferramenta externa ausente é `not_run`, não verde. Metadados de
  apresentação (`PresentationMetadata`) são dados puros; HTML/`srcset`/tabela/mídia são do
  consumidor. Protobuf/OTLP/MCP/A2A ficam no root/adaptador, nunca no contrato do storage.
- Features opcionais têm gate de segurança próprio: sandbox fail-closed, workspace/limpeza de
  crash, logs/processo sem segredo, `EncryptedBackend` na suíte de contrato do backend,
  `DigestOutcome` versionado e evidência de licença/hash da ferramenta. O gate do core continua
  valendo em `--no-default-features`.

**Próximo passo:** consolidar §5/§6 em `storage-auy/MODULE.md` (campos obrigatórios,
`public.contracts` fechado, invariantes e seams), §3.2 em `tools/check_instrumentation.sh`
(`required_ops`) e gerar `docs/ref/boundary-contracts.jsonl` derivado; só então criar o scaffold
mínimo
`ObjectPath`/`ObjectInfo`/`Error` + `StorageBackend`/`MemoryBackend` com o primeiro teste
`put` → `Quarantined` → `promote(etag)` → `Ready` e a captura de `auy_trace_result!`. A ordem
executável, com DoD e provas de compilação, está em
[`07-sequencia-e-dod.md`](07-sequencia-e-dod.md); nenhum
protocolo agêntico deve ser adicionado antes disso.
