# storage-auy — mapa da documentação

> **Estado:** índice; não é contrato. A autoridade do módulo é `MODULE.md`; em conflito,
> `MODULE.md` vence este índice e os documentos derivados. Versão `0.3.0`; etapas 0–7
> implementadas localmente (publicação pendente de autorização); C3/L2/E1, extensões opcionais
> em features desligadas por padrão.

## Ordem de leitura

1. [`../MODULE.md`](../MODULE.md) — manifesto único (id, token, owner, público, comandos, seams,
   invariantes), com `adoption: critical`.
2. [`design/00-superficie.md`](design/00-superficie.md) — superfície, tipos, estados, erros e
   decisões de quarentena/URL.
3. [`design/01-web.md`](design/01-web.md) — contrato HTTP, streaming, range/condicional, cache,
   segurança e ajustes à superfície.
4. [`design/02-router-0.3.0.md`](design/02-router-0.3.0.md) — como o `router-auy 0.3.0` serve o
   conteúdo de usuário sem duplicar política de storage.
5. [`design/03-agentes-e-protocolos.md`](design/03-agentes-e-protocolos.md) — projeção segura para
   MCP/WebMCP/AG-UI/A2A e confirmação humana.
6. [`design/04-padroes-e-commons.md`](design/04-padroes-e-commons.md) — instrumentação, `commons-auy`,
   redação, erros, provas, seams e estrutura.
7. [`design/05-digestao-e-otimizacao-de-assets.md`](design/05-digestao-e-otimizacao-de-assets.md) —
   extensões opcionais de digestão/otimização, transcrição, encriptação em repouso e exportação
   com senha, sem entrar no contrato do núcleo; inclui metadados puros de apresentação/HTML,
   acessibilidade, sandbox fail-closed, publicação atômica/CAS, criptografia e fronteira protobuf.
8. [`design/README.md`](design/README.md) — sequência executável, DoD, provas de
   compilação e gates.

## Referências

- [`ref/referencias-inventario.md`](ref/referencias-inventario.md) — inventário das
  bibliotecas/sistemas de referência analisados.
- [`ref/referencias-corpus.md`](ref/referencias-corpus.md) — corpus de citações e
  amostras; evidência, não contrato.

## Planos de implementação

| Etapa | Documento | Entrega |
|---|---|---|
| 0 | [`design/07-sequencia-e-dod.md`](design/07-sequencia-e-dod.md) | Ordem, gates, DoD, explicitismo e baseline Rust 1.100 |
| 1 | [`design/08-contrato-e-provas.md`](design/08-contrato-e-provas.md) | Tipos, erros, limites, `UrlPolicy` privada via `UrlPolicyParts`, `WritePrecondition` e provas de compilação (UI) |
| 2 | [`design/09-portas-e-casos-de-uso.md`](design/09-portas-e-casos-de-uso.md) | `StorageBackend`, `MemoryBackend`, `Storage` e invariantes de estado |
| 3 | [`design/10-urls-e-seguranca.md`](design/10-urls-e-seguranca.md) | `StorageUrls`, `UploadOptions`/`UploadPrecondition`, `UploadUrl`/`DownloadUrl`, `TokenCodec`, AEAD e rotação |
| 4 | [`design/11-backends-disco-s3.md`](design/11-backends-disco-s3.md) | `DiskBackend`, `S3Backend`/RustFS, atomicidade e capacidades |
| 5 | [`design/12-digestao-e-otimizacao.md`](design/12-digestao-e-otimizacao.md) | Features opcionais: imagem/áudio/PDF/planilha/vídeo/docs/zip/código, transcrição, at-rest e exportação com senha; metadados/HTML acessível, sandbox, CAS, PRF/índice e licenças |
| 6 | [`design/13-integracao-web-e-agentes.md`](design/13-integracao-web-e-agentes.md) | Contrato de integração no root/router e projeção agêntica |
| 7 | [`design/14-instrumentacao-evidencia-e-publicacao.md`](design/14-instrumentacao-evidencia-e-publicacao.md) | Instrumentação, benchmarks, documentação, gates e publicação |

## Autoridade e precedência

`MAIA-manifest/manifesto/` > `MODULE.md` > `docs/adr/` > `docs/design/` > `docs/usage/`,
`docs/ops/`, `docs/evidence/`, `docs/ref/` (API/matriz derivados e leitura de terceiros não
normativa) > este índice.
Mudança de contrato público, nova porta, novo gate ou mudança de MSRV entra com ADR no mesmo
diff; plano de implementação não substitui contrato nem autoriza publicação. `MODULE.md` existe desde a
etapa 0; `design/` permanece plano histórico e as decisões vigentes estão em `adr/`.

## Estado e evidência

- [`adr/README.md`](adr/README.md) — ADRs 0000–0020 (núcleo, at-rest/exportação, receitas de
  digestão, contagem PDF fail-closed, promoção idempotente, metadados de apresentação e
  rastreamento/cobertura de instrumentação).
- [`ops/runbook.md`](ops/runbook.md) e [`ops/telemetria.md`](ops/telemetria.md) — operação/telemetria.
- [`evidence/README.md`](evidence/README.md) — gates medidos e `not_run` explícitos.
- [`usage/README.md`](usage/README.md) — uso das features atuais, incluindo a etapa 5.
- [`ref/api.txt`](ref/api.txt) — resumo manual da superfície pública por feature (`api.public` automatizado é `not_run`; `cargo-public-api` ausente).
- [`ref/boundary-contracts.jsonl`](ref/boundary-contracts.jsonl) — derivado de `MODULE.md`
  (`python3 tools/gen_boundaries.py --check`).
- [`ref/divergencias.md`](ref/divergencias.md) e [`ref/matriz-aceitacao.md`](ref/matriz-aceitacao.md).
