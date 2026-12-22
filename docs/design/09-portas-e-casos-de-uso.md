# Etapa 2 — portas, `MemoryBackend` e casos de uso

**Status: rascunho.** plano de implementação; não é contrato. Depende da etapa 1. Entrega:
`StorageBackend`, `WallClock`, tipos de corpo/stream, `Storage` com os verbos de estado e
`MemoryBackend` atrás da feature `memory`. Nenhum AEAD/URL (`StorageUrls`) e nenhum I/O de
disco/S3 entram aqui.

## 1. Portas e tipos de I/O neutros

Arquivos: `src/port.rs` (portas/tipos), `src/storage.rs` + `src/{put,get,head,delete,list,
quarantine,promote}.rs` (um verbo por arquivo), `src/memory.rs` (feature `memory`),
`src/*.test.rs` e `tests/contract.rs`. Sem `tokio`, `http`, `axum`, `router-auy` ou serde no
contrato; `BoxFuture`/streams usam `std::future::Future` + `futures_core::Stream` e `bytes::Bytes`.

```rust
pub type BoxFuture<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
pub type BodyStream<'a> =
    std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<Bytes, Error>> + Send + 'a>>;
pub type ListStream<'a> =
    std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<ObjectInfo, Error>> + Send + 'a>>;

pub struct Body<'a> { /* stream boxed + tamanho conhecido opcional, sem Clone */ }
impl<'a> Body<'a> {
    pub fn from_bytes(bytes: Bytes) -> Self;
    pub fn from_stream(stream: BodyStream<'a>) -> Self;
    // Sem From<Vec<u8>>/From<String> implícito; entrada explícita.
}

pub trait WallClock: Send + Sync {
    /// Tempo de parede Unix para expiração de URL; falha de sistema é Error::Io com source.
    fn now_unix(&self) -> Result<UnixTime, Error>;
}

pub enum BackendArea { Quarantine, Ready }
pub struct BackendKey { area: BackendArea, path: ObjectPath }
impl BackendKey {
    pub fn area(&self) -> BackendArea;      // leitura para adaptadores
    pub fn path(&self) -> &ObjectPath;
    // Construção pública só a partir de area + ObjectPath já validado.
}

pub enum AbsencePrecondition {
    None,
    BothAreas,
    QuarantineOnly,
}

pub struct BackendPut {
    pub media_type: Option<MediaType>,
    pub metadata: Metadata,
    // Traduzidos de `WritePrecondition`; `if_match` e `absence` são exclusivos.
    pub if_match: Option<Etag>,
    pub absence: AbsencePrecondition,
    pub expected_size: Option<u64>,
    pub expected_digest: Option<Sha256>,
}

pub struct BackendInfo {
    pub etag: Etag,
    pub size: u64,
    pub digest: Option<Sha256>,
    pub last_modified: Option<UnixTime>,
    pub media_type: Option<MediaType>,
    pub metadata: Metadata,
}

pub struct BackendEntry { pub key: BackendKey, pub info: BackendInfo }
pub struct BackendList {
    pub area: BackendArea,
    pub prefix: Option<ObjectPath>,
    pub start_after: Option<ObjectPath>,
    pub limit: ListLimit,
}

pub trait StorageBackend: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn put<'a>(&'a self, key: BackendKey, body: Body<'a>, opts: BackendPut)
        -> BoxFuture<'a, Result<BackendInfo, Error>>;
    fn get<'a>(&'a self, key: &'a BackendKey, range: Option<ByteRange>)
        -> BoxFuture<'a, Result<(BackendInfo, BodyStream<'a>), Error>>;
    fn head<'a>(&'a self, key: &'a BackendKey) -> BoxFuture<'a, Result<BackendInfo, Error>>;
    fn delete<'a>(&'a self, key: &'a BackendKey) -> BoxFuture<'a, Result<(), Error>>;
    fn list<'a>(&'a self, query: BackendList) -> ListStream<'a>;
    fn promote<'a>(&'a self, from: &'a BackendKey, to: &'a BackendKey,
        observed: &'a Etag) -> BoxFuture<'a, Result<BackendInfo, Error>>;
}
```

- Dependência desta etapa: `sha2` (RustCrypto) para `Sha256`/`expected_digest` e para o wrapper
  quando o backend não calcula digest. Justificativa: hash forte é parte do contrato de
  integridade, não de AEAD; licença aceita pelo `deny.toml`; sem `unsafe` no nosso crate e sem
  puxar SDK/HTTP; versão fixada no lockfile e conferida por `cargo deny`/`cargo machete`. Se o
  `deny`/revisão de dependência rejeitar `sha2`, o bloco de integridade falha no boot do projeto,
  não se troca por hash caseiro.
- `StorageBackend` é **mecânico**: não decide quarentena, autorização, headers ou regra de estado;
  mapeia `BackendKey` para o meio físico. `clone`/`Arc` é do backend; a porta não exige `Clone`.
- `Capabilities.conditional_write` é contrato forte: quando `true`, `put` e `promote` do backend
  garantem a precondição atomicamente sobre o **path lógico** (ambas as áreas), não só sobre a
  chave alvo; backend que não consegue garantir isso declara `false` e `Storage` responde
  `UnsupportedCapability` para `WritePrecondition` não `Unconditional`/`promote` observado.
  `range` cobre `get` com faixa; `digest` cobre digest forte em `BackendInfo`.
- `Body` não implementa `Clone` nem `From` implícito; `Body::from_stream` é o caminho de upload em
  stream. `BodyStream`/`ListStream` são `Send` e canceláveis por drop; nenhum `collect()` no core.
- `WallClock` fica nesta porta (usado por `StorageUrls` na etapa 3); `Storage` não recebe
  `WallClock` e não chama tempo.

## 2. `Storage` e invariantes de estado

```rust
#[derive(Clone)]
pub struct Storage { /* Arc<dyn StorageBackend>, StorageLimits */ }
impl Storage {
    pub fn new(backend: Arc<dyn StorageBackend>, limits: StorageLimits) -> Self;
    pub fn capabilities(&self) -> Capabilities;
    pub fn limits(&self) -> &StorageLimits;

    pub async fn put(&self, path: ObjectPath, body: Body<'_>, opts: PutOptions)
        -> Result<ObjectInfo, Error>;
    pub async fn get(&self, path: &ObjectPath, opts: GetOptions)
        -> Result<(ObjectInfo, BodyStream<'_>), Error>;
    pub async fn head(&self, path: &ObjectPath) -> Result<ObjectInfo, Error>;
    pub async fn delete(&self, path: &ObjectPath) -> Result<(), Error>;
    pub fn list(&self, opts: ListOptions) -> ListStream<'_>;
    pub fn quarantine(&self, opts: ListOptions) -> ListStream<'_>;
    pub async fn promote(&self, path: &ObjectPath, observed: &Etag)
        -> Result<ObjectInfo, Error>;
}
```

### 2.1 Precedência e identidade

- `Storage` mapeia `ObjectPath` para duas chaves (`Quarantine`/`Ready`) no mesmo namespace lógico.
  **Quarentena sombreia ready**: quando as duas áreas têm o mesmo path, o objeto lógico está
  `Quarantined`; `head`/`get`/`list`/`quarantine` e `download_url` só veem o estado atual; não
  existe flag mutável duplicando estado. O ready anterior não é apagado por um novo `put`; ele
  fica oculto até `promote` (substitui) ou `delete` da quarentena (revela).
- `head` consulta `Quarantine` primeiro; se ausente, `Ready`; se ambos ausentes, `NotFound`. Não
  há fallback silencioso de estado; backend que devolve erro diferente de `NotFound` propaga.
- `get` é a porta confiável do servidor (scanner/root): devolve o objeto lógico atual por
  precedência, com `ObjectInfo.state`; não aplica política "só Ready" (isso é da emissão de URL
  e do handler). Com `GetOptions.range = Some`, exige `Capabilities.range`; valida faixa contra
  `size` e devolve `InvalidRange` se vazia/overflow/fora do objeto; o backend só lê o intervalo.
- `delete` remove o objeto lógico atual (quarentena se existir, senão ready), é idempotente para
  ausente (`Ok(())`) e **não** cascateia para a outra área. Remover as duas versões exige duas
  chamadas com observação de estado; o root/auditoria registra o fato. Sem `delete_all` oculto.

### 2.2 `put`

1. Calcula `effective_max = min(opts.max_size.unwrap_or(limits.max_object_size),
   limits.max_object_size)`; `max_object_size` é finito e não-zero. Opções/limites já validados
   na etapa 1; `Storage` reconfere metadata/limites antes do I/O.
2. Traduz `opts.precondition`: `Unconditional -> (None, AbsencePrecondition::None)`,
   `CreateOnly -> (None, AbsencePrecondition::BothAreas)`,
   `Match(etag) -> (Some(etag), AbsencePrecondition::None)` (no máximo um ativo no `BackendPut`;
   `QuarantineOnly` é reservado ao preparo de troca em ready). Fora de `Unconditional`, exige
   `Capabilities.conditional_write`; senão `UnsupportedCapability`.
   `Match` com path só em `Ready` devolve `StateConflict` (substituição publicada exige
   versionamento/ADR); backend que garante o contrato lógico aplica a precondição atomicamente.
3. Envolve o `Body` em wrapper de contagem/hash: conta bytes com `u64::checked_add`; ao exceder
   `effective_max`, devolve `TooLarge` e encerra o stream; no EOF confere `expected_size` e
   `expected_digest` (se o backend não tiver `digest`, o wrapper calcula SHA-256 uma vez; se o
   backend tiver, ele calcula e devolve em `BackendInfo` — evitar dupla hash no mesmo objeto).
   O backend recebe `BackendPut` com `expected_*` e só comita depois do EOF bem-sucedido.
4. Chama `backend.put(quarantine_key, wrapped_body, BackendPut { ... })`; qualquer erro,
   cancelamento ou drop do futuro deve deixar **nenhum** objeto parcial e limpar staging via
   `std::mem::DropGuard` (`dismiss` só no commit). O novo objeto nasce `Quarantined`; nenhum
   caminho de `put` grava em `Ready`.
5. Monta `ObjectInfo { path, etag, size, state: Quarantined, digest, last_modified, media_type,
   metadata }`; o `size` é o contador real (não confia em `expected_size`).

### 2.3 `promote`

- Exige `observed: &Etag`; chama `backend.promote(quarantine_key, ready_key, observed)`.
- Semântica normativa: quarentena ausente e ready com `etag == observed` → `Ok(ready)` idempotente;
  quarentena com ETag divergente → `StateConflict` sem efeito; quarentena ausente e ready
  ausente/divergente → `NotFound`/`StateConflict`; backend sem `conditional_write` →
  `UnsupportedCapability` (não finge promoção atômica). O backend move/copia por completo antes
  de tornar visível em `Ready` e não deixa cópia parcial; `Storage` devolve `ObjectInfo` com
  `state: Ready`.
- Nenhum estado `ThirdState`/`Promoting` no contrato; convergência/limpeza de resíduo é
  responsabilidade do backend (etapa 4) e observável por `quarantine`/`head`, não por flag oculta.

### 2.4 `list` e `quarantine`

- `ListOptions` explícito (`prefix`, `start_after`, `limit`); `prefix` é segment-aware (casa o
  path igual ao prefixo ou começa com `prefix + "/"`, não prefixo de string fatiado);
  `start_after` é exclusivo e lexicográfico; `limit` é `ListLimit` (1..=1000).
- `list` consulta as duas áreas em ordem lexicográfica, faz merge de streams com lookahead
  limitado (sem `collect()` ilimitado; no máximo o necessário para desempate/precedência) e
  emite **um** `ObjectInfo` por `ObjectPath`, quarentena sombreando ready; a ordem é estrita por
  `ObjectPath`. `quarantine(opts)` filtra só a área de quarentena (não é segundo estado).
- Stream termina no limite ou no fim; erro do backend vira item `Err(Error)` e encerra a stream;
  drop cancela os streams internos. O limite é teto de saída; backends devem paginar/respeitar
  `BackendList.limit` sem carregar o namespace inteiro.

## 3. `MemoryBackend` (feature `memory`)

- `BTreeMap<BackendKey, Stored>` protegido por `std::sync::RwLock` (ou equivalente sem lock
  atravessando `.await`); `Stored { bytes: Bytes, info: BackendInfo }`. `Bytes` é clonado por
  referência; `get`/range fatia sem copiar o payload; `put` lê a `Body` em chunks dentro de
  `effective_max` e produz `Bytes` imutável; `head`/`get`/`list` não copiam conteúdo.
- `Capabilities { range: true, digest: true, conditional_write: true }`; `conditional_write`
  verificado sob o mesmo lock de escrita que checa quarentena/ready e comita; `promote` sob lock
  confere `observed`, move a entrada e remove a quarentena; idempotência conforme §2.3.
- `list` usa `BTreeMap::range` com `prefix`/`start_after`/`limit`, sem varrer tudo; `get` range
  usa `checked` e devolve `InvalidRange` se fora; erros não incluem bytes/metadata/path.
- Feature `memory` opt-in (`default = []`); em teste de contrato usar `--features memory` e no
  `--no-default-features` usar fake mínimo privado de teste ou gating documentado; `Cargo.toml`
  dev-dependencies não podem vazar `memory` como dependência de biblioteca.

## 4. Testes e instrumentação da etapa

Testes nomeados (colocalizados e `tests/contract.rs`):

- `put_is_never_ready`, `put_exposes_quarantine_precedence_over_ready`,
  `get_quarantine_is_server_trusted_only` (o próprio `Storage::get` lê; a restrição de download é
  testada na etapa 3), `promote_with_observed_etag_moves_to_ready`,
  `promote_rejects_stale_etag_without_effect`, `promote_is_idempotent_for_same_etag`,
  `promote_unsupported_without_conditional_write`;
- `put_create_only_rejects_existing_in_either_area`,
  `put_match_only_applies_to_quarantine_ready_is_state_conflict`,
  `put_unconditional_overwrite_is_explicit`, `put_unsupported_conditional_write_is_error`
  (`CreateOnly`/`Match` sem capability), `put_too_large_leaves_no_object` (stream acima de
  `max_size`), `put_expected_size_mismatch_is_integrity_mismatch`,
  `put_expected_digest_mismatch_is_integrity_mismatch`, `put_cancel_cleans_staging` (drop do
  futuro antes do EOF), `put_stream_error_leaves_no_object`;
- `get_range_returns_exact_bytes`, `get_range_without_capability_is_unsupported`,
  `get_range_out_of_bounds_is_invalid_range`, `get_full_has_expected_state`;
- `delete_prefers_quarantine_and_is_idempotent`, `delete_twice_removes_both_versions`,
  `delete_absent_is_ok`;
- `list_merges_areas_with_quarantine_precedence`, `list_orders_lexicographically_and_respects_limit`,
  `list_prefix_is_segment_aware`, `list_start_after_is_exclusive`, `quarantine_lists_only_pending`,
  `list_does_not_collect_whole_namespace` (contador de heads/entradas no fake);
- `memory_backend_concurrent_put_promote` (sem lock atravessando await; sem corrupção),
  `memory_backend_conditional_write_is_atomic` (tarefas concorrentes com `CreateOnly`/`Match`);
- `storage_new_requires_explicit_args` (UI já cobre), `capabilities_are_delegated_not_inferred`;
- proveniência/erro: `error_never_contains_path_or_metadata` em todas as variantes geradas.

Instrumentação mínima (além da etapa 1): `storage.service.new`, `storage.service.capabilities`,
`storage.put`, `storage.get`, `storage.head`, `storage.delete`, `storage.list`,
`storage.quarantine`, `storage.promote` (public); `storage.put.stream_limit`, `storage.put.stage`,
`storage.get.stream`, `storage.promote.fence`, `storage.list.page` (internal). O span cobre a
operação, não cada chunk/entrada de lista; captura local prova alvo/`phase`/`outcome` e ausência
de path/metadata/bytes. `tools/check_instrumentation.sh` passa a exigir essas ops.

## 5. DoD da etapa 2

1. `MODULE.md`: `public.contracts` com portas/tipos, invariantes `storage.put.quarantine`,
   `storage.promote.observed`, `storage.limits.bounded`, `storage.capability.explicit`,
   `storage.state.precedence` etc., cada uma com `oracle`; `docs/ref/boundary-contracts.jsonl`
   derivado de `MODULE.md` com Contrato de Fronteira `boundary-contract/1`; seams
   `StorageBackend`/`WallClock` declarados com `seam` (`swap`/`fake`), dono, gatilho observado e
   ADR 0007 para a porta de persistência `StorageBackend`; `tools/check_instrumentation.sh` com
   `required_ops` desta etapa.
2. `./tools/verify.sh` verde duas vezes; `cargo test --features memory --locked` (e
   `--all-features --locked`) com todos os testes acima; `cargo test --no-default-features
   --locked` verde; `cargo clippy --all-targets --all-features --locked -- -D warnings` sem
   warnings; `tools/check_instrumentation.sh` verde; `cargo public-api`/`docs/ref/api.txt`
   atualizado.
3. Nenhum lock atravessando `.await`, nenhum `HashMap`, nenhum `unwrap`/`expect`/`panic`/índice/
   cast na biblioteca; `unsafe` proibido; `Storage::new` sem I/O; `Body` sem coleta integral.
4. **Teste de remoção:** desligar a checagem de `expected_size`/`expected_digest` torna os testes
   de integridade vermelhos; desligar a contagem de stream torna `put_too_large_leaves_no_object`
   vermelho; remover a precedência de quarentena no merge torna o teste de `list`/`head` vermelho;
   desligar `from_quarantine`/ETag no fake torna `promote_rejects_stale_etag` vermelho. Reverter.
5. `cargo test --test ui` continua verde; nenhum arquivo > 500 linhas; relatório registra comandos
   e qualquer `not_run` (ex.: feature `memory` em `--no-default-features`).
