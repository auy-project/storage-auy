# 0004 — Extensão `digest` sem nova costura, worker e runner sandbox fail-closed

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
A etapa 5 precisa de digestão/otimização opcional, IA, cifra em repouso e exportação com senha
sem transformar o storage em fila, rota HTTP, pentest de protocolo agêntico ou orquestrador de
ferramentas. O orçamento fechado de três costuras da ADR 0007 (`StorageBackend`, `WallClock`,
`TokenCodec`) não pode crescer.

## Pedido
Adicionar features opcionais `digest*` e `encrypt-at-rest` preservando o contrato do núcleo:
todo derivado é objeto normal (`put` → `Quarantined` → scanner/política do root →
`promote(observed_etag)` → `Ready`), sem estado novo e sem escrita direta em `Ready`.

## População afetada
Composition root (elege worker/lease, configura ferramentas, chaves, sandbox, limites e
políticas), mantenedores do storage e sistemas de antivírus/scanner que continuam vendo objetos
em quarentena.

## Oráculo
`derived`: testes `tests/digest.rs`, `src/digest_runner.test.rs`, suíte de contrato dos backends
e `./tools/verify.sh`; UI `tests/ui_digest.rs` prova ausência de `Default`/construtores
implícitos e aridade explícita.

## Contraexemplo
Criar trait público `DigestTool`/`Scanner` ou `DigestQueue` como quarta costura; executar
ferramenta sem wrapper sandbox; aceitar `PATH` herdado, shell ou nome original como argumento;
publicar derivado em `Ready`; ignorar troca de origem durante o job; sobrescrever saída
concorrente divergente.

## Alternativa real
Um crate/worker separado para cada mídia isolaria dependências pesadas, mas multiplicaria repos,
releases e contratos antes de existir fluxo de fila/lease no root. Mantemos um módulo privado
por feature dentro do crate, com binários externos configurados pelo root; se uma ferramenta
exigir FFI/`unsafe` ou processo separado, a ADR de ferramenta correspondente autoriza split.

## Escolha
- `DigestWorker` é struct concreta que recebe `Storage` + `DigestConfig` explícitos; `execute`
  recebe `DigestJob` já reivindicado. Não há fila, lease, rota, subscriber ou relógio interno.
- `DigestPlan` é puro/determinístico, versionado (`DIGEST_SCHEMA_VERSION = 1`) e inclui
  fingerprint de origem (SHA-256 quando observado, senão `(etag, size)` explícitos), receita
  (id/versão/spec) e variantes planejadas. Paths de saída são server-generated
  `digest/<plan_fingerprint>/<recipe_id>/<variant>.<ext>`, nunca o nome original.
- `DigestRecipe` é enum fechado `#[non_exhaustive]`; cada receita é configuração explícita sem
  `Default`/`from_env`. `DigestError` é próprio (`digest.*`), redigido, com `code`, `exit_code`,
  `retryable` (só `ToolTimeout`), `reproduce` e `hint`.
- Fencing: antes e depois de ler a origem e antes de publicar, `Storage::head`/`get` devem
  confirmar ETag e tamanho observados; divergência é `digest.source_changed` sem publicar
  parcial. O workspace é criado em `sandbox.workspace_root` com modo 0700 e nome
  `digest-<fingerprint>-<pid>-<seq>`; `Drop` limpa e `DigestWorker::sweep_stale` remove órfãos
  de crash/SIGKILL no boot.
- Saída: bytes lidos do workspace com teto por derivado e total, digest SHA-256 próprio, head
  prévio para idempotência (`mesmo digest/tamanho` reusa; divergente é `digest.output_conflict`);
  `Storage::put` com `CreateOnly` quando o backend declara `conditional_write` (CAS atômico) e
  fallback explícito documentado quando não declara (S3 v1 permanece honesto).
- Runner fail-closed (`digest_runner`): wrapper externo obrigatório (bubblewrap no ambiente
  verificado), binário absoluto, SHA-256 do wrapper e de cada ferramenta conferido antes de
  executar, versão esperada conferida pelo `version_arg` fixo em stdout capado. `Command`
  direto sem shell, argv fixo/validado, `env_clear` + ambiente mínimo (`PATH=/usr/bin:/bin`,
  `HOME`/`TMPDIR`/XDG no workspace, `LANG/LC_ALL=C.UTF-8`, `TZ=UTC`, `SOURCE_DATE_EPOCH=0`),
  cwd no workspace, `--unshare-all` (rede negada), `--die-with-parent`, `--new-session`,
  `--cap-drop ALL`, stdio controlado, stdout/stderr capados, timeout e kill de grupo
  (`rustix::process::kill_process_group`). Stderr bruto nunca vira erro/span/log. Ausência de
  wrapper válido é `digest.sandbox_unavailable`, nunca execução degradada.
- Ferramentas e validações externas: cada feature tem ADR própria com licença, versão, hash,
  opções fixas e limites (0008–0015); a ausência de ferramenta/validador vira `not_run`/`unverified`
  explícito, nunca verde implícito.
- Apresentação: `DigestOutcome.presentation` carrega metadados puros (`ImageSet`, `AudioSet`,
  `VideoSet`, `TableSet`, `CodeSet`, `DocumentSet`, `ArchiveSet`, `PasswordExportSet`); nenhum
  HTML/JS/`srcset`/`sizes`/`<track>` é decidido no worker.

## Consequência
Nenhuma feature adiciona trait público ou muda `Storage`/`StorageBackend`; com todas as features
desligadas o crate e os checksums do núcleo ficam intactos. `DigestWorker::new` valida config
sem I/O; o root continua dono de fila, lease, HTTP, auth, scanner, confirmação e publicação. O
preço é uma superfície pública de receitas/configuração por feature e dependências opcionais
declaradas no Cargo.toml.

## Não provado
Sandbox cobre o ambiente verificado (Linux + bubblewrap 0.13.1); outros wrappers/containeres
exigem configuração explícita e teste próprio. Não há porta pública de fila/lease nem
`Scanner`; conformidade PDF/UA e acessibilidade de páginas consumidoras dependem de validador
independente e revisão humana/AT registradas como `not_run`/`unverified` quando ausentes.

## Gatilho de reavaliação
Quarta costura real, worker em processo separado (proto na fronteira), ferramenta que exija FFI
ou sandbox inadequada para o ambiente de produção.
