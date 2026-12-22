# 0017 — Contagem de páginas PDF tolerante e falha fechada em `max_pages`

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

A demonstração de upload enviou PDFs gerados por Ghostscript e o metadado `page_count` voltou
`null`: `digest_pdf::count_page_objects` procurava apenas a sequência literal `/Type /Page` e
tratava `0` como contagem válida, desligando `page_count > max_pages`. `digest_docs/tools.rs`
tinha um scanner melhor, mas separado, e ainda não distinguia ausência de observação.

## Pedido

Compartilhar um único scanner de objetos `/Type /Page`, tolerante a espaços/ausência após `/Type`
e imune a `/Type /Pages` ou `/Type /PageX`, devolver `None` quando nenhum objeto observável existir
(nunca inventar zero) e fazer `max_pages` falhar fechado tanto na entrada quanto na saída.

## População afetada

Consumidores de `digest-pdf` e `digest-docs` que leem `DocumentSet.page_count` ou dependem de
`PdfRecipe::max_pages`; uploads com PDFs comprimidos/object streams recebem `Unverified`/limitação
honesta em vez de uma garantia falsa.

## Oráculo

`derived`: `tests/digest_pdf_pages.rs` cobre tolerância de espaçamento, exclusão de `/Pages` e
lookalikes, entrada não observável com contagem da saída e limitação registrada, saída não
observável devolvendo `LimitExceeded` e saída acima de `max_pages` recusada. `digest_docs` usa o
mesmo `pdf_page_count`.

## Contraexemplo

Restaurar a busca literal `/Type /Page`: `/Type/Page` ou `/Type\r\n/Page` deixam de contar; voltar
a aceitar `0` como contagem válida: saída comprimida passa por `max_pages` sem observação; remover
o limite na saída: `FAKE_GS_FIVE_PAGES` com `max_pages=4` é aceito.

## Alternativa real

Interpretar xref/object streams com um parser PDF completo. Cobre mais formatos, mas adiciona uma
dependência grande e superfície de ataque ao worker; fica fora do contrato v1. Fallback para `0`
quando não observado foi rejeitado por transformar ausência de prova em aprovação.

## Escolha

Extrair `digest_pdf_pages::pdf_page_count(&[u8]) -> Option<u32>` como helper privado compartilhado,
com varredura tolerante a whitespace e limite de token. `digest_pdf::execute` checa a entrada
quando observável, exige contagem observável na saída antes de `max_pages` (falha fechada) e
`presentation_metadata` usa a contagem da saída. Entrada não observável gera limitação explícita
no relatório.

## Consequência

`page_count` deixa de ser `None` para PDFs com objetos de página observáveis e passa a ser
acompanhado da contagem real na saída; `max_pages` vira garantia conservadora mesmo quando a
entrada comprimida não permite contagem. PDFs sem objetos observáveis na saída falham com
`LimitExceeded` em vez de publicar sem teto.

## Não provado

PDFs com object streams comprimidos continuam sem contagem na entrada; a validação visual/estrutura
PDF-UA continua dependendo de ferramenta externa e não é inferida por este scanner.

## Gatilho de reavaliação

Necessidade de contar PDFs somente com object streams ou de aplicar `max_pages` por parser
estrutural; mudança de formato de saída do Ghostscript.
