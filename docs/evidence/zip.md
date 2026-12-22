# Evidência `digest-zip` — etapa 5.9

- **Estado:** `pass` nos testes offline do adaptador; fuzz/corpus, interoperabilidade com
  leitor ZIP externo e benchmark release `not_run`.
- **Feature:** `digest-zip` (`digest` + `zip` 9.1 com `aes-crypto` e
  `deflate-flate2-zlib-rs`); parser em processo, sem ferramenta externa, shell, rede ou
  execução de entrada. O sandbox é configurado nos testes com `/usr/bin/bwrap` e SHA-256 real
  (o worker não invoca ferramenta; não há teste `#[ignore]` de ferramenta real porque nenhuma
  ferramenta é necessária).
- **Comandos executados (2026-12-22):**
  - `cargo test --locked --features "digest-zip,memory" --test digest_zip` —
    11 passaram, 0 falharam, 0 ignorados (0.06 s no harness de teste).
  - `cargo test --locked --features "digest-zip,memory" --test digest_zip zip_large_synthetic_archive_bounded` —
    1 passou, 0 falharam (0.04 s; fixture 24 entradas × 16 KiB = 384 KiB).
  - `cargo clippy --locked --features "digest-zip,memory" --lib --test digest_zip -- -D warnings`
    — sem avisos/erros.
  - `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --features "digest-zip,memory"`
    — sem avisos/erros.
  - `cargo check --locked --no-default-features` — passou (módulo não compilado).
  - `cargo check --locked --features digest-zip` — passou.
  - Comprimento dos arquivos desta subetapa (`wc -l`): `src/digest_zip.rs` 232,
    `src/digest_zip_parse.rs` 402, `tests/digest_zip.rs` 460,
    `tests/digest_zip/support.rs` 372 (todos ≤ 500). O script global
    `bash tools/check_file_length.sh .` ainda acusa arquivos de outras slices/baseline
    (`src/digest_presentation.rs`, `src/encrypt_at_rest*.rs`, `src/digest_video.rs`), fora
    deste escopo.
- **Coberto pelos testes:**
  - `zip_extracts_entries_as_individual_quarantined_objects`: entradas Stored/Deflated viram
    derivados separados em quarentena (`entry-0`, `entry-1`), path server-generated sem nome
    original, bytes/digest/tamanho preservados, `ArchiveSet` sem parcial e validação
    `Unverified`.
  - `zip_rejects_traversal_absolute_symlink_and_duplicates`: `../`, `/etc`, `C:/`, UNC,
    `\`, controle, symlink (modo Unix `0o120777`) e duplicata exata no diretório central
    falham com `digest.input_invalid`, sem workspace residual.
  - `zip_rejects_bomb_ratio_and_entry_limit`: deflate de 65 536 zeros com razão máxima 10
    falha `digest.limit_exceeded`; `max_entries = 2` para 3 entradas falha; `max_outputs = 2`
    do worker falha.
  - `zip_limits_total_bytes_and_nested_depth`: total de 200 bytes contra teto 150 (política e
    teto total do worker) falha; ZIP aninhado sob `Reject` falha `input_invalid`; `Allow` com
    profundidade 1 falha `limit_exceeded` em aninhado de nível 2; `Allow` 2 extrai 3 folhas
    (média, plana, profunda); `Allow` 5 acima de `limits.max_depth = 4` falha
    `config_invalid`.
  - `zip_encrypted_requires_explicit_policy`: entrada AES-256 sem política explícita falha
    `input_invalid`; `ENCRYPTED_SKIP_WITH_REPORT` extrai a entrada clara, marca a cifrada como
    `Skipped` sem digest/variante, `partial = true` e aviso `digest.archive_partial`; arquivo
    só com entrada cifrada termina `input_invalid` (sem derivado vazio).
  - `zip_partial_report_on_entry_failure`: CRC corrompido em uma entrada gera `Rejected` +
    `partial`, preserva a outra entrada extraída (`entry-1`) e o aviso parcial.
  - `zip_cleanup_on_cancel_and_no_outside_write`: caminho absoluto e traversal não criam
    arquivos fora do workspace nem deixam workspace; cancelamento com leitura pendente limpa
    o diretório do job via `Drop`.
  - `zip_startup_sweep_removes_crash_workspace`: `DigestWorker::sweep_stale` remove dois
    resíduos `digest-*` (diretório e arquivo) e preserva `keep-dir`/`keep.txt`.
  - `zip_concurrent_output_uses_cas`: segunda execução idempotente reutiliza paths/digests;
    duas execuções concorrentes no mesmo backend publicam uma vez (`idempotent` diverge) com
    saídas iguais em quarentena.
  - `zip_never_executes_entries`: script com permissão executável e binário ELF-like são
    preservados como bytes, com `media_type = application/octet-stream` e `Quarantined`; o
    arquivo marcador do script não é criado.
  - `zip_large_synthetic_archive_bounded`: 24 entradas de 16 KiB (384 KiB) extraem dentro dos
    limites explícitos, com 24 saídas e tamanhos corretos; tempo observado de 0.04 s no
    harness debug (não é benchmark de release).
- **Não provado / `not_run`:**
  - Fuzz/proptest/mutation e corpus de ZIPs poliglotas/malformados: `not_run`.
  - Compatibilidade com `unzip`/`7-Zip`/Windows e métodos de compressão além do suportado pela
    feature `zip`: `not_run`.
  - Decifração de entrada cifrada (senha/zeroize/KDF): não implementada nesta subetapa.
  - Scanner de malware/detecção de tipo por folha e `promote`: responsabilidade do root;
    `ArchiveSet`/validação ficam `Unverified`.
  - ZIP64 > 4 GiB, milhares de entradas, memória RSS medida e desempenho release: `not_run`;
    a evidência de desempenho é o teste sintético acima.
  - Cancelamento no meio do parse síncrono: o teste cessa durante a leitura pendente do
    worker; o parser em si não tem ponto de await.
