# Divergências e limites conhecidos — storage-auy

| Área | Plano/desenho | Estado observado | Decisão |
|---|---|---|---|
| Etapa 5 (`digest-*`, `encrypt-at-rest`, `digest-password-export`) | `docs/design/12` | não implementada | fora deste marco; features não declaradas no `Cargo.toml` |
| S3 `conditional_write`/promoção/digest forte | `docs/design/11` | `false`/`false` na v1 | ADR 0003; exige prova em RustFS real |
| S3 serviço real | teste de integração | teste `ignored`, evidência `not_run` | rodar em ambiente com RustFS antes de publicar |
| Benchmarks/overhead/captura de spans | etapa 7 | `not_run` | sem número inventado; gate estrutural cobre ops |
| `cargo-public-api`/`semver-checks`/`cargo-hack` | gates finais | ferramentas ausentes localmente | `not_run`; features verificadas por loop explícito |
