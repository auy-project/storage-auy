# 0007 — Porta pública `StorageBackend` e orçamento de costuras

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
O núcleo precisa trocar memória/disco/S3 sem duplicar regra de quarentena e sem transformar
`Storage` em trait aberto; o MAIA limita costuras a três por módulo.

## Pedido
Uma única fachada de regras e backends mecânicos plugáveis.

## População afetada
Root/consumidores que implementam ou injetam backend; mantenedores do contrato.

## Oráculo
`derived`: `MODULE.md` (Costuras), testes de contrato do backend e revisão de API.

## Contraexemplo
`Storage` como trait implementado por backend duplica quarentena; adicionar quarta costura
pública sem ADR quebra o orçamento.

## Alternativa real
Trait `Storage` com implementações por backend dá mais liberdade, mas espalha invariantes e
dificulta auditoria; uma costura genérica de storage + factory aumenta superfície sem ganho.

## Escolha
`StorageBackend` (I/O), `WallClock` (tempo de parede) e `TokenCodec` (AEAD/fake) formam o
orçamento fechado de três costuras. `Storage` é struct concreta que aplica estado, precedência,
limites, digest e tradução de precondições. `Body`/streams são neutros de runtime; adaptadores
disco/S3/link ficam atrás de features; `MemoryBackend` é backend de teste/feature.

## Consequência
Novo backend só implementa I/O e declara `Capabilities`; regra nova entra em um verbo de
`Storage` com teste colocalizado. Gate: `./tools/verify.sh --strict`, UI e contrato.

## Não provado
Custo de manutenção de futuros backends remotos não é medido; não há porta `Scanner` no crate.

## Gatilho de reavaliação
Quarta costura real ou backend que não caiba em `StorageBackend` sem esconder regra.
