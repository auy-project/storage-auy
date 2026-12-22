# storage-auy — plano de implementação

**Status: etapas 0–5 implementadas; 6–7 pendentes.** Plano executável; não é contrato nem substitui `MODULE.md`. Em conflito,
vence a precedência definida em [`../README.md`](../README.md). Cada etapa termina com gate
medido; etapa sem gate medido não está pronta. O plano vive em `docs/design/` (não há pasta
legada `docs/implementation/`): os documentos de etapa são `07`–`14` e preservam as decisões
técnicas das rodadas anteriores.

## Como usar

- Leia a etapa e execute na ordem; não antecipe backend antes de contrato/provas.
- Cada alteração nasce de teste/prova vermelha. Depois de implementar, rode o gate da etapa;
  no fechamento rode `./tools/verify.sh` **duas vezes seguidas** e, quando o CLI MAIA existir,
  `repo verify module=storage --strict`.
- `stdout` é dado; `stderr` é log. Comando que falta no ambiente é reportado como
  `not_run`/`not_measured`, nunca como verde.
- `Cargo.lock` é commitado e o gate usa `--locked`; `MODULE.md` contém todos os campos
  obrigatórios, `adoption: critical`, invariantes com `oracle` e `public.contracts` exato; o
  Contrato de Fronteira `boundary-contract/1` por operação/invariante vive em
  `docs/ref/boundary-contracts.jsonl`, derivado de `MODULE.md` (`tools/gen_boundaries.py
  --check`/`repo gen --check`), nunca editado à mão; `required_ops` vive em
  `tools/check_instrumentation.sh`.
- C3 inclui plano adversarial, runbook/rollback em `docs/ops/runbook.md`, proveniência de
  dependência e liberação assinada em toda entrega (C3/MAIA 16).
- Nenhum arquivo editável passa de 500 linhas (`tools/check_file_length.sh .`).
- `unsafe` é proibido no crate (`#![forbid(unsafe_code)]`); `unwrap`/`expect`/`panic`/índice/cast
  não entram na biblioteca.

## Etapas e resultados

| Etapa | Documento | Resultado observável | Gate principal |
|---|---|---|---|
| 0 | [`07-sequencia-e-dod.md`](07-sequencia-e-dod.md) | Repo, `MODULE.md`, toolchain 1.100.1, ADR MSRV, lints, `verify.sh` | `./tools/verify.sh` verde duas vezes |
| 1 | [`08-contrato-e-provas.md`](08-contrato-e-provas.md) | Tipos/erros/limites, `UrlPolicy` privada via `UrlPolicyParts`, `WritePrecondition` e provas de compilação | `cargo test --test ui` + `tools/check_instrumentation.sh` |
| 2 | [`09-portas-e-casos-de-uso.md`](09-portas-e-casos-de-uso.md) | `StorageBackend`, `MemoryBackend`, `Storage` (quarentena/promote/streams) | testes de invariantes + captura de spans |
| 3 | [`10-urls-e-seguranca.md`](10-urls-e-seguranca.md) | `StorageUrls`, `UploadOptions`/`UploadPrecondition`, `UploadUrl`/`DownloadUrl`, `TokenCodec`, AEAD/rotação | testes de token/AEAD/redação + ADR |
| 4 | [`11-backends-disco-s3.md`](11-backends-disco-s3.md) | `DiskBackend`, `S3Backend`/RustFS, container atômico e capabilities | testes de disco/feature matrix + evidência S3 |
| 5 | [`12-digestao-e-otimizacao.md`](12-digestao-e-otimizacao.md) | Features opcionais de digestão/otimização, IA, at-rest e exportação com senha | testes por feature + ADRs 0004–0006 + ferramenta real/`not_run` |
| 6 | [`13-integracao-web-e-agentes.md`](13-integracao-web-e-agentes.md) | Contrato de integração no root/router e projeção agêntica | revisão contra router 0.3.0 + aceite no root/fire-test |
| 7 | [`14-instrumentacao-evidencia-e-publicacao.md`](14-instrumentacao-evidencia-e-publicacao.md) | Instrumentação completa, benchmarks, docs, empacotamento | gate final + pacote + evidência de overhead |

## Decisões transversais já fechadas no plano

- **Sem defaults silenciosos:** `StorageLimits`, `UrlPolicy`, `UrlPolicyParts`, `PutOptions`,
  `UploadOptions`, `ListOptions`, `GetOptions`, `ListLimit`, `Ttl`, `Capabilities`, `ObjectState`
  e `Metadata` não têm `Default`; `UrlPolicy` tem campos privados e só nasce de
  `UrlPolicy::new(UrlPolicyParts)`; `PutOptions.precondition: WritePrecondition` substitui as
  flags pareadas `if_match`/`if_none_match`; `Storage::new(backend, limits)` e
  `StorageUrls::new(storage, clock, codec, policy)` exigem todos os argumentos; não há
  `from_env`/fallback de ambiente no crate.
- **Costuras:** `StorageBackend`, `WallClock` e `TokenCodec` (`fake|swap`, terceira costura
  pública com ADR). Não há costura `Random` no núcleo: o codec concreto lê RNG do sistema no
  mundo; o fake determinístico fica no teste.
- **Borda HTTP:** `storage-auy` não expõe router nem handler `axum`; `router-auy`/root fazem a
  rota, resposta, headers e `Untrusted`. A storage fornece tokens tipados, claims, bytes e
  metadados.
- **Extensões opcionais (etapa 5):** digestão/otimização, transcrição, encriptação em repouso e
  exportação com senha ficam atrás de features `digest-*`/`encrypt-at-rest` desligadas por padrão;
  o núcleo/contrato e as três costuras não mudam. Todo derivado é objeto normal em quarentena;
  root é dono de fila/lease/HTTP/scanner. Metadados de apresentação são puros; HTML/`srcset`/
  mídia/tabela são do consumidor. Ferramentas externas são explícitas, com versão/hash/licença,
  sandbox fail-closed e workspace/limpeza de crash; ausência de ferramenta/teste é `not_run`, não
  verde. Saída usa CAS/staging; `encrypt-at-rest` usa PRF/SIV/índice cifrado, nunca AEAD comum com
  nonce fixo; protobuf/HTML/MCP/A2A ficam no root/adaptador. Detalhes em
  [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md).
- **Rust 1.100:** toolchain `1.100.1` pinada para snapshots de `trybuild`; MSRV `1.100` por ADR
  da etapa 0, usando `std::mem::DropGuard` e `Result<T, !>` onde a operação é infalível. Se a
  MSRV 1.92 for imposta por ADR posterior, `DropGuard`/`!` saem e o guard manual volta; a decisão
  não pode ser silenciosa.

## Evidência mínima por etapa

Cada etapa registra em `docs/evidence/` (quando houver medição) ou no relatório do diff:
comando, máquina, commit, resultado, e o que ficou `not_run`/`not_measured`. Prova de compilação
não é prosa: é fixture `tests/ui/*.rs` + `.stderr` revisado, ou asserção `const` com mutação que
falha o compilador. Prova de comportamento é teste nomeado pelo invariante. Na etapa 5, entram
também evidência de sandbox/licença/hash, suíte de backend do `EncryptedBackend`, CAS/concorrência,
metadados de apresentação e smoke HTML/acessibilidade no root/`_fire-test`.
