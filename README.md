# storage-auy

Módulo de armazenamento de arquivos do ecossistema AUY: superfície orientada a URL assinada,
compatível com disco local e S3/RustFS, com quarentena obrigatória, promoção observada por ETag
e URL ofuscada. Construído sob o manifesto MAIA e os padrões de `project-guidelines/`.

**Estado:** desenho (rascunho). `MODULE.md` e o código nascem na etapa 0 do plano de
implementação; este README não substitui o contrato.

## Começar por

- [`docs/README.md`](docs/README.md) — mapa da documentação, autoridade e ordem de leitura.
- [`docs/design/00-superficie.md`](docs/design/00-superficie.md) — superfície, estados, erros,
  URL assinada, quarentena e invariantes.
- [`docs/design/README.md`](docs/design/README.md) — sequência executável, gates e DoD.

## Verificação

Sem crate implementado ainda; o comando único de verificação será declarado no `MODULE.md` na
etapa 0 (`cargo run -p auy -- verify module=storage --strict` quando o CLI MAIA existir).
