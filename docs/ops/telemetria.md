# Telemetria — storage-auy

- Emissão por `commons_auy::auy_trace!`/`auy_trace_result!`, módulo `"storage"`; alvo derivado
  `auy-storage` (público) e `auy-storage.internal` (interno).
- Allowlist fechada do commons: `phase`, `op`, `outcome`, `error.type`, `elapsed_ns`, `variant`
  (quando declarado). O storage não inventa `storage.path`, `storage.token`, `storage.bytes`,
  `lang` ou `status`.
- `skip_all` é implícito: argumentos, path, metadata, token, endpoint e credencial nunca entram no
  span. `elapsed_ns` vem de `commons_auy::telemetry::Clock`; o crate não instala subscriber, não lê
  `RUST_LOG`/`OTEL_*`, não abre socket e não depende de `telemetry_otel`/`tracing-subscriber`.
- Ops cobertas pelo gate estrutural em `tools/check_instrumentation.sh` (core + `disk` + `s3` +
  `digest` + `encrypt-at-rest`), com self-test bad/good: `storage.digest.plan|public`,
  `storage.digest.execute|public`, `storage.digest.sweep|public`, `storage.digest.recipe|internal`,
  `storage.encrypt_at_rest.new|public`, `storage.encrypt_at_rest.put|get|head|delete|list|promote|internal`
  e `storage.encrypt_at_rest.reencrypt|public`. Backend `memory`/`links` usam as ops de domínio
  (`storage.put`, `storage.crypto.*`, etc.). Receitas/adaptadores não adicionam op por variante
  para não expandir a allowlist; o outcome/diagnóstico técnico fica em `DigestOutcome`/
  `DigestWarning` e na evidência do root.
- Spans de digestão nunca carregam prompt, transcript, nome original, path de ferramenta, argv
  completo, senha, chave ou conteúdo de arquivo. O root registra fila/lease/proveniência fora do
  storage.
- DEBUG desligado: a macro do commons não deve ler relógio nem alocar; o teste de captura/clock
  do root/CI valida. Evidência local desta etapa: `check_instrumentation` verde; captura de spans
  reais e benchmark de overhead ficam para a etapa 7 (`not_run` neste marco).
- Retenção/amostragem/exportação: responsabilidade do composition root.
