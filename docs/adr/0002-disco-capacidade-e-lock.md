# 0002 — Disco confinado, arquivo-container e lock por path

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
O backend de disco precisa impedir escape por symlink/traversal, commit atômico com metadados e
precedência de escrita sem janela de inconsistência.

## Pedido
Disco local compatível com `StorageBackend`, segurança primeiro e sem `unsafe`.

## População afetada
Operadores que montam o store local; root que escolhe `root`/`lock_dir`. Não há leitura fora
das capacidades abertas no boot.

## Oráculo
`derived`: testes de `disk.rs` e `tests/disk.rs` (symlink, permissão, cura de header, corrida).

## Contraexemplo
Symlink em `quarantine/` alcança arquivo externo; cancelamento deixa temporário visível; dois
puts `CreateOnly` concorrentes terminam ambos com sucesso.

## Alternativa real
`cap-std` oferece capacidades prontas com mais dependências; diretórios por path têm colisão
entre arquivo e diretório e exigem `mkdir` concorrente. `rustix` (syscalls diretas) + `fs2`
(advisory lock) minimiza superfície e depende de `openat` com `NOFOLLOW`.

## Escolha
Cada objeto é um arquivo único `<sha256(ObjectPath)>.obj` em `quarantine/` ou `ready/`, com
cabeçalho `AUYSTOR1` + path + media/metadata + payload; `staging/` recebe temporários `0600` com
`DropGuard`; commit é `renameat` sob lock exclusivo por path em `lock_dir`; `sync_all` opcional
explícito; diretórios `0700`; `rustix` e `fs2` licenciadas MIT/Apache-2.0 (ver `deny.toml`).

## Consequência
Listagem lê cabeçalhos por arquivo hash-flat e ordena por path; não há varredura além da área.
Gate: `tests/disk.rs`, `cargo check --features disk`, `cargo deny`.

## Não provado
Crash de máquina entre `renameat` e `sync_all` pode perder o último objeto se
`sync_on_commit=false`; varredura de órfãos em `staging/` é operacional (`docs/ops/runbook.md`).

## Gatilho de reavaliação
Novo requisito de multiprocess lock não suportado por `fs2`, ou necessidade de quota/FS nativo.
