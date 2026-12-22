# 0018 — Promoção idempotente de derivados (`DigestWorker::promote_outputs`)

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho

O worker devolve `DigestOutcome.outputs` em `Quarantined` na primeira execução, mas em replay
idempotente os derivados já estão `Ready`. Todo consumidor repetia
`if state == Ready { head } else { promote }` e ainda precisava reconferir ETag/tamanho/digest,
concentrando uma regra de estado do worker no composition root. A demo adaptou essa lógica
manualmente (`ready_output`).

## Pedido

Oferecer um único método do worker que, dado o outcome já decidido pelo scan, promova os derivados
`Quarantined` com o ETag observado, reconfira `Ready` com `head` e devolva os `ObjectInfo` na ordem
do outcome; divergência propaga conflito sem apagar derivados já promovidos.

## População afetada

Root/adaptador que executa digestão, resolve o scan e publica derivados; backends com
`promote` observado por ETag. O worker não ganha fila, lease nem transação global.

## Oráculo

`derived`: `tests/digest.rs::promote_outputs_is_idempotent_and_rejects_tampered_outcome` cobre
outcome em quarentena, retry repetido, outcome já `Ready`, e ETag adulterado devolvendo
`DigestError::OutputConflict` (`digest.output_conflict`). A instrumentação
`storage.digest.promote_outputs` é exigida por `tools/check_instrumentation.sh`.

## Contraexemplo

Chamar `promote` incondicionalmente em outcome `Ready` deve falhar em backend que não trata replay;
reconfiar só o ETag sem tamanho/digest deve aceitar derivado trocado; falhar no segundo output não
pode deletar o primeiro já promovido.

## Alternativa real

Colocar a regra no composition root como na demo. Funciona, mas duplica estado/idempotência em
cada consumidor e esquece a verificação de tamanho/digest. Mudar `Storage::promote` para aceitar
qualquer estado e pular verificação foi rejeitada: o `Storage` não conhece o outcome nem a
semântica de `digest.output_conflict`.

## Escolha

Adicionar `DigestWorker::promote_outputs(&self, &DigestOutcome) -> Result<Vec<ObjectInfo>,
DigestError>`: para cada output, `Quarantined` chama `Storage::promote(&path, &etag)`, `Ready` chama
`Storage::head(&path)`; o resultado deve estar `Ready` e casar `etag`, `size` e `digest` do outcome,
senão `OutputConflict`. A promoção é sequencial e cada chamada de backend já é idempotente no
contrato de `promote`.

## Consequência

O consumidor substitui o `if Ready/head` manual por uma chamada; o replay idempotente continua sem
escrita. O método respeita a fronteira de três costuras (é método do worker concreto, não nova
porta) e não cria fila/transação. Um erro no meio deixa os anteriores promovidos (retry idempotente
os reconhece).

## Não provado

Atomicidade de todas as saídas de um job em conjunto; lock/lease de orquestração; recuperação de
processo durante a chamada.

## Gatilho de reavaliação

Necessidade de promoção transacional/multioutput ou de um ledger de scan que decida por variante
em vez do outcome inteiro.
