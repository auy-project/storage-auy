# 0020 — Trace com saída garantida em erro e cobertura total de operações

- **Status:** aceita
- **Data:** 2026-12-22
- **Contexto:** o macro `commons_auy::auy_trace_result!` expande o corpo diretamente; um `?` ou
  `return` antecipado dentro do bloco retorna da função externa antes do evento `exit`, deixando
  o span sem `outcome`/`elapsed_ns`. Auditoria desta árvore encontrou 73 corpos com esse padrão
  (núcleo, backends `disk`/`memory`/`s3`, URLs, digestão e `encrypt-at-rest`) e 135 operações
  instrumentadas fora de `required_ops`. A frente de ergonomia/performance pediu rastreamento fino
  por função com prova de custo, redação e fronteira.

## Decisão

1. Introduzir macros internas em `src/trace_macros.rs`:
   - `traced_sync!`: chama `commons_auy::auy_trace_result!` com o corpo em closure imediatamente
     invocada `(|| $body)()`, para funções síncronas com `?`/`return` antecipado;
   - `traced_async!`: com `async { $body }.await`, para funções assíncronas com o mesmo padrão;
   - `traced_value_sync!`: variante para `auy_trace!` não-`Result` (`list`/`quarantine`).
   O corpo continua sendo a expressão final da função; o retorno antecipado retorna da
   closure/bloco e o macro do commons observa `Result`/valor e emite `enter`/`exit` (com
   `outcome=err` e `error_type` no erro).
2. Aplicar as variantes apenas aos corpos com saída antecipada; corpos lineares continuam usando
   os macros do commons diretamente.
3. Expandir `required_ops` de `tools/check_instrumentation.sh` para as **189 operações**
   instrumentadas na árvore (núcleo, `memory`/`links`, `disk`, `s3`, `digest*`,
   `encrypt-at-rest`, `password-export`), aceitando `auy_trace`/`auy_trace_result` e `traced_*`
   no casamento; o `--self-test` alterna os três macros no fixture bom.
4. Adicionar provas próprias: `tests/observability.rs`, `tests/telemetry_timing.rs`,
   `tests/telemetry_zero_cost.rs`, `tests/telemetry_redaction.rs`,
   `tests/telemetry_boundary.rs`; benchmarks `benches/overhead.rs` e
   `benches/profile_ops.rs` com evidência em `docs/evidence/overhead.md`.
5. O gate `verify.sh` passa a reportar `obs.capture` como gate real (testes de captura, tempo,
   custo zero, redação e fronteira), removendo o `not_run` correspondente; os benchmarks seguem
   manuais/agendados por exigirem perfil otimizado.
6. Correções de base encontradas no mesmo marco: `execute_inner` de export/ZIP recebe o
   `allow(clippy::unused_async)` no helper correto; `s3_stream` permite os macros gerados por
   `tokio::select!` no módulo; `digest_media` compartilha o hash de áudio/vídeo.

## Consequências

- Toda saída antecipada em operação instrumentada agora emite `exit`; os testes de captura
  cobrem sucesso e erro.
- Com `DEBUG` desligado, o relógio não é consultado (provado por flag observável); o wrapper
  síncrono foi inlinado nas medições (10–25 ns/op nas validações puras). O wrapper assíncrono
  adiciona um bloco `async` mesmo no caminho desligado; seu custo isolado não foi medido.
- Com captura `DEBUG` ligada, o custo real (~2,8–6,1 µs por operação pura, ~25,7 µs para
  `storage.put` em memória) excede as metas provisórias ≤3%; a decisão é manter `DEBUG` como
  diagnóstico seletivo do root, registrar o número real e avaliar otimização no commons/root com
  ADR próprio.
- A cobertura estrutural fica completa em `required_ops`; nova operação instrumentada exige
  registro no mesmo diff, sob pena de `obs.instrument.coverage` falhar.

## Evidência

- `src/trace_macros.rs`; `src/lib.rs` declara `#[macro_use] mod trace_macros;`.
- `tools/check_instrumentation.sh --self-test` e `tools/check_instrumentation.sh` verdes.
- `tests/observability.rs` (`error_outcome_is_recorded_without_echoing_rejected_value`),
  `tests/telemetry_timing.rs` (`elapsed_ns_is_measured_with_injected_clock_across_nested_spans`),
  `tests/telemetry_zero_cost.rs` (`disabled_instrumentation_does_not_query_clock`),
  `tests/telemetry_redaction.rs`, `tests/telemetry_boundary.rs`.
- `docs/evidence/overhead.md` com comandos, tabelas e limitações.
- `./tools/verify.sh` (duas execuções) registrado em `docs/evidence/verify.md`.

## Não provado / gatilho de reavaliação

- Custo percentual exato do caminho desligado contra um build sem macros não foi medido (não há
  segundo binário); medir se a meta ≤1% virar requisito contratual.
- Custo relativo de `DEBUG` em disco/S3 real não foi medido (sem serviço RustFS neste ambiente);
  reavaliar com perfil de backend real e, se necessário, otimizar emissão no `commons-auy` ou
  filtrar por alvo no root.
- O bloco `async` dos wrappers em caminho desligado deve ser comparado em perfil próprio se
  operações assíncronas puras entrarem em rota crítica.
