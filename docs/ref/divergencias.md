# Divergências e limites conhecidos — storage-auy

| Área | Plano/desenho | Estado observado | Decisão |
|---|---|---|---|
| Etapa 5 (`digest-*`, `encrypt-at-rest`, `digest-password-export`) | `docs/design/12` | implementada atrás de features (testes e evidências por fatia) | ADRs 0004–0019; `default = []` |
| S3 `conditional_write`/promoção/digest forte | `docs/design/11` | `false`/`false` na v1 | ADR 0003; exige prova em RustFS real |
| S3 serviço real | teste de integração | teste `ignored`, evidência `not_run` | rodar em ambiente com RustFS antes de publicar |
| Benchmarks/overhead/captura de spans | etapa 7 | captura/timing/custo/redação/fronteira em `obs.capture`; overhead/perfil em `docs/evidence/overhead.md` (metas ligadas >3% registradas) | ADR 0020; benchmark não roda no `verify.sh` |
| `cargo-public-api`/`semver-checks`/`cargo-hack` | gates finais | ferramentas ausentes localmente | `not_run`; features verificadas por loop explícito |
