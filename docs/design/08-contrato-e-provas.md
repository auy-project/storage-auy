# Etapa 1 — contrato, erros e provas de compilação

**Status: rascunho.** plano de implementação; não é contrato. Depende da etapa 0 (`README.md`,
`MODULE.md`, toolchain 1.100.1, `tools/verify.sh`). Entrega: tipos de domínio, erros, limites,
política de URL em forma de valor e **provas de compilação** para o que o compilador garante.
Nenhum I/O, backend ou AEAD entra nesta etapa.

## 1. Arquivos e fronteiras

```text
src/lib.rs                 # #![forbid(unsafe_code)] #![deny(missing_docs, unreachable_pub)]
src/contract.rs            # reexporta tipos; ou dividir abaixo se passar de 500 linhas
src/error.rs               # Error, codes, exit codes, Display/Debug redigidos
src/path.rs                # ObjectPath + gramática
src/meta.rs                # Etag, Sha256, MediaType, Metadata, ObjectInfo, ObjectState
src/limits.rs              # StorageLimits, ListLimit, Ttl, PublicBaseUrl, UrlPolicy/UrlPolicyParts, WritePrecondition, ByteRange
src/*.test.rs              # provas colocalizadas por comportamento
tests/ui.rs                # harness trybuild
tests/ui/fail/*.rs, .stderr
tests/ui/pass/*.rs
```

- `contract.rs` pode reexportar `path`/`meta`/`limits`; não criar pasta `api/`/`models/`.
- Nenhum tipo de contrato depende de `http`, `axum`, `router-auy`, `tokio`, `serde` (o codec
  concreto serializa em `links`, etapa 3) ou crate de criptografia. Dependências de runtime desta
  etapa: `commons-auy` (default), `bytes`, `futures-core`, `thiserror`; `thiserror` é usado com
  `#[error]` estático, sem interpolar valor não confiável.
- `#![forbid(unsafe_code)]`, `#![deny(missing_docs, unreachable_pub)]`; lints do workspace do
  template; nenhum `Default` nos tipos da §2.

## 2. Tipos e regras de construção

### 2.1 `ObjectPath`

- Newtype opaco `pub struct ObjectPath(Box<str>)` com campo privado; **sem** `From<String>`,
  `From<&str>`, `FromStr` que pule regra, `Deref`, `Default` ou construtor público de tupla.
- Gramática canônica v1: bytes ASCII; separadores `/`; cada segmento non-empty e composto só por
  `A-Z a-z 0-9 - _ .`; segmento não pode ser `.` nem `..`; sem `/` inicial/final, sem `//`, sem
  `\`, `%`, `?`, `#`, espaço, controle, NUL ou não-ASCII; máximo 512 bytes e 64 segmentos.
  Nome original/Unicode pertence a metadata/nome original do root, não ao path lógico. Extensão
  Unicode exigirá ADR (normalização NFC + regras próprias), não relaxamento silencioso.
- `ObjectPath::parse(raw: &str) -> Result<Self, Error>` valida e devolve `InvalidPath` sem ecoar
  o valor rejeitado. `as_str()` é leitura explícita; `Display` imprime o path (não é segredo), mas
  `Error`/span não o carregam. `parse` é instrumentado (`storage.object_path.parse`); laço de
  segmentos é `storage.object_path.validate` (internal) e não instrumenta por byte.

### 2.2 Tipos opacos e validados

| Tipo | Invariantes | Construtor |
|---|---|---|
| `Etag` | não vazio, tamanho máximo limitado, sem controle; opaco (não é MD5/SHA-256) | `try_new(Box<str>) -> Result` |
| `Sha256` | 64 hex minúsculos (ou representação binária fixa); sem `From<String>` | `parse_hex(&str) -> Result`; `from_bytes([u8;32])` |
| `MediaType` | `type/subtype` sintático, ASCII, limite de tamanho; não autoriza entrega | `try_new(&str) -> Result` |
| `Metadata` | `BTreeMap<String, String>` limitado por chaves/valores/total; chaves ASCII canônicas, valores sem controlo; `new(BTreeMap)` valida | `try_new(BTreeMap) -> Result` |
| `UnixTime` | segundos Unix `u64`; conversão checked para `exp` | `from_unix_seconds(u64)` |
| `ByteRange` | half-open `{ start, len }`, `len > 0`, `start.checked_add(len)` válido; `range.end()` checked | `new(start, len) -> Result`; sem `Default` |
| `ObjectState` | fechado: `Quarantined`, `Ready`; sem `Default`; `#[non_exhaustive]`? não: estado fechado no contrato, novo estado exige ADR | enum |
| `ObjectInfo` | `{ path, etag, size, state, digest: Option<Sha256>, last_modified: Option<UnixTime>, media_type: Option<MediaType>, metadata: Metadata }`; `size` conferido com backend | construído por `Storage`/backend, não pelo cliente |
| `Capabilities` | campos explícitos `range`, `digest`, `conditional_write`; sem `Default`; sem construtor posicional | literal nomeado com os três campos |
| `WritePrecondition` | escolha única fechada: `Unconditional`, `CreateOnly`, `Match(Etag)`; `#[non_exhaustive]` | variantes nomeadas; sem `Default` |

- `ObjectPath`, `Etag`, `Sha256`, `MediaType`, `Metadata`, `ByteRange`, `ListLimit`, `Ttl`,
  `PublicBaseUrl`, `StorageLimits`, `UrlPolicy`, `UrlPolicyParts`, `WritePrecondition` não têm
  `Default` nem `from_env`.
- `Metadata` mantém `BTreeMap` para ordem determinística; nunca `HashMap`. `ObjectInfo` não tem
  `Display` que despeje metadata; `Debug` redige metadata/valores sensíveis? `ObjectInfo` não tem
  segredo, mas `Debug` de `MediaType`/`Metadata` pode ser derivado (dados de domínio); `Error` e
  URLs têm regra própria.

### 2.3 Limites e política

```rust
pub struct StorageLimits { /* campos privados */ }
impl StorageLimits {
    /// todos os tetos são finitos e não-zero; max_object_size obrigatório.
    pub fn new(config: StorageLimitsInput) -> Result<Self, Error>;
    pub fn max_object_size(&self) -> u64;
    // getters de max_path_bytes, max_metadata_*, max_list_limit, max_token_bytes, ttl_max...
}

pub struct ListLimit(u16); // 1..=1000
impl ListLimit {
    pub const MAX: u16 = 1000;
    pub fn try_new(n: u16) -> Result<Self, Error>;
    pub fn get(self) -> u16;
}

pub struct Ttl(u64);       // segundos; > 0 e <= teto da política/limite
impl Ttl {
    pub fn try_new(seconds: u64) -> Result<Self, Error>;
    pub fn seconds(self) -> u64;
}

pub struct PublicBaseUrl { /* URL https validada */ }
impl PublicBaseUrl {
    pub fn parse(raw: &str) -> Result<Self, Error>;
    pub fn as_str(&self) -> &str;
}

pub struct UrlPolicyParts {
    pub upload_ttl: Ttl,
    pub download_ttl: Ttl,
    pub max_ttl: Ttl,
    pub public_base: PublicBaseUrl,
}
pub struct UrlPolicy { /* campos privados; só UrlPolicy::new constrói */ }
impl UrlPolicy {
    /// `upload_ttl`/`download_ttl` <= `max_ttl`; `max_ttl` dentro do teto do contrato.
    pub fn new(parts: UrlPolicyParts) -> Result<Self, Error>;
}

#[non_exhaustive]
pub enum WritePrecondition { Unconditional, CreateOnly, Match(Etag) }
```

- `StorageLimitsInput` é struct de entrada explícita (campos obrigatórios, sem `Default`); o
  construtor rejeita zero, teto invertido (`opção > global`), path/metadata/token/list acima do
  máximo canônico do contrato e devolve `ConfigInvalid` com nome de campo estável, nunca valor.
- `PublicBaseUrl` exige `https`, sem userinfo/query/fragment; path base normalizado com `/`
  final; sem `http://` nem fallback. Loopback de desenvolvimento usa HTTPS de teste no root; não
  há exceção silenciosa no parser.
- `UrlPolicyParts` é struct nomeada de campos públicos obrigatórios, sem `Default`; evita três
  `Ttl` posicionais trocáveis. `UrlPolicy` tem campos privados: literal externo é E0451; só
  `UrlPolicy::new(parts)` valida `upload_ttl`/`download_ttl <= max_ttl` e o teto do contrato.
  Não existe `UrlPolicy::default`; o root escolhe TTLs compatíveis com `StorageLimits`.
- `PutOptions`, `ListOptions`, `GetOptions` são structs de campos públicos explícitos, sem
  `Default`; `PutOptions.precondition: WritePrecondition` é escolha única (sem `if_match` +
  `if_none_match`), `GetOptions::full()` é construtor nomeado explícito (`range: None`),
  `ListOptions` exige `ListLimit` e `PutOptions` exige `Metadata`/`precondition` (não há
  `..Default::default()`). `UploadOptions`/`UploadPrecondition` (etapa 3) são tipo separado
  sem `Match(Etag)`.
- `ListOptions.prefix`/`start_after` usam `ObjectPath`; `limit` é `ListLimit`.
- Configs de mundo (`DiskConfig`, `S3Config`, `EncryptedConfig`, `DigestConfig`): campos nomeados
  públicos sem `Default` quando não há invariante entre campos; campos privados + construtor
  validado quando há invariante/valor privilegiado. Nunca construtor posicional com `bool`/`u64`/
  `Ttl` repetidos; validação dinâmica acontece em `open`/`connect`/`new` e devolve `Error`.
- `ObjectInfo` é DTO de leitura; nenhuma API o aceita como autoridade, então não é selado na v1
  (fabricá-lo não atravessa a fronteira de segurança); `ObjectState` continua enum fechado.

## 3. `Error`: código, exit, retry e redação

`enum Error` `#[non_exhaustive]`, `Send + Sync + 'static`, `thiserror`; **sem path, token, URL,
credencial, chave ou mensagem de backend** em `Display`/`Debug`/`hint`/`reproduce`; `source`
encadeado quando existir causa. `#[error("...")]` sempre estático. Constantes de código validadas
com `commons_auy::diagnostic::Code::try_new` em teste. `const _: () = assert!(size_of::<Error>()
<= 128);` no módulo; construtores de erro `#[cold]`/`#[inline(never)]`.

| Variante | `code` | Exit | `retryable` | Quando |
|---|---|---|---|---|
| `InvalidPath` | `storage.invalid_path` | 2 | não | `ObjectPath` inválido/limite |
| `NotFound` | `storage.not_found` | 3 | não | `head`/`get`/`promote` de path ausente |
| `StateConflict` | `storage.state_conflict` | 4 | não | `promote` fora de quarentena/ETag divergente |
| `PreconditionFailed` | `storage.precondition_failed` | 4 | não | `WritePrecondition::Match` divergiu ou `CreateOnly` colidiu |
| `InvalidRange` | `storage.invalid_range` | 2 | não | `ByteRange` inválido/fora do objeto |
| `TooLarge` | `storage.too_large` | 2 | não | stream excedeu `max_size`/limite |
| `IntegrityMismatch` | `storage.integrity_mismatch` | 4 | não | `expected_size`/`expected_digest` divergiu |
| `UnsupportedCapability` | `storage.unsupported` | 7 | não | backend não suporta `WritePrecondition` não `Unconditional`/`range`/`digest` |
| `ConfigInvalid` | `storage.config_invalid` | 7 | não | limite/política/base inválidos no boot |
| `Io` | `storage.io` | 5 | não | falha de backend com `source`; sem path |
| `Timeout` | `storage.timeout` | 6 | **sim** | deadline do backend; único retryable |
| `TokenInvalid` | `storage.token_invalid` | 2 | não | AEAD/encoding/claims inválidos |
| `TokenExpired` | `storage.token_expired` | 2 | não | `now >= exp` |
| `WrongOperation` | `storage.wrong_operation` | 2 | não | token de upload em GET/HEAD ou vice-versa |

- `exit_code()` devolve os valores acima; `retryable()` só `Timeout`; `reproduce()` devolve um
  comando existente no crate (`cargo test -p storage-auy --test contract` ou teste nomeado
  estável) sem valor dinâmico; `hint()` é uma linha estática sem repetir entrada/segredo. O
  adaptador HTTP/CLI converte para `Diagnostic`; o erro de biblioteca não carrega `Diagnostic`
  obrigatoriamente.
- Variantes com source: `Io { source: Box<dyn std::error::Error + Send + Sync> }` (ou `thiserror`
  equivalente); nenhum `unwrap` ao criar source. `Display` de `Error` não formata o `source` se
  ele puder conter path/credencial; `Debug` de `Error` não despeja bytes. Testes cobrem redação.

## 4. `tests/ui` — garantias de compilação

Harness `tests/ui.rs` com `trybuild` (`dev-dependencies`, versão compatível com Rust 1.100.1):

```rust
#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass/*.rs");
    t.compile_fail("tests/ui/fail/*.rs");
}
```

Cada fixture `fail` tem `// invariant: ...` e `// expected: ...`; `.stderr` é gerado com
`TRYBUILD=overwrite cargo test --test ui` **somente** após mudança intencional de API e revisado.
Rodar com `--all-features` e `--no-default-features`.

| Fixture (`tests/ui/fail/`) | Código testado | Invariante | Resultado esperado (texto revisado no `.stderr`) |
|---|---|---|---|
| `object_path_no_string_constructor.rs` | `fn take(_: ObjectPath) {}` chamando com `String` via `From` inexistente | `storage.path.single_identity` | E0277: `ObjectPath: From<String>` não satisfeito |
| `object_path_private_constructor.rs` | `ObjectPath(Box::from("a/b"))` externo | `storage.path.single_identity` | E0423: campo/tupla privada; não constrói sem `parse` |
| `upload_url_not_download.rs` | `fn f(u: UploadUrl) -> DownloadUrl { u }` | `storage.token.op_typed` | E0308: tipos distintos |
| `download_url_not_upload.rs` | `fn f(d: DownloadUrl) -> UploadUrl { d }` | `storage.token.op_typed` | E0308: tipos distintos |
| `defaults_are_not_impl.rs` | `fn need<T: Default>() {}` para `StorageLimits`, `PutOptions`, `ListOptions`, `GetOptions`, `ListLimit`, `Ttl`, `PublicBaseUrl`, `UrlPolicy`, `UrlPolicyParts`, `WritePrecondition`, `Capabilities`, `ObjectState`, `Metadata` | `storage.config.explicit` | E0277 para cada tipo sem `Default` |
| `storage_new_requires_limits.rs` | `fn f(b: Arc<dyn StorageBackend>) { let _ = Storage::new(b); }` | `storage.service.explicit_args` | E0061: aridade errada; `limits` obrigatório |
| `error_non_exhaustive.rs` | match externo sem `_` sobre `Error` | `storage.error.non_exhaustive` | E0004: `Error` não exaustivo exige braço `_` |
| `url_policy_literal_is_private.rs` | literal `UrlPolicy { ... }` externo | `storage.config.explicit` | E0451: campo privado; só `UrlPolicy::new(parts)` |
| `url_policy_parts_missing_field.rs` | `UrlPolicyParts` sem `max_ttl` | `storage.config.explicit` | E0063: campo `max_ttl` ausente |
| `policy_requires_new.rs` | `UrlPolicy::new(upload_ttl, ...)` com aridade errada | `storage.config.explicit` | E0061: exige `UrlPolicyParts`; sem `Default`/`from_env` |
| `put_options_missing_precondition.rs` | `PutOptions` sem `precondition` | `storage.config.explicit` | E0063: campo `precondition` ausente |
| `put_options_old_conditional_flags.rs` | `PutOptions` com `if_match` + `if_none_match` | `storage.config.explicit` | E0560: campos antigos não existem |
| `storage_limits_input_missing_field.rs` | `StorageLimitsInput` sem um teto | `storage.config.explicit` | E0063: campo obrigatório ausente |
| `capabilities_missing_field.rs` | `Capabilities` literal sem `conditional_write` | `storage.config.explicit` | E0063: campo ausente |

- `tests/ui/pass/minimal.rs` usa `ObjectPath::parse`, `StorageLimits::new` (input explícito),
  `UrlPolicy::new(UrlPolicyParts { ... })`, `GetOptions::full()`, literal completo de
  `PutOptions` (`precondition: WritePrecondition::Unconditional`), `ListOptions` e
  `Capabilities { range, digest, conditional_write }`; compila sem `unwrap` e prova `bad`/`good`.
- `StorageUrls::new`/`verify_*`/`UploadOptions` recebem fixtures próprios na etapa 3:
  `storage_urls_missing_policy.rs` (E0061), `upload_options_missing_precondition.rs` (E0063),
  `upload_url_does_not_accept_put_options.rs` (E0308), `upload_claims_not_download.rs` (E0308)
  e `url_no_from_string.rs` (E0277); `UploadOptions`/`UploadPrecondition` sem `Default` entram em
  `defaults_are_not_impl_urls.rs` ou no mesmo `defaults_are_not_impl.rs` quando a etapa 3 chegar.
- Fixtures de features opcionais ficam em `tests/ui_digest.rs`/equivalentes, atrás da feature.
- **`forbid(unsafe_code)` não é provado por `trybuild` externo** (o lint é do crate, não do fixture):
  prova-se por `cargo check` com mutação temporária (`unsafe {}` em `src/lib.rs` deve falhar);
  reverter e registrar no relatório. O mesmo vale para o orçamento `const` de `Error`.
- Entrada dinâmica (path inválido, token expirado, stream grande) é runtime; ver §5. Não se afirma
  "erro de compilação" para o que depende de dado.

## 5. Testes runtime e instrumentação da etapa

Testes colocalizados nomeados pelo comportamento (`src/path.test.rs`, `src/limits.test.rs`,
`src/error.test.rs`; integração `tests/contract.rs`):

- `path_parse_rejects_traversal` (`../x`, `/abs`, `a//b`, `a\0b`, `a/%2e`, segmento `.`/`..`,
  acima de 512 bytes/64 segmentos) e `path_parse_accepts_canonical`;
- `metadata_rejects_control_and_overflow`, `media_type_rejects_non_syntactic`,
  `byte_range_rejects_empty_and_overflow`, `limits_reject_zero_and_inverted`,
  `public_base_requires_https_and_no_userinfo_query_fragment`, `ttl_rejects_zero_and_above_max`,
  `url_policy_rejects_ttl_above_max` (os tipos `Ttl`/`PublicBaseUrl`/`UrlPolicy` são fechados
  nesta etapa; a etapa 3 só implementa `StorageUrls`/codec);
- `error_codes_are_valid_diagnostic_codes` (todo `code()` passa em `Code::try_new`),
  `error_exit_codes_are_canonical`, `error_only_timeout_is_retryable`,
  `error_display_debug_hide_seed_values`, `error_reproduce_commands_exist` (comando estático
  verificado contra `Cargo.toml`/tests), `error_size_budget_holds`;
- `error_non_exhaustive` via UI + `#[non_exhaustive]` atributo presente;
- mutation proof `error_size_budget_breach_fails_compile`: baixar o limite para `0` e exigir
  `cargo check` falhar; reverter;
- `freeze_contract_layout`: `size_of`/`align_of` de tipos públicos pequenos? Só se usado para
  orçamento; não congelar layout ABI (Rust não garante); preferir `size_of::<Error>() <= 128`.
- `freeze_path_canonical`: `ObjectPath::parse` não normaliza; rejeita em vez de alterar; não
  aceita Unicode até ADR.

Instrumentação mínima (já nesta etapa):
`storage.object_path.parse` (public), `storage.object_path.validate` (internal),
`storage.media_type.try_new` (public), `storage.metadata.validate` (internal),
`storage.limits.new` (public), `storage.urls.policy_validate` (internal, se aplicável). O
`tools/check_instrumentation.sh` usa sua lista `required_ops` (lista não vazia) e falha se faltar
op/alvo; captura local em teste prova alvo `auy-storage` vs `auy-storage.internal`, `phase`,
`outcome`, e ausência de argumentos/path nos campos.

## 6. DoD da etapa 1

1. `MODULE.md` atualizado: todos os campos obrigatórios, `adoption: critical`, `public.contracts`
   com os tipos desta etapa e invariantes com `id`/`rule`/`test`/`oracle`/`counterexample`;
   `tests/` e `docs/ref/boundary-contracts.jsonl` derivado com um Contrato de Fronteira
   `boundary-contract/1` para cada operação pública e invariante nomeada (`schema`, `unit`, `id`,
   `claim`, `form`, `limits`, `witness`, `counterexample`, `counterexample_kind`, `oracle`,
   `ceiling`, `adr`, `revalidate_at`); `tools/check_instrumentation.sh` com `required_ops` desta
   etapa; seams ainda sem implementação concreta; ADR 0000 presente e ADRs 0001/0007 previstas
   para as etapas 3 e 2, referenciadas no plano e em `MODULE.md` conforme o campo `seam`.
2. `./tools/verify.sh` verde **duas vezes seguidas**; `cargo test --test ui --all-features
   --locked` e `--no-default-features --locked` verdes; `tools/check_instrumentation.sh` verde
   com lista não vazia; `cargo public-api`/`docs/ref/api.txt` atualizado.
3. Fixtures `fail` falham pelo motivo esperado e `.stderr` foi revisado sob `1.100.1`; `pass`
   compila; mutações de `unsafe` e `size_of::<Error>()` falham o compilador e foram revertidas.
4. Nenhum `Default`, `from_env`, `SystemTime::now`, `Instant::now`, `std::env`, `HashMap` ou
   `unsafe` no código de biblioteca (verificado por grep/teste de lints e clippy).
5. **Teste de remoção:** desligar a validação de `..` muda `path_parse_rejects_traversal` para
   vermelho; remover `#[non_exhaustive]` de `Error` muda `error_non_exhaustive` para vermelho;
   desligar a macro de `ObjectPath::parse` muda a captura/`check_instrumentation.sh`. Reverter.
6. Arquivos ≤ 500 linhas; `docs/README.md` e links atualizados; nenhum segredo/fixture com path
   real de máquina.
