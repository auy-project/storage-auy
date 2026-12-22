# Etapa 3 — URLs assinadas, AEAD e `TokenCodec`

**Status: rascunho.** plano de implementação; não é contrato. Depende das etapas 1–2. Entrega:
`StorageUrls`, `UploadUrl`/`DownloadUrl`, claims tipadas, a porta `TokenCodec` (terceira costura,
ADR no mesmo diff) e o codec AEAD concreto atrás da feature `links`. A crate não expõe handler
HTTP; o root/router valida tokens e monta respostas.

## 1. Superfície e tipos

Arquivos: `src/urls.rs` (`StorageUrls`, `UploadOptions`/`UploadPrecondition`, `UrlPolicy`/`UrlPolicyParts`, claims, URL types), `src/token.rs` (porta
`TokenCodec`/`TokenClaims`/`TokenOp`), `src/links.rs` (codec concreto, feature `links`),
`src/*.test.rs`, `tests/urls.rs`, `tests/ui/fail/*`. `Storage` precisa expor leitura de limites
(`Storage::limits(&self) -> &StorageLimits`) para `StorageUrls` validar tetos sem duplicar
configuração.

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenOp { Put, Read }

#[non_exhaustive]
pub enum UploadPrecondition { Unconditional, CreateOnly }

pub struct UploadOptions {
    pub media_type: Option<MediaType>,
    pub metadata: Metadata,
    pub max_size: Option<u64>,
    pub precondition: UploadPrecondition,
    pub expected_size: Option<u64>,
    pub expected_digest: Option<Sha256>,
}

/// Claims seladas pelo codec; `TokenCodec` é público porque o fake de teste é injetado pelo root.
pub struct TokenClaims {
    pub v: u8,                    // versão do formato; 1
    pub op: TokenOp,
    pub path: ObjectPath,
    pub exp: UnixTime,
    pub max_size: Option<u64>,
    pub media_type: Option<MediaType>,
    pub metadata: Option<Metadata>,
    pub precondition: UploadPrecondition, // Read usa Unconditional
    pub expected_size: Option<u64>,
    pub expected_digest: Option<Sha256>,
}

pub trait TokenCodec: Send + Sync {
    fn seal(&self, claims: &TokenClaims) -> Result<String, Error>;
    fn open(&self, token: &str) -> Result<TokenClaims, Error>;
}

pub struct UploadUrl(String);       // opaca; Debug/Display redigidos; sem From/Deref
pub struct DownloadUrl(String);     // tipo distinto; sem conversão para UploadUrl
impl UploadUrl { pub fn as_str(&self) -> &str; pub fn into_string(self) -> String; }
impl DownloadUrl { pub fn as_str(&self) -> &str; pub fn into_string(self) -> String; }

pub struct UploadClaims { /* campos privados: path, exp, max_size, media_type, metadata,
                             precondition, expected_size, expected_digest */ }
pub struct DownloadClaims { /* campos privados: path, exp */ }
// Accessors somente-leitura; Debug redigido (path/metadata não aparecem).
```

- `TokenClaims` é o contrato da porta; `StorageUrls` converte para `UploadClaims`/`DownloadClaims`
  depois de validar `op`/tempo/limites. O root nunca recebe `TokenClaims` genérico para trocar a
  operação; `UploadClaims` e `DownloadClaims` são tipos distintos (fixture UI
  `upload_claims_not_download.rs`).
- `UploadUrl`/`DownloadUrl` carregam a URL absoluta `PublicBaseUrl + token` (base validada com `/`
  final; ex.: `https://media.example/_storage/`). `Debug`/`Display` mostram
  `<redacted:upload-url>`/`<redacted:download-url>`; `as_str`/`into_string` são o único acesso
  explícito para envio. Sem `Serialize`/`From<String>`/`Deref`.
- `StorageUrls::new(storage: Storage, clock: Arc<dyn WallClock>, codec: Arc<dyn TokenCodec>,
  policy: UrlPolicy) -> Self`; não lê ambiente, não instala subscriber, não escolhe chave.

## 2. Emissão e verificação

```rust
impl StorageUrls {
    pub fn upload_url(&self, path: ObjectPath, opts: UploadOptions) -> Result<UploadUrl, Error>;
    pub async fn download_url(&self, path: &ObjectPath) -> Result<DownloadUrl, Error>;
    pub fn verify_upload(&self, token: &str) -> Result<UploadClaims, Error>;
    pub fn verify_download(&self, token: &str) -> Result<DownloadClaims, Error>;
}
```

### 2.1 `upload_url` (síncrono, sem I/O)

1. `opts.precondition` é `UploadPrecondition` (`Unconditional`/`CreateOnly`); o tipo não representa
   `Match(Etag)`, então `StorageUrls::upload_url` não aceita `PutOptions` (`E0308` no fixture
   `upload_url_does_not_accept_put_options.rs`). `CreateOnly` só se aplica ao path escolhido pelo
   servidor; substituição publicada/ETag fica no root autenticado.
2. `max_size` efetivo = `min(opts.max_size.unwrap_or(limits.max_object_size),
   limits.max_object_size)`; sempre finito e colocado em `TokenClaims.max_size = Some(...)`
   (não existe "sem limite" no token). Se `expected_size`/Metadata/media excederem limites,
   devolve `TooLarge`/`InvalidPath`/`ConfigInvalid` conforme a etapa 1, sem selar.
3. `now = clock.now_unix()?`; `exp = now.checked_add(policy.upload_ttl.seconds())` com `exp <=
   now + policy.max_ttl.seconds()` (policy já validou); overflow vira `ConfigInvalid`.
4. Monta `TokenClaims { v: 1, op: Put, path, exp, max_size: Some(effective), media_type: ...,
   metadata: ..., precondition: opts.precondition, expected_size, expected_digest }`; chama
   `codec.seal(&claims)?`; verifica `token.len() <= limits.max_token_bytes` (se exceder:
   `TooLarge`); compõe `PublicBaseUrl` + token. Não chama `Storage::head`/`put`; a checagem de
   existência é feita pelo handler/`Storage::put` com `CreateOnly` ou pela escolha de path novo.
5. `upload_url` não é `async`: não há await/alocação de futuro; o único custo é relógio + codec.

### 2.2 `download_url` (assíncrono)

- Chama `storage.head(path)`; se `NotFound` ou `state != Ready` devolve `NotFound` (não revela
  quarentena na emissão; o handler responde 404 genérico). Se `Ready`, `exp = now +
  policy.download_ttl.seconds()`; selar `TokenClaims { v: 1, op: Read, path, exp, ... None }`;
  compor `PublicBaseUrl + token`. `download_url` não chama `get` nem lê bytes; a rechecagem de
  `Ready` no momento do `GET`/`HEAD` é do handler (etapa 5), com corrida resolvida por `Storage::get`/
  `get` state check.

### 2.3 `verify_upload`/`verify_download` (sem I/O)

- Antes do codec: `token.len() <= limits.max_token_bytes`; senão `TokenInvalid` sem chamar
  decodificador. Depois: `codec.open(token)?` mapeia falha de AEAD/encoding/claims para
  `TokenInvalid` (mensagem genérica, sem eco do token).
- Confere `v == 1`, `op` esperado (`WrongOperation` se outro), `exp`: `now = clock.now_unix()?`;
  `now >= exp` → `TokenExpired` (borda exata expirada); `exp` acima de `now + policy.max_ttl`
  ou no passado → `TokenExpired`/`TokenInvalid` conforme caso; path recomprovado por
  `ObjectPath::parse(claims.path.as_str())`/tipo já validado; `max_size` do upload `<=
  limits.max_object_size` e finito; metadata/media/expected dentro dos limites. Nunca chamam
  `Storage::head`/`get`/`put`; teste com backend que falha se chamado.
- `UploadClaims`/`DownloadClaims` expõem getters; `Debug` redige path/metadata/token (não são
  carregados em span/erro). O root usa `UploadClaims` para montar `PutOptions`/`Storage::put`
  (mapeando `UploadPrecondition` para `WritePrecondition`) e `DownloadClaims` para decidir
  rota/headers, rechecando `Ready` via `Storage::head`.

## 3. Codec concreto e criptografia (ADR 0001)

**ADR obrigatória no mesmo diff:** `docs/adr/0001-token-codec-costura-e-aead.md` (terceira costura
pública `fake|swap`, decisão de AEAD/formato/rotação e alternativas). Decisão da v1:

- Algoritmo: **XChaCha20-Poly1305** (`chacha20poly1305`, RustCrypto) com chave de 32 bytes,
  nonce aleatório de 24 bytes preenchido por `getrandom::fill` no adaptador/world; AAD fixo
  `"storage.token.v1"` (inclui versão; se `kid`/ambiente mudarem, AAD ou envelope carregam a
  versão). Chave/nonce nunca em `Debug`; chave zeroizada no `Drop` via `zeroize`.
- Envelope do token: `base64url_no_pad(version(1 byte) || kid(1 byte) || nonce(24) || ciphertext ||
  tag(16))`; tamanho máximo absoluto do codec 8192 bytes, além do teto de `StorageLimits`.
  `base64` com decodificação estrita (sem padding/whitespace; rejeita não canônico); qualquer
  truncamento/trailing bytes/versão desconhecida → `TokenInvalid` genérico.
- Payload: DTO interno `WireClaims` serializado com `serde` + `postcard` (determinístico,
  compacto, `from_bytes` estrito sem trailing); `links` é a única feature que depende de
  `serde`/`postcard`/`base64`/`chacha20poly1305`/`getrandom`/`zeroize`; o núcleo não importa
  nenhum deles. Strings/metadata são limitadas antes de alocar; token limitado antes de decodificar.
- Chaves/rotação: `SigningKey` opaco (32 bytes, `Debug` redigido, zeroize); `Keyring` com chave
  ativa `(kid 1..=255)` e até 4 chaves anteriores para aceitar links ainda dentro do TTL máximo;
  selagem usa a ativa, abertura tenta `kid` conhecido; `kid` desconhecido/chave ausente →
  `TokenInvalid`. Chave nunca vem de `std::env` nem de `Default`; construção explícita no root
  (`AeadTokenCodec::new(keyring)?`).
- Encoding/decodificação manual? **Não**: usar `postcard`/`serde` atrás de `WireClaims` reduz
  parser próprio; a superfície pública não deriva `Serialize`/`Deserialize`. Testes incluem
  roundtrip de todos os campos, trailing bytes, versão errada, kid errado, tag adulterada,
  tamanho acima do limite e `Debug` redigido.
- Fake determinístico de teste (`FakeTokenCodec` em `tests/common`, não público no crate): formato
  previsível, sem criptografia, usado para clock/claims/I/O; testes de AEAD usam o codec `links`
  com nonce injetado apenas em unidade interna (não vira costura pública).

Dependências justificadas (`links`): `chacha20poly1305` (AEAD auditável, sem `unsafe` no nosso
crate), `getrandom` (entropia do sistema no mundo), `base64`, `serde`+`postcard` (encoding
determinístico), `zeroize` (limpeza de chave). Licenças no `deny.toml`; qualquer troca de
algoritmo/feature exige ADR e vetores de teste.

## 4. Segurança, testes e instrumentação

Testes nomeados (`tests/urls.rs`, `src/urls.test.rs`, `src/links.test.rs`):

- `upload_url_claims_roundtrip_all_fields`, `upload_url_has_no_path_substring_in_token`,
  `upload_url_does_not_call_storage` (fake que falha em head/put),
  `upload_url_create_only_roundtrip`, `upload_url_unconditional_roundtrip`,
  `upload_url_clamps_max_size_to_global_limit`, `upload_url_rejects_token_over_limit`;
- `verify_upload_wrong_op_is_wrong_operation`, `verify_download_wrong_op_is_wrong_operation`,
  `verify_expired_at_exact_exp_is_token_expired`, `verify_one_second_before_exp_ok`,
  `verify_tampered_token_is_token_invalid_all_bit_flips` (amostra determinística de posições/
  header/tag), `verify_token_over_max_length_does_not_invoke_codec`,
  `verify_does_not_call_storage`;
- `download_url_only_ready`, `download_url_quarantined_is_not_found`,
  `download_url_absent_is_not_found`;
- `aead_seal_open_roundtrip`, `aead_two_seals_have_distinct_tokens`,
  `aead_rejects_wrong_aad_version_and_kid`, `aead_rejects_truncated_and_trailing`,
  `aead_keyring_accepts_previous_and_rejects_unknown_kid`, `aead_debug_hides_key_and_token`;
- `upload_url_debug_display_redacted`, `download_url_debug_display_redacted`,
  `claims_debug_redacts_path_and_metadata`, `error_never_contains_token_or_path`;
- `wall_clock_before_epoch_is_error_no_default`, `exp_overflow_is_config_invalid`;
- instrumentation: `storage.urls.new`, `storage.urls.upload_url`, `storage.urls.download_url`,
  `storage.urls.verify_upload`, `storage.urls.verify_download` (public);
  `storage.urls.policy_validate`, `storage.crypto.seal`, `storage.crypto.open` (internal). Sem
  token/path/metadata/claims em span/erro/evento; captura prova apenas `op`/`phase`/`outcome`.

UI desta etapa: `tests/ui/fail/policy_requires_new.rs` (`UrlPolicy::new` com aridade errada,
`StorageUrls::new` sem o quarto argumento/policy e `StorageUrls::from_env` inexistente),
`upload_options_missing_precondition.rs` (`UploadOptions` sem `precondition` → E0063),
`upload_url_does_not_accept_put_options.rs` (`StorageUrls::upload_url` com `PutOptions` →
E0308), `upload_claims_not_download.rs` (`fn f(c: UploadClaims) -> DownloadClaims { c }` →
E0308) e `url_no_from_string.rs` (`UploadUrl::from(String::from("x"))` → E0277);
`tests/ui/pass/url_minimal.rs` usa `UrlPolicy::new(UrlPolicyParts { ... })`, `UploadOptions`,
fake codec e `StorageUrls::new` com todos os argumentos. Os `Default` de
`Ttl`/`PublicBaseUrl`/`UrlPolicy`/`UrlPolicyParts`/`UploadOptions`/`UploadPrecondition` entram
em `defaults_are_not_impl.rs` ou `defaults_are_not_impl_urls.rs`.

## 5. DoD da etapa 3

1. ADR 0001 anexada com decisão/alternativas/consequências/não provado (formato de token, AEAD,
   rotação, nonce, limites, terceira costura com `seam`/dono/gatilho); `MODULE.md` atualizado com
   seams, `public.contracts` dos tipos/URLs/claims e invariantes `storage.token.opaque`,
   `storage.token.op_typed`, `storage.capability.explicit`, cada uma com `oracle`;
   `docs/ref/boundary-contracts.jsonl` derivado com Contrato de Fronteira `boundary-contract/1`.
2. `./tools/verify.sh` verde duas vezes; `cargo test --features links --locked` (e `--all-features
   --locked`) com testes de AEAD/rotação/redação; `cargo test --no-default-features --locked`
   verde; UI all/no-default --locked verde; `tools/check_instrumentation.sh` verde;
   `cargo public-api`/`docs/ref/api.txt` atualizado.
3. Nenhum segredo/chave/token em `Debug`/`Display`/erro/span/golden; `StorageUrls` não lê
   ambiente, não chama `SystemTime::now`, não usa `std::env`; código de biblioteca sem `unsafe`.
4. **Teste de remoção:** desligar a checagem `op` no `verify_*` deve tornar
   `verify_*_wrong_op_is_wrong_operation` vermelho; desligar a checagem de `exp` torna os testes
   de expiração vermelhos; remover o redacted `Debug` torna os testes de redação vermelhos;
   remover o limite de token torna `verify_token_over_max_length...` vermelho; remover a conversão
   `UploadPrecondition -> WritePrecondition` ou a checagem de capability torna
   `put_unsupported_conditional_write_is_error` vermelho. Reverter.
5. `cargo deny`/`machete` sem novos problemas; licenças/feature `links` documentadas; nenhum
   arquivo > 500 linhas; relatório registra qualquer `not_run`.
