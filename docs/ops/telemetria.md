# Telemetria — storage-auy

## Emissão e alvos

- Operações usam `commons_auy::auy_trace!`/`auy_trace_result!` (ou `traced_sync!`,
  `traced_async!`, `traced_value_sync!`), sempre com módulo `"storage"`; alvos derivados
  `auy-storage` (público) e `auy-storage.internal` (interno).
- `traced_sync!`/`traced_async!`/`traced_value_sync!` (módulo privado `trace_macros`, ADR 0020)
  isolam o corpo em closure/bloco assíncrono para que `?` e `return` antecipados emitam o evento
  `exit` com `outcome=err`. O macro do commons expande o corpo diretamente; sem o isolamento,
  `?`/`return` retorna da função externa e pula o `exit`.
- Allowlist fechada do commons: `phase`, `op`, `outcome`, `error_type`, `elapsed_ns`, `variant`.
  O storage não inventa `storage.path`, `storage.token`, `storage.bytes`, `lang` ou `status`.
- `skip_all` é implícito: argumentos, path, metadata, token, endpoint e credencial nunca entram no
  span. `elapsed_ns` vem de `commons_auy::telemetry::Clock`; o crate não instala subscriber, não lê
  `RUST_LOG`/`OTEL_*`, não abre socket e não depende de `telemetry_otel`/`tracing-subscriber`.
- Spans de digestão nunca carregam prompt, transcript, nome original, path de ferramenta, argv
  completo, senha, chave ou conteúdo de arquivo. O root registra fila/lease/proveniência fora do
  storage.

## Cobertura estrutural

- `tools/check_instrumentation.sh` registra **189 operações** (`required_ops`) de núcleo,
  `memory`/`links`, `disk`, `s3`, `digest` (worker, workspace, runner e fases de receitas),
  `encrypt-at-rest` e `password-export`, com alvo público/interno. O script aceita os macros do
  commons e as variantes `traced_*`; `--self-test` cobre fixture boa (alternando os três macros) e
  ruim (op ausente).
- A lista é a fonte única de cobertura; nova operação nomeada entra no código e em
  `required_ops` no mesmo diff (ver `MODULE.md`, Como mudar).

## Provas de comportamento

- `tests/observability.rs`: captura local vê alvos público/interno, par `enter|exit`, `outcome`
  em sucesso e erro, `variant=none` e somente campos da allowlist (incluindo `error_type`).
- `tests/telemetry_timing.rs`: `elapsed_ns` é diferença exata do `Clock` injetado via `set_clock`
  em spans aninhados (público e interno).
- `tests/telemetry_zero_cost.rs`: sem subscriber, o `Clock` instalado não é consultado (flag
  observável), mesmo em operação válida e inválida.
- `tests/telemetry_redaction.rs`: spans de `StorageUrls::upload_url` não contêm path, metadata
  sensível nem token; `Debug` de `UploadUrl` não contém o token.
- `tests/telemetry_boundary.rs`: fonte e `Cargo.toml` não referenciam
  `tracing_subscriber`/`opentelemetry`/`telemetry_otel`/`set_global_default`/`otlp`; toda chamada
  de trace usa módulo `"storage"`.

Comandos:

```sh
cargo test --locked --all-features --test observability --test telemetry_timing \
  --test telemetry_zero_cost --test telemetry_redaction --test telemetry_boundary
cargo test --locked --no-default-features --test observability --test telemetry_timing \
  --test telemetry_zero_cost --test telemetry_redaction --test telemetry_boundary
```

## Overhead e perfil

- `benches/overhead.rs` mede `ObjectPath::parse`, `MediaType::try_new`, `Etag::try_new` e, com
  `--features memory`, `Storage::put`/`head` em `MemoryBackend`, em processos separados para
  `DEBUG` desligado (`off`) e ligado (`on`, subscriber de captura local sem subscriber global).
- `benches/profile_ops.rs` agrega `elapsed_ns` por op em operações de domínio e no ciclo
  `put`/`head`/`get`/`promote`/`delete` em memória.
- Resultado e metodologia: [`docs/evidence/overhead.md`](../evidence/overhead.md). Medição real:
  caminho desligado não consulta o relógio; com captura ativa, cada operação minúscula custa
  ~2,8–6,1 µs adicionais e `storage.put` em memória ~25,7 µs contra ~0,5 µs desligado. As metas
  provisórias de ≤1%/≤3% não são atingidas com `DEBUG` ativo em operações puras; `DEBUG` é
  ferramenta de diagnóstico do root, não default de produção. Spans aninhados incluem o tempo dos
  filhos no `elapsed_ns` do pai; o perfil usa os menores spans para isolar custo.
- O benchmark não roda no `verify.sh` (compilação em perfil otimizado); a evidência local fica em
  `docs/evidence/overhead.md` e o CI agendado pode repeti-la.

## Retenção e exportação

Retenção, amostragem, correlação e exportação (incluindo OTLP) são responsabilidade do
composition root. O storage só emite spans/eventos DEBUG via `commons-auy`.
