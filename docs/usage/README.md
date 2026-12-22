# Uso — storage-auy

- [`USAGE.md`](../../USAGE.md) — composição de limites, backends, ciclo de vida, URLs assinadas,
  digestão/otimização, `encrypt-at-rest`, exportação com senha, features, erros e limitações.
- [`docs/design/`](../design/README.md) — desenho histórico e plano (não é contrato).
- [`docs/adr/`](../adr/README.md) — decisões registradas (ADRs 0000–0018).
- [`docs/ops/`](../ops/runbook.md) — operação, rollback, sandbox e telemetria.
- [`docs/evidence/`](../evidence/README.md) — evidência por fatia e `not_run` explícitos.

As features da etapa 5 são opcionais e não alteram o contrato do núcleo. Recomendações de uso:

- Habilite só o grupo necessário (`digest` + receita; `encrypt-at-rest` é independente).
- Construa `DigestConfig`/receitas explicitamente; não há defaults silenciosos.
- Configure ferramentas externas com `ToolConfig` (path, SHA-256, versão) e `SandboxConfig`
  (`/usr/bin/bwrap` com hash). Ferramenta ausente/divergente falha fechada.
- Trate todo derivado como objeto em quarentena: o root faz scan e chama
  `DigestWorker::promote_outputs(&outcome)`, que promove/reconfere de forma idempotente; depois
  decide a página.
- `PdfRecipe::max_pages` falha fechado quando a saída não tem contagem observável (ADR 0017).
- Senha de exportação ZIP é opaca, nunca logada e não equivale a `encrypt-at-rest`.
