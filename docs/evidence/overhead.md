# Evidência — overhead de telemetria e perfil por operação

- **Data:** 2026-12-22 (árvore local; sem commit/publicação nesta medição).
- **Ambiente:** Linux `7.3.9-300.fc45.x86_64` (x86_64), `rustc 1.100.1`, perfil Cargo `bench`
  (otimizado, `[profile.release]` não é herdado por `bench`; flags padrão do perfil benchmark).
- **Escopo:** `storage-auy 0.3.0`, sem subscriber global; captura local em processo filho isolado
  para evitar cache de callsite entre os modos `off` e `on`.

## 1. Overhead de instrumentação

Comando (núcleo, sem features):

```sh
cargo bench --no-default-features --bench overhead --locked
```

| Operação | `DEBUG` desligado | `DEBUG` ligado (captura local) | razão |
|---|---:|---:|---:|
| `object_path.parse` | 23 ns/op | 6 139 ns/op | 26 691% |
| `media_type.try_new` | 19 ns/op | 3 686 ns/op | 19 400% |
| `etag.try_new` | 10 ns/op | 3 441 ns/op | 34 410% |

Comando (backend em memória, 2 000 iterações de `put`/`head`):

```sh
cargo bench --features memory --bench overhead --locked
```

| Operação | `DEBUG` desligado | `DEBUG` ligado (captura local) | razão |
|---|---:|---:|---:|
| `etag.try_new` | 10 ns/op | 2 758 ns/op | 27 580% |
| `media_type.try_new` | 25 ns/op | 2 800 ns/op | 11 200% |
| `object_path.parse` | 25 ns/op | 5 725 ns/op | 22 900% |
| `storage.head` (memória) | 115 ns/op | 11 102 ns/op | 9 653% |
| `storage.put` (memória) | 496 ns/op | 25 736 ns/op | 5 188% |

**Leitura honesta das metas provisórias (≤1% desligado, ≤3% ligado):**

- Desligado: o teste `telemetry_zero_cost` prova que o `Clock` não é consultado e nenhum evento é
  emitido; o custo absoluto observado é 10–25 ns/op em validações puras e 115–496 ns/op no
  backend em memória. A razão percentual contra um build sem instrumentação não foi medida (não
  há segundo binário sem macros); o que foi provado é o custo zero de relógio/evento.
- Ligado: a meta de ≤3% **não** é atingida em operações minúsculas com subscriber `DEBUG` ativo;
  cada span/evento custa ~1,4 µs neste ambiente (2,8–6,1 µs por operação de 1–2 spans; até
  ~25,7 µs em `storage.put` em memória, que aninha `stage`, limites e backend). Em operações de
  disco/S3 o custo relativo tende a ser menor, mas não foi medido neste ambiente.
- Decisão (ADR 0020): manter `DEBUG` desligado por padrão e sem subscriber na biblioteca; root
  habilita captura seletivamente para diagnóstico. Próxima melhoria candidata, com ADR próprio:
  reduzir o custo por evento no `commons-auy` ou filtrar por alvo no root; não foi alterado o
  contrato editorial de spans nesta frente.

## 2. Perfil por operação (`profile_ops`)

Comando:

```sh
cargo bench --features memory --bench profile_ops --locked
```

População: 100 000 iterações por operação pura; 200 ciclos do fluxo `put`/`head`/`get`/`promote`/
`delete` em `MemoryBackend`, com subscriber de agregação local. `avg_ns` é a média do `elapsed_ns`
publicado no evento `exit`; spans pais incluem o tempo dos filhos.

| Operação | contagem | total (ns) | média (ns) |
|---|---:|---:|---:|
| `storage.object_path.parse` | 100 000 | 522 895 419 | 5 228 |
| `storage.media_type.try_new` | 100 000 | 176 540 285 | 1 765 |
| `storage.object_path.validate` | 100 000 | 175 296 485 | 1 752 |
| `storage.etag.try_new` | 100 200 | 167 710 140 | 1 673 |
| `storage.put` | 200 | 5 463 631 | 27 318 |
| `storage.service.locate` | 600 | 5 374 456 | 8 957 |
| `storage.get` | 200 | 3 497 494 | 17 487 |
| `storage.delete` | 200 | 3 474 943 | 17 374 |
| `storage.promote` | 200 | 2 937 635 | 14 688 |
| `storage.put.stage` | 200 | 2 924 568 | 14 622 |
| `storage.memory.put` | 200 | 2 288 680 | 11 443 |
| `storage.head` | 200 | 2 234 328 | 11 171 |
| `storage.promote.fence` | 200 | 1 666 490 | 8 332 |
| `storage.limits.validate_path` | 1 000 | 1 523 359 | 1 523 |
| `storage.memory.head` | 800 | 1 254 084 | 1 567 |
| `storage.memory.promote` | 200 | 1 037 239 | 5 186 |
| `storage.get.stream` | 200 | 958 931 | 4 794 |
| `storage.memory.promote_locked` | 200 | 342 176 | 1 710 |
| `storage.memory.precondition` | 200 | 318 275 | 1 591 |
| `storage.memory.delete` | 200 | 317 855 | 1 589 |
| `storage.limits.validate_metadata` | 200 | 316 100 | 1 580 |
| `storage.memory.get` | 200 | 314 219 | 1 571 |
| `storage.put.stream_limit` | 200 | 310 880 | 1 554 |
| `storage.memory.read_body` | 200 | 310 179 | 1 550 |

## 3. Pontos para melhoria futura

- O custo por span/evento com captura ativa domina operações puras e aparece multiplicado em
  `storage.put` por aninhamento de ~7–10 spans; medir/otimizar emissão no `commons-auy` (ou
  filtro por alvo no root) antes de habilitar `DEBUG` em produção.
- `elapsed_ns` de spans pais inclui filhos; para atribuição exclusiva, usar os spans-folha ou
  calcular tempo exclusivo no consumidor.
- `storage.head` em memória consulta `locate` e backend por precedência (600 `locate` para 200
  `head`; `memory.head` 800 eventos), padrão exigido pelo contrato quarentena>ready; custo real
  aceitável em memória, mas candidato a cache de estado no root se perfil de disco/S3 confirmar.
- `traced_sync!`/`traced_async!` adicionam closure/bloco assíncrono para garantir `exit` em
  `?`/`return` (ADR 0020); o custo desligado de closures síncronas foi inlinado (10–25 ns/op),
  enquanto o bloco assíncrono não foi isolado em benchmark próprio neste ambiente.
