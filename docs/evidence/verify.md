# Evidência de verificação — `storage-auy 0.3.0` (etapas 0–7)

- **Comando:** `STORAGE_VERIFY_ALLOW_DIRTY=1 ./tools/verify.sh` (árvore local não commitada;
  em CI o gate roda sem `--allow-dirty`).
- **Resultado (duas execuções consecutivas):**
  `verify: true (42 gates, 37 pass, 0 fail, 5 not_run)`.
- **Pass (37):** `fmt.check`, `size.file_length`, `manifest.boundaries` (24 invariantes),
  `lint.clippy.all`, `lint.clippy.min`, `doc.build.all`, `doc.build.min`, `test.all` (unit, contrato, integrações e todas as fatias da etapa 5, incluindo
  `promote_outputs` e `digest_pdf_pages`, UI core), `test.min`, `test.ui.all`,
  `test.ui.min`, `test.ui_digest.all`, `obs.instrument.self_test`, `obs.instrument.coverage`,
  `obs.capture` (captura de spans, timing determinístico, custo zero sem subscriber, redação e
  fronteira de telemetria), `feature.memory`, `feature.links`, `feature.disk`, `feature.s3`,
  `feature.digest`, `feature.digest-image`, `feature.digest-audio`, `feature.digest-ai-transcribe`,
  `feature.digest-pdf`, `feature.digest-sheets`, `feature.digest-video`, `feature.digest-docs`,
  `feature.digest-zip`, `feature.digest-code`, `feature.digest-password-export`,
  `feature.encrypt-at-rest`, `feature.isolation`, `deps.policy`, `deps.unused`, `doc.typos`,
  `pkg.list`, `pkg.dry_run`.
- **Not_run explícitos (5):** `evidence.s3_rustfs` (sem serviço RustFS), `api.public`
  (`cargo-public-api` ausente; resumo manual em `docs/ref/api.txt`), `api.semver`
  (`cargo-semver-checks` sem baseline), `maia.verify` (CLI `repo`/`auy` ausente),
  `evidence.stage5.external` (validador PDF/UA real `verapdf`, provedor de transcrição real e
  revisão manual de navegador/AT não executados neste ambiente).
- **Publicação:** `pkg.dry_run` usa `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow` apenas para
  validar o pacote local, pois `html-auy 0.4.0` é recente e a política
  `.cargo/config.toml` (`min-publish-age = "7 days"`) vale para o release no registry; o
  pacote empacotou 92 arquivos (791.2 KiB, 183.9 KiB comprimido) e compilou em
  `target/package`; avisos de targets de teste/benchmark fora do pacote são esperados pelo
  `include` e não impedem o dry-run.
- **UI:** `tests/ui.rs` all-features/min verdes e `tests/ui_digest.rs` all-features verde
  (pass + compile-fail: defaults ausentes, aridade do worker, senha sem `Debug`/`From<&str>`);
  snapshots `.stderr` preservados sob toolchain `1.100.1`.
- **Instrumentação:** `bash tools/check_instrumentation.sh --self-test` e projeto verdes,
  cobrindo 189 operações registradas em `required_ops` (núcleo, `memory`/`links`, `disk`, `s3`,
  `digest` e receitas, `encrypt-at-rest`, `password-export`), com variantes `traced_*` para corpos
  com `?`/`return` (ADR 0020). O benchmark manual de overhead está em
  [`overhead.md`](overhead.md) (não roda no `verify.sh` por exigir perfil otimizado).
- **Contratos:** `python3 tools/gen_boundaries.py --check` verde (24 invariantes, schema
  `boundary-contract/1`).
- **Evidência por fatia:** `docs/evidence/{image,audio,pdf,sheets,docs,video,zip,code,encrypt-at-rest,password-export}.md`;
  testes reais com ferramenta externa são `#[ignore]` e foram executados quando registrado em
  cada arquivo; o restante permanece `not_run` explícito.
