# Evidência `encrypt-at-rest` — etapa 5.1

- **Estado:** `pass` local para Memory/Disk; S3/RustFS real `not_run`; sem benchmark de produção.
- **Data:** 2026-12-22

## Comandos e resultados locais

| Comando | Resultado |
|---|---|
| `cargo test --locked --features "encrypt-at-rest,memory" --test encrypt_at_rest` | `13 passed; 0 failed` |
| `cargo test --locked --features "encrypt-at-rest,memory,disk" --test encrypt_at_rest` | `14 passed; 0 failed` |
| `cargo clippy --locked --features "encrypt-at-rest,memory" --all-targets -- -D warnings` | limpo |
| `cargo clippy --locked --features "encrypt-at-rest,memory,disk" --all-targets -- -D warnings` | limpo |
| `cargo check --locked --no-default-features --features encrypt-at-rest` | limpo |
| `bash tools/check_file_length.sh .` | `pass` (após split de `digest_presentation.rs` na integração; todos os arquivos ≤500 linhas) |

Cobertura nomeada em `tests/encrypt_at_rest.rs`:
`roundtrip_put_head_get_range_delete` (contrato Memory), `backend_contract_suite_memory_disk_and_s3_wrapped`
(Disk sob `#[cfg(feature = "disk")]`; S3/RustFS real `not_run`), `physical_name_has_no_path_name_extension_media_or_state`,
`tampered_chunk_or_truncated_is_error`, `wrong_key_or_wrong_layout_key_fails`,
`range_decrypts_only_covering_chunks`, `plaintext_etag_size_and_digest_are_consistent`,
`rotation_accepts_previous_key_and_reencrypt_explicit`,
`concurrent_rotation_and_promote_do_not_mix_versions`, `no_plaintext_metadata_or_media_type_in_backend`,
`debug_never_prints_keys`, `no_plaintext_fallback`, `overhead_measured`, além de
`list_filters_and_sorts_by_logical_path`.

## Overhead medido localmente

Teste `overhead_measured` (backend em memória, perfil debug, `chunk_bytes = 16384`,
`max_object_size = 1_048_576`, path `measure/object.bin`, sem metadata/media):

- **Bytes:** payload de 65 536 bytes → objeto físico de 65 735 bytes; overhead = **199 bytes**
  (`33` de prefixo + cabeçalho cifrado em base64url + `4 × 16` bytes de tag dos chunks).
  Razão = **199 / 65 536 ≈ 0,00304 (0,30%)**.
- **Tempo:** 50 pares `put + get` completos do mesmo payload em uma execução local do teste
  levaram **1 226 031 µs** (~24 521 µs por par). Número de uma execução debug local; não é
  benchmark de produção nem orçamento de CPU/memória.

Valores sem fabricação; a asserção fixa o overhead de 199 bytes para esse formato/
configuração e limita o tempo total a 30 s para evitar flutuação de ambiente.

## O que foi provado

- Id físico hexadecimal de 64 chars derivado de HMAC-SHA-256 com `layout_key`/namespace/path;
  sem path, nome, extensão, media type, metadata ou estado no nome nem no container cru.
- Backend interno recebe `media_type = None` e metadata vazia; bytes crus não contêm payload nem
  marcadores de metadata/media.
- Cabeçalho/chunks AEAD: xor/chave errada, adulteração de chunk/header e truncamento falham em
  `IntegrityMismatch`; `head` autentica só o cabeçalho; range cobre apenas os chunks pedidos
  (adulteração no último chunk não quebra range inicial; range na cauda falha).
- `ETag` (`sha256:<hex>`), tamanho e digest expostos equivalem ao plaintext; inner difere.
- Rotação: backend com chave anterior lê objeto antigo; re-cifra explícita em quarentena e ready;
  concorrência rotação×promoção com backend que cede scheduler não mistura versões (uma vence ou
  conflita, leitura final sempre decifra o payload original).
- Listagem filtra prefixo/`start_after`/limite em ordem de path lógico após decifrar cabeçalhos.
- `Debug` de keyring/config/input/backend mostra `<redacted>` e não imprime bytes de chave;
  configuração inválida/chave de layout errada nunca cai em texto claro.
- Contrato Memory/Disk: put/head/get/range/promote/list/delete e precedência via `Storage`.

## Não executado / limitações

- **S3/RustFS real:** `not_run` (nenhum serviço/credencial disponível neste ambiente; ver
  `docs/evidence/s3-rustfs.md`). `promote` e `reencrypt_object` sobre S3 real não foram medidos;
  nesse perfil `conditional_write=false` faz `promote`/re-cifra retornarem `UnsupportedCapability`.
  Não há teste real S3 adicionado nesta slice além de `not_run` explícito.
- **Buffer de `put`/get:** v1 coleta o body/plaintext até `max_object_size` para incluir o
  tamanho total autenticado no AAD e emitir um único stream ao backend interno; não é streaming
  ponta a ponta nem mede memória pico.
- **`Ready` na rotação:** a porta `StorageBackend` não oferece CAS direto em `Ready`; a re-cifra
  em `Ready` usa estágio em quarentena + `promote` com reconferência de ETag, com janela de
  corrida residual documentada no ADR 0005.
- **Zeroização:** `Drop` de `Secret`/`layout_key` usa `zeroize`; não há teste de memória residual
  (exigiria `unsafe`, proibido no crate) nem promessa sobre cópias na pilha do chamador.
- **Benchmark/criterion:** não há `benches/` nesta slice; apenas a medição local acima.
