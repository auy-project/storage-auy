# Etapa 4 — `DiskBackend`, `S3Backend`/RustFS e atomicidade

**Status: rascunho.** plano de implementação; não é contrato. Depende das etapas 2–3. Entrega:
adaptadores de mundo `DiskBackend` (`disk`) e `S3Backend` (`s3`), com container/atomicidade,
locks/precondições, `Capabilities` honestas e evidência de compatibilidade RustFS. Nenhum
SDK/HTTP entra no contrato; SDKs só nas features.

## 1. Regras comuns aos adaptadores

- Mundo não contém regra de quarentena/estado: recebe `BackendKey` (área + path), `BackendPut`,
  `observed` ETag; devolve `BackendInfo`/streams. `Storage` é quem decide estado/precedência.
- `Capabilities` explícitas, sem `Default`, em literal nomeado `{ range, digest, conditional_write }`.
  `conditional_write = true` só se `put`/`promote` garantirem a precondição atômica sobre o
  **path lógico** (quarentena+ready), não apenas sobre a chave alvo; se não garantir, declarar
  `false` e `Storage` devolve `UnsupportedCapability` para `WritePrecondition` não
  `Unconditional`/`promote`. `CreateOnly` e `Match` chegam ao backend como `if_none_match` e
  `if_match`, nunca simultâneos.
- Todo adaptador usa `std::mem::DropGuard` (Rust 1.100) para staging/arquivo temporário em
  erro/cancelamento/drop; `dismiss` só no commit. Sem `unsafe` no crate; dependências que
  encapsulam syscalls (cap-std/rustix/cliente S3) passam por ADR e `deny`.
- Nenhum lock atravessa `.await`; operações bloqueantes rodam em pool bloqueante limitado
  (`spawn_blocking`/equivalente) com fila/limite explícito; o runtime não é dependência do
  núcleo, apenas features `disk`/`s3` (compatível com o runtime escolhido pelo root).
- Erros de backend nunca expõem path absoluto, credencial, endpoint cru ou mensagem do SDK;
  `Error::Io` leva apenas `source` (sanitizado/mapeado) e `retryable` só para `Timeout`.

## 2. `DiskBackend` (feature `disk`)

### 2.1 Construção e confinamento

- `DiskBackend::open(config: DiskConfig) -> Result<Self, Error>` com `DiskConfig` explícito (sem
  `Default`): raiz absoluta fornecida pelo root, `create_missing: bool`, `sync_on_commit: bool`,
  `buffer_bytes: usize` (validado), `lock_dir`/limite; nada de `current_dir()`/`std::env`.
- Usar diretório-capacidade (`cap-std`) ou `rustix` com `openat` seguro, sem `canonicalize` de
  input do usuário; a raiz é aberta uma vez no boot e cada `BackendKey` é relativo a ela.
  Rejeitar traversal/NUL (já impossível por `ObjectPath`), symlink no componente final/intermediário
  (dir capability impede escapar; se symlink for detectado, `Io`/`InvalidPath`), e arquivos fora
  das subárvores `quarantine/`/`ready/`. Permissões: diretórios `0700`, arquivos `0600` quando
  suportado; raiz fora do webroot e sem execução.
- ADR 0002 (`docs/adr/0002-disco-capacidade-e-lock.md`) fixa a biblioteca de capacidade/lock e
  o mecanismo de precondição; alternativa sem capability/lock exige declarar
  `conditional_write = false` e `promote` indisponível, não fingir atomicidade.

### 2.2 Container atômico por arquivo

Para eliminar sidecar e janela de inconsistência, cada objeto é **um arquivo**:

```text
AUYSTOR1 | version | flags | header_len | payload_size | digest(sha256) |
media_type? | metadata? | payload...
```

- Cabeçalho canônico, tamanhos limitados por `StorageLimits`; parser estrito sem alocação baseada
  em comprimento antes de validar contra o tamanho do arquivo/limite; versão desconhecida/header
  inválido → `Io`/`IntegrityMismatch` (sem panic/índice).
- `put`: cria temp no mesmo diretório/`staging` com `DropGuard`; escreve cabeçalho placeholder,
  faz stream do payload em chunks (`BufWriter`/buffer explícito), conta e calcula SHA-256; no EOF
  confere `expected_*` e teto; volta ao início (`seek`) para gravar cabeçalho final (tamanho,
  digest, media/metadata) e faz `sync_all` conforme `sync_on_commit`; `rename` atômico para a
  chave alvo; `DropGuard.dismiss()` só depois do rename. Cancelamento/erro antes do rename apaga
  o temp (via guard) e não deixa objeto parcial.
- `get`/range: abre o arquivo, valida cabeçalho, faz `seek` para o offset do payload e devolve
  stream/buffer somente do intervalo; `head` lê apenas o cabeçalho; `delete` remove o arquivo
  lógico; `list` pagina diretórios em ordem (sort de entradas por path canônico, sem varrer o
  namespace além do prefixo/limite).
- `digest`/`ETag`: `Capabilities.digest = true`; ETag forte derivado do SHA-256 (ex.: hex/etiqueta
  opaca do contrato, não MD5). `last_modified` pode ser `None` ou vir de um relógio do mundo
  injetado no adapter (nunca `SystemTime::now` no núcleo/caso de uso); se preenchido, `head`/`get`
  devem devolver o mesmo valor e o teste deve ser determinístico.
- `conditional_write`: proteger `put`/`promote` com lock por path lógico em `lock_dir` (advisory
  flock/lockfile via biblioteca da ADR; lock não cruza `.await`, é tomado dentro da seção
  bloqueante). Sob lock: revalidar existência/ETag nas duas áreas antes do rename/promote;
  `AbsencePrecondition::BothAreas` falha se qualquer área existir; `QuarantineOnly` falha apenas
  com quarentena existente (preparo de troca em ready sem colidir com o ready atual);
  `if_match` só quarentena, ready-only → `StateConflict`; `promote` confere `observed` na
  quarentena, renomeia para ready e remove a origem, ou devolve idempotente se quarentena ausente
  e ready ETag igual; erro/ETag divergente sem efeito. Lock não é held durante o stream; apenas no commit/promote. Teste concorrente
  multi-tarefa e (se barato) multi-processo no mesmo diretório.
- Orfandade/limpeza: temp/arquivo sem commit pode virar resíduo de crash; não apagar
  automaticamente upload ativo de outro processo. Expor comando/ferramenta de diagnóstico no root
  (ou documentar varredura operacional) com idade mínima/lock consciente; `quarantine`/`head` não
  enxergam temp. `DropGuard` cobre erro/cancelamento normal.

## 3. `S3Backend`/RustFS (feature `s3`)

- ADR 0003 (`docs/adr/0003-s3-cliente-e-rustfs.md`) fixa cliente (SDK AWS vs `rust-s3` ou
  equivalente), versions, features, perfil de compatibilidade RustFS e política de streaming
  sem multipart; justificar dependências, licenças e `deny`.
- `S3Config` explícito sem `Default`: endpoint (URL), região, bucket, `path_style: bool`,
  credenciais fornecidas por provider do root (nunca `Debug`), timeout, `max_object_size` lido de
  `StorageLimits` (não duplicado como default), `tls_mode: Https | LoopbackHttpOnly` (enum
  explícito; `LoopbackHttpOnly` só aceita host loopback; nunca HTTP para host remoto), prefixos
  de áreas (`quarantine/`/`ready/`) explícitos. `connect` valida endpoint/bucket/config e não lê
  `.env`/`AWS_*` silenciosamente; provider de credencial é injetado no root.
- `put`: stream via `PutObject` (SigV4 streaming/chunked) sem bufferizar o objeto inteiro; se o
  cliente/S3 não suportar tamanho desconhecido sem multipart, exigir `expected_size`/Content-Length
  explícito e devolver `UnsupportedCapability` quando ausente — **nunca** bufferizar silenciosamente.
  Multipart fica fora da v1 (ADR própria se entrar). Condicional: `if_none_match`/`if_match` só se
  o backend conseguir garantir o contrato lógico; caso contrário `conditional_write=false` e
  `Storage` responde `UnsupportedCapability`. Verificar se RustFS expõe `If-None-Match`/`If-Match`
  e `CopySourceIfMatch` no perfil testado; se não, não declarar capability.
- `get`/range: `GetObject` com `Range` (`bytes=start-end` half-open convertido para inclusivo na
  borda S3) e stream sem buffer; `head`: `HeadObject`; `delete`: `DeleteObject` idempotente para
  ausente; `list`: `ListObjectsV2` com `prefix`/`start-after`/`max-keys` e paginação limitada,
  mapeando `CommonPrefixes`? (sem hierarquia implícita; paths planos `ObjectPath`).
- `promote`: se `conditional_write=true`, copiar somente com `CopySourceIfMatch`/condição de
  origem (`CopyObject`) para ready e apagar quarentena após sucesso; se cópia/disponibilidade
  falhar, não tornar ready parcial; idempotência conforme contrato. Se o serviço não permitir
  condição na origem, `conditional_write=false` → `UnsupportedCapability` (sem corrida aceita).
- `digest`: S3 ETag não é SHA-256 forte (multipart/variações); `Capabilities.digest = false` na
  v1; `ObjectInfo.digest = None`; `expected_digest` pode ser verificado pelo wrapper do core
  (hash streaming) ou rejeitado se o cliente não permitir; documentar o caminho e testar. ETag
  forte para `get`/`head` é o ETag do S3 (opaco); `last_modified` do `LastModified` do serviço.
- Retry/timeout: retries só em operações idempotentes/replayable (`head/get/list/delete` com
  regras), nunca reexecutar `put` consumido; timeout explícito; erro do SDK sanitizado para
  `Error::Io`/`Timeout`; credenciais/headers assinados nunca em `Debug`, log ou erro.
- RustFS/integração: testes de contrato atrás de variável explícita (ex.: `STORAGE_S3_TEST_ENDPOINT`
  etc. lidas **só no teste/root**, nunca na biblioteca); sem serviço, testes são `not_run`/ignored
  com motivo, nunca `ok` implícito; registrar evidência em `docs/evidence/s3-rustfs.md` (versão
  RustFS, endpoint, operações, resultado, limitações). Testar bucket privado, CORS/ACL fora do
  adapter, path-style e perdas de conectividade.

## 4. Testes e instrumentação

Testes de disco (tempdir por teste, sem path fixo de máquina):

- `disk_container_roundtrip_and_header_validation`, `disk_range_reads_exact_payload`,
  `disk_head_reads_only_header`, `disk_put_atomic_rename_and_cancel_cleans_temp`,
  `disk_put_stream_error_leaves_no_temp`, `disk_put_too_large_no_partial`,
  `disk_conditional_write_under_concurrent_tasks`, `disk_promote_observed_etag_and_idempotence`,
  `disk_delete_idempotent_and_precedence`, `disk_list_orders_and_respects_prefix_limit`,
  `disk_rejects_symlink_and_path_escape`, `disk_permissions_are_minimal` (cfg unix),
  `disk_invalid_header_is_error_not_panic`, `disk_temp_orphan_not_visible_to_head_list`;
- S3 (feature `s3`, condicional ao serviço): `s3_head_get_range_delete_list_roundtrip`,
  `s3_put_streaming_without_full_buffer`, `s3_conditional_capabilities_match_rustfs`,
  `s3_promote_requires_source_condition_or_unsupported`, `s3_errors_sanitize_credentials`,
  `s3_endpoint_requires_https_or_loopback_explicit`; testes sem serviço registram `not_run`.

Instrumentação: `storage.disk.open`/`storage.s3.connect` (public),
`storage.disk.{put,get,head,delete,list,promote}` e `storage.s3.{put,get,head,delete,list,promote}`
(internal); `storage.put.stage`/`storage.promote.fence` do core não são duplicados no adapter;
sem path/chave/credencial/endpoint em campos; captura local/`check_instrumentation.sh` cobre as
ops quando a feature está compilada; `--no-default-features` não exige ops de backend (mas o
script deve declarar o escopo por feature, sem skip silencioso).

## 5. DoD da etapa 4

1. ADRs 0002 e 0003 anexadas (decisão/alternativas/consequências/não provado, dependência e
   licença); ADR 0007 cobre a porta pública `StorageBackend` com `seam`/dono/gatilho; `MODULE.md`
   com `public.contracts` dos adaptadores/tipos sob feature; `docs/ref/boundary-contracts.jsonl`
   derivado com Contratos de Fronteira `boundary-contract/1` das operações públicas;
   `tools/check_instrumentation.sh` com `required_ops` de `disk`/`s3` por feature; dependências
   justificadas; `Capabilities` de cada backend documentadas e testadas (nunca inferidas).
2. `./tools/verify.sh` verde duas vezes; `cargo test --features disk --locked`/`--features s3
   --locked` (e `--all-features --locked`) verdes; `cargo test --no-default-features --locked`
   verde; `cargo deny`/`machete` sem violação; `tools/check_instrumentation.sh` verde para
   features compiladas; `cargo hack check --each-feature --locked` e `cargo public-api`/
   `docs/ref/api.txt` atualizados.
3. Disk: nenhum arquivo temporário visível; cancelamento/erro limpa; concorrência não perde
   precondição; symlink/traversal rejeitados; zero `unwrap`/`panic`/índice/cast/`unsafe`; parser de
   header robusto (fuzz/proptest se disponível sem dependência pesada; tabela de entradas
   malformadas no mínimo).
4. S3/RustFS: evidência registrada com versão/endpoint e resultado; se não houver serviço no
   ambiente, `not_run` explícito e bloqueio de publicação até rodar em CI/ambiente com RustFS;
   capabilities não prometem `digest`/`conditional_write` sem prova no serviço.
5. **Teste de remoção:** remover `DropGuard`/limpeza do temp falha o teste de cancelamento;
   remover o lock do commit falha o teste concorrente; declarar `conditional_write=true` sem
   condição no S3 falha o teste de capability; remover validação de header falha o teste de
   header inválido. Reverter; arquivos ≤ 500 linhas.
