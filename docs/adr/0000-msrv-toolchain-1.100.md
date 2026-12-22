# 0000 — Toolchain 1.100.1 e MSRV 1.100

- **Status:** aceita
- **Data:** 2026-12-22
- **Dono:** auy-storage
- **Escadas afetadas:** C3 / L2 / E1

## Gatilho
Crate novo, sem baseline publicado; `rust-toolchain.toml` precisa congelar o diagnóstico de
`trybuild`, e o desenho exige cleanup de temporários sem `unsafe` e helpers infalíveis.

## Pedido
Implementar `storage-auy` sob `project-guidelines/` com lints estritos, provas de compilação e
`verify` reproduzível.

## População afetada
Mantenedores e operadores que compilam o crate; consumidores recebem `rust-version = "1.100"`.
Rebaixar depois para 1.92 custa remover `DropGuard`/primitivas novas e revalidar snapshots.

## Oráculo
`derived`: `rust-toolchain.toml`, MSRV no `Cargo.toml` e `verify.sh`.

## Contraexemplo
Toolchain flutuante sem `1.100.1` quebra `.stderr` do `trybuild`; MSRV 1.92 sem ADR faz
`DropGuard` não compilar.

## Alternativa real
Fixar MSRV 1.92 desde já: reduz exigência de toolchain, mas obriga cleanup manual de staging em
todo `Drop`, mais suscetível a vazamento em cancelamento.

## Escolha
`channel = "1.100.1"`, `edition = "2024"`, `resolver = "3"`, `rust-version = "1.100"`, perfil
release com `overflow-checks = true`, `lto = "fat"`, `panic = "abort"`.

## Consequência
`tests/ui` é estável no patch; `DropGuard` é o padrão de limpeza. Gate: `cargo fmt`, `clippy`,
`test` e `ui` com `--locked`.

## Não provado
Não há compilação em MSRV inferior; permanece decisão futura com ADR própria.

## Gatilho de reavaliação
Surgimento de consumidor que exija ≤1.99 ou toolchain estável diferente da pinada.
