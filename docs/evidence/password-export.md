# Evidência — exportação ZIP AES-256 com senha (fatia 5.2)

- **Estado:** `pass` local para testes e interoperabilidade com `7z`; validação externa ampla não
  executada (`not_run`).
- **Comandos executados:**
  - `cargo test --locked --features "digest-password-export,memory" --test digest_export`
    → `6 passed; 0 failed; 0 ignored`.
  - `cargo test --locked --features "digest-password-export,memory" --test digest_export_external -- --ignored`
    → `1 passed; 0 failed` com `7z 26.06` (`/usr/bin/7z`) lendo, rejeitando senha errada e
    extraindo `content.bin` com senha correta.
  - `cargo clippy --locked --features "digest-password-export,memory" --all-targets -- -D warnings`
    → verde.
  - `rustfmt --edition 2024 --check src/digest_export.rs tests/digest_export.rs tests/digest_export_external.rs`
    → verde (o `cargo fmt --all --check` global ainda acusa arquivos de outras fatias em edição).
- **Cobertura dos testes obrigatórios (`tests/digest_export.rs`):**
  - `password_export_roundtrip_with_standard_reader`: exporta via worker/CAS e relê com
    `zip::ZipArchive::by_name_decrypt` (AES-256); entrada única `content.bin`; digest/tamanho batem.
  - `wrong_or_empty_password_is_error_generic`: `ExportPassword::try_new` rejeita vazio
    (`digest.config_invalid`) e >256 bytes (`digest.limit_exceeded`) sem ecoar segredo; leitura com
    senha errada falha sem vazar a senha fornecida.
  - `password_never_appears_in_files_names_metadata_logs_or_errors`: canário ausente de
    `Debug` da receita, outcome/apresentação/validação, path, nomes de arquivo, bytes do ZIP,
    workspace; só `content.bin`; erro de senha longa genérico. O adaptador não emite log/span
    próprio; os spans do worker base não carregam campos de senha.
  - `export_streaming_limits_and_cleanup_on_error_cancel`: entrada acima de `max_input_bytes`,
    saída acima de `max_output_bytes` (sem objeto parcial publicado) e cancelamento de tarefa
    pendente limpam o workspace.
  - `export_enters_quarantine`: saída no path determinístico do plano, `ObjectState::Quarantined`,
    `digest`/tamanho observados no `head` e bytes lidos conferem.
  - `password_export_does_not_claim_at_rest_equivalence`: `ValidationStatus::Unverified`,
    `is_certified() == false`, limitação contém compatibilidade/KDF/offline/não substituição de
    `encrypt-at-rest`; `PasswordExportSet` format `zip-aes256`, `entry_count: 1`, bytes/digest.
- **Formato observado:** ZIP WinZip AE-2, AES-256, PBKDF2-HMAC-SHA1 com 1000 iterações, sal
  aleatório de 16 bytes por arquivo, HMAC-SHA1-80, compressão `Stored`, entrada `content.bin`.
- **Interop real (`not_run` para outros leitores):** apenas `7z 26.06` foi executado; `unzip`
  Info-ZIP presente não foi declarado compatível com AES e não foi usado como prova. Leitores GUI
  e outros sistemas não foram testados.
- **Limitações registradas:** KDF clássico do WinZip é fraco contra ataque offline; ZIP AES não
  substitui `encrypt-at-rest`; nomes genéricos evitam vazamento do nome original, mas metadados
  estruturais do ZIP (tamanho) permanecem visíveis; sal aleatório torna os bytes não determinísticos
  entre execuções, então repetir o mesmo plano após publicação divergente resulta em
  `OutputConflict` fail-closed. Nenhuma senha foi gravada em fixture, doc, nome, metadado, log ou
  erro.
