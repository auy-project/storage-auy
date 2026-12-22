# storage-auy — desenho da superfície

**Status: rascunho.** rascunho de desenho para decisão; não é `MODULE.md`, contrato congelado nem
autorização de implementação.
Base: `local://paste-1.md` e `local://paste-2.md`, confrontados com o manifesto MAIA, os
guidelines do workspace, o desenho de arquivos de usuário do root
(`_NOTES/docs/design/06-arquivos-de-usuario.md`) e o inventário de referências
([`../ref/referencias-inventario.md`](../ref/referencias-inventario.md)).
**Adendos:** web e entrega em [`01-web.md`](01-web.md); router `0.3.0` em
[`02-router-0.3.0.md`](02-router-0.3.0.md); agentes e protocolos em
[`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md); padrões, instrumentação e
`commons-auy` em [`04-padroes-e-commons.md`](04-padroes-e-commons.md).

## 0. Veredito

A superfície recomendada é a **paste-1 reduzida e corrigida**, com três ajustes estruturais:

1. **`Storage` é o serviço/fachada de entrada; o trait de baixo nível é `StorageBackend`.**
   `Disk` e `S3` implementam só I/O mecânico. Regra de quarentena, limite, ETag e validação de
   path ficam em um lugar só, não duplicadas em cada adaptador.
2. **URL assinada é opaca de verdade.** Token selado com AEAD (não `base64url(payload).hmac`),
   vinculado a operação, path, expiração e `max_size`; um endpoint, método HTTP seleciona a
   operação. Sem `admin = true` em token de cliente.
3. **O caminho de bytes do scanner é a porta `Storage`, não um token de administrador.**
   Quarentena é um namespace físico; `promote(path, etag)` é a única transição para `Ready` e
   exige o ETag observado pelo scanner (fencing contra troca de arquivo entre varredura e
   promoção).

Da paste-2 entram a disciplina de URL como contrato de transferência, os erros nomeados e a
validação de configuração no boot. Ficam de fora `Target`, `FileId`, `create/update/commit/open`,
tickets, `storage://` e `LocalStorage` (§2).

## 1. O que veio da paste-1 e o que veio da paste-2

| Decisão | Paste-1 | Paste-2 | Recomendação |
|---|---|---|---|
| Identidade | `Path` como chave única | `FileId` + `Path` | **`ObjectPath` como identidade única**; sem `FileId` exposto |
| Backend | Resolvido na config, cliente vê uma URL | `Target` obrigatório em `create/update` | **Backend injetado no composition root**; sem `Target` na operação |
| Verbos | `put/get/head/delete/list` + `quarantine/promote` | `create/update/commit/open` + tickets | **Os 5 verbos + ciclo de vida**; sem `commit`/ticket |
| Forma do trait | `Storage` trait implementado por backend | `Storage` struct + tickets | **`Storage` struct sobre a porta `StorageBackend`** |
| URL | `upload_url`/`download_url`, um endpoint, método decide | `UploadTicket`/`DownloadTicket` | **URL assinada por operação, um endpoint** |
| Token | `base64url(payload).hmac` com path legível e sem `op` | `base64url(payload).hmac` com id/path/target/op | **Token opaco com AEAD, vinculado a `op`/path/exp/limite** |
| LocalStorage | não existe | `Target::LocalStorage` + `storage://` | **Fora do contrato de servidor**; outro contexto de confiança |
| Escrita | `PUT` completo em um request | `PUT` + `commit` idempotente | **Um request = uma operação completa** |
| Quarentena | `put` → `Quarantined`, `promote` → `Ready` | idem, com `Pending` no S3 | **Quarantined/Ready por namespace; sem `Pending`** |
| Config | `Storage::new(config)` com `.env` | `Config::from_env()` na lib | **Config tipada injetada pelo root; sem `env` na lib** |
| Rota HTTP | `storage.router("/_storage")` | `router` ou `handle_http` | **Token/handler no adaptador HTTP; entrega final via `router-auy`** |

## 2. Por que descartar `Target` e `LocalStorage`

- **`Target::LocalStorage` não pertence a este contrato.** `localStorage` do navegador é dado de
  cliente, sem autoridade de servidor, sem quarentena nem verificação de malware. Colocá-lo em
  `Storage` misturaria dois modelos de confiança e obrigaria `wasm32` a carregar o servidor, ou
  o contrário. Se houver persistência local no browser, ela é outro módulo/adaptador de cliente,
  depois de ADR própria.
- **`Target` obrigatório devolve ao chamador uma escolha que pertence ao composition root.**
  O backend (disco/S3) é decidido na configuração de implantação, não em cada `put`. Configuração
  ausente ou inválida deve falhar no boot, não em cada requisição, e o contrato não precisa de
  `TargetUnavailable`/`SchemeNotSupported` em operações normais.
- **`FileId` e `commit` são o custo de um upload direto que ainda não existe.** A paste-2 mantém
  `commit` "por uniformidade" mesmo sendo no-op em disco/browser e duplicando estados
  (`Pending`, `UploadNotObserved`). Para o modelo proxy da paste-1, um `PUT` completo já grava e
  deixa `Quarantined` no mesmo request. Upload direto para S3 (307) pode ser adicionado depois
  como capacidade nomeada, com observação/commit e ADR; não deve contaminar o núcleo agora.
- **`storage://` no código compartilhado** é vazamento de contexto: o mesmo tipo passa a aceitar
  esquema que só faz sentido em `wasm32`. E14/E15 dos guidelines: a superfície não expõe o
  mecanismo do adaptador nem esconde autoridade.

## 3. Superfície recomendada

### 3.1 Identidade e estado

```rust
/// Chave lógica relativa, validada. Não é `std::path::Path`, não é URL, não é caminho livre.
pub struct ObjectPath(Box<str>);

impl ObjectPath {
    /// `a/b/c.png`; sem barra inicial/final, sem `.`/`..`, sem segmento vazio,
    /// sem controle/`\`, ASCII seguro por segmento, limites de tamanho.
    pub fn parse(raw: &str) -> Result<Self, Error>;
    pub fn as_str(&self) -> &str;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ObjectState {
    Quarantined,
    Ready,
}

/// ETag opaco do backend (não é sinônimo de MD5 nem de sha256).
pub struct Etag(Box<str>);

pub struct ObjectInfo {
    pub path: ObjectPath,
    pub etag: Etag,
    pub size: u64,
    pub state: ObjectState,
    /// Presente quando o backend observa/calcula o conteúdo; base de `Repr-Digest`.
    pub digest: Option<Sha256>,
    /// Última modificação observável; base de `Last-Modified`/condicional.
    pub last_modified: Option<UnixTime>,
    /// Dica declarada no upload; nunca é autoridade de entrega HTTP.
    pub media_type: Option<MediaType>,
    /// Mapa validado e limitado (`Metadata`, newtype sobre `BTreeMap`).
    pub metadata: Metadata,
}
```

- **Sem `FileId`**: `ObjectPath` é a única identidade pública no código do servidor. O id opaco
  da URL é um token de capability, não uma segunda identidade de domínio.
- `ObjectPath` é newtype opaco: só nasce de `parse` validado; não existe `From<String>`, nem
  `Deref` para `str`. O nome evita colisão com `std::path::Path` e com o `Path` de metadados de
  operação do `router-auy`.
- `ObjectState` tem duas fases: todo `put` nasce em `Quarantined`; `promote` é a única passagem
  para `Ready`. Rejeição/remoção é `delete`; estado de auditoria e motivo do veredito ficam em
  `db-auy`/`log-auy`, não em um terceiro estado escondido.
- `BTreeMap` em `metadata` garante ordem determinística; chaves/valores são validados e limitados
  no limite do contrato. `MediaType` é newtype validado de sintaxe; não decide `Content-Type` de
  resposta.

### 3.2 Backend como porta, `Storage` como serviço

O modelo de módulos do MAIA proíbe regra de negócio no papel mundo. Se `Disk` e `S3` fossem
ambos implementações públicas de `Storage`, cada um teria de repetir validação de path,
quarentena, limite de tamanho, CAS e transição de estado. A separação recomendada é:

```rust
/// Porta de I/O mecânico: chaves físicas, sem regra de quarentena.
pub trait StorageBackend: Send + Sync {
    fn capabilities(&self) -> Capabilities;

    fn put<'a>(
        &'a self,
        key: BackendKey,
        body: Body<'a>,
        opts: BackendPut,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>>;

    fn get<'a>(
        &'a self,
        key: &'a BackendKey,
        range: Option<ByteRange>,
    ) -> BoxFuture<'a, Result<(BackendInfo, BodyStream<'a>), Error>>;

    fn head<'a>(&'a self, key: &'a BackendKey) -> BoxFuture<'a, Result<BackendInfo, Error>>;
    fn delete<'a>(&'a self, key: &'a BackendKey) -> BoxFuture<'a, Result<(), Error>>;
    fn list<'a>(&'a self, query: BackendList) -> ListStream<'a>;

    /// Move/copy a quarentena para ready de forma atômica ou convergente, exigindo o ETag
    /// observado; `observed` divergente falha sem efeito e a promoção idêntica é idempotente.
    fn promote<'a>(
        &'a self,
        from: &'a BackendKey,
        to: &'a BackendKey,
        observed: &'a Etag,
    ) -> BoxFuture<'a, Result<BackendInfo, Error>>;
}
```

`BoxFuture`/`ListStream` seguem o padrão de futuro boxed já usado no `router-auy` (`BodyFuture`),
mantendo a porta compatível com `dyn` para a escolha de runtime (disco ou S3) feita no root.

```rust
#[derive(Clone)]
pub struct Storage { /* Arc<dyn StorageBackend>, StorageLimits */ }

impl Storage {
    pub fn new(backend: Arc<dyn StorageBackend>, limits: StorageLimits) -> Self;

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

    pub fn capabilities(&self) -> Capabilities;
    pub fn limits(&self) -> &StorageLimits;
}
```

- **Uma porta de entrada** (`Storage::new` único construtor; sem `builder`/`from_env` paralelos).
  `Storage::new` não faz I/O: recebe backend já aberto pelo root e limites explícitos.
- `DiskBackend::open(root)` e `S3Backend::connect(config)` são construtores de adaptador no root;
  leitura de `.env` fica no binário/root, nunca na biblioteca.
- `get` é a porta confiável do servidor (scanner inclusive); a checagem "só `Ready`" para
  download público fica na emissão de URL e no handler HTTP. `get` não autoriza por si.
- `list` e `quarantine` recebem `ListOptions` explícito e são streams ordenados
  lexicograficamente por `path`; `quarantine(opts)` é uma projeção sobre o namespace de
  quarentena, não um segundo estado.

**Invariante de layout interno:** o `Storage` mapeia `ObjectPath` para duas áreas físicas
separadas, `quarantine/...` e `ready/...` (ou tags equivalentes no backend). O estado exibido em
`ObjectInfo` deriva da área onde o objeto está; não existe flag mutável duplicando o estado.
Assim `get`/`promote`/`quarantine` não dependem de `db-auy`, e o `db-auy` pode registrar fatos e
auditoria sem ser fonte concorrente de "é servível?". O backend implementa a atomicidade ou
convergência necessária (`put` nunca deixa o novo conteúdo visível em `Ready`; `promote` só
publica depois de copiar/mover por completo e é idempotente).

### 3.3 Opções, limites e precondição

```rust
/// Precondição única de `put`: nunca duas flags simultâneas.
#[non_exhaustive]
pub enum WritePrecondition { Unconditional, CreateOnly, Match(Etag) }

pub struct PutOptions {
    pub media_type: Option<MediaType>,
    pub metadata: Metadata,
    pub max_size: Option<u64>,
    /// `CreateOnly`/`Match` exigem `Capabilities.conditional_write`.
    pub precondition: WritePrecondition,
    pub expected_size: Option<u64>,
    pub expected_digest: Option<Sha256>,
}

pub struct ListOptions {
    pub prefix: Option<ObjectPath>,
    pub start_after: Option<ObjectPath>,
    pub limit: ListLimit,            // validado; máximo 1000
}

pub struct GetOptions {
    /// `None` = completa; `Some` exige `Capabilities.range`.
    pub range: Option<ByteRange>,
}

/// Política obrigatória de `StorageUrls`; sem `Default`, campos privados.
pub struct UrlPolicy {
    /* privados: upload_ttl, download_ttl, max_ttl, public_base */
}
pub struct UrlPolicyParts {
    pub upload_ttl: Ttl, pub download_ttl: Ttl,
    pub max_ttl: Ttl, pub public_base: PublicBaseUrl,
}
impl UrlPolicy {
    pub fn new(parts: UrlPolicyParts) -> Result<Self, Error>;
}
```

- **Explicitismo, sem defaults silenciosos:** `StorageLimits`, `UrlPolicy`, `UrlPolicyParts`,
  `PutOptions`, `UploadOptions`, `ListOptions`, `ListLimit`, `Ttl`, `Capabilities`, `ObjectState`
  e `Metadata` não implementam `Default`. Limites/política nascem de construtores validados;
  `Storage::new(backend, limits)` exige ambos; `PutOptions`/`ListOptions` exigem literal completo
  e `UrlPolicy` só é construída por `UrlPolicy::new(UrlPolicyParts)` (campos privados, E0451).
  Constantes nomeadas são explícitas; nunca preenchem campo omitido nem há fallback de ambiente.
- `max_size` é teto do stream: o wrapper de `put` conta bytes enquanto lê, aborta ao exceder com
  `TooLarge` e deixa o backend sem objeto parcial. `StorageLimits.max_object_size` é obrigatório
  e finito; `max_size` efetivo é `min(opção, limite)` e nunca "ilimitado por omissão".
- `precondition` é escolha única: `Unconditional` sobrescreve explicitamente; `CreateOnly` exige
  path ausente nas duas áreas; `Match(etag)` faz CAS só na quarentena, divergência devolve
  `PreconditionFailed` sem efeito e path só em `Ready` devolve `StateConflict`. Condição não
  `Unconditional` exige `Capabilities.conditional_write`; backend sem suporte devolve
  `UnsupportedCapability`, nunca ignora.
- `expected_size`/`expected_digest` são verificados durante o stream antes de qualquer
  publicação; divergência devolve `IntegrityMismatch` sem objeto parcial.
- `promote(path, observed_etag)` exige o ETag da versão escaneada. Se o arquivo foi trocado por
  outro `put` durante a varredura, o ETag divergiu e a promoção falha com `StateConflict` ou
  `PreconditionFailed`, sem efeito. Promoção repetida com o mesmo ETag é idempotente.
- `delete` é idempotente para objeto ausente? **Decisão recomendada:** sim, `Ok(())`, como S3 e KV;
  `head` continua sendo a consulta de existência. Se a política exigir "não encontrado" em
  auditoria, `delete` retorna `Ok(())` e o fato é registrado no chamador.

### 3.4 URL assinada opaca

Assinar não ofusca: `base64url(payload).hmac` com `p: "avatars/u1.png"` expõe o path a quem tem
a URL (o HMAC prova integridade, não sigilo). O token recomendado é:

```text
token = AEAD.seal(key, aad = "storage.token.v1", claims)
claims = { v: 1, op: Put | Read, p: ObjectPath, exp: UnixTime,
           max_size?: u64, media_type?: MediaType, metadata?: Metadata,
           precondition: Unconditional | CreateOnly, expected_size?: u64,
           expected_digest?: Sha256 }
```

- **Opaque, não legível**: o cliente vê só um token base64url de tamanho limitado; não vê path,
  bucket, backend nem nome de arquivo. `UploadUrl` e `DownloadUrl` são newtypes opacos e
  distintos; `Debug` redige o valor; `into_string()`/`as_str()` é acesso explícito de envio.
  Não existe `From`/`Deref` entre os dois nem construtor a partir de `String`.
- **Vinculado à operação**: `op` faz parte das claims assinadas e é confrontado com o método
  HTTP antes de qualquer I/O. O mesmo endpoint `/_storage/{token}` atende `PUT` (upload) e
  `GET`/`HEAD` (leitura); não existe URL de upload reutilizável para download nem vice-versa.
- **Vinculado ao tempo e ao limite**: `exp` vem do relógio injetado (`WallClock`). `UrlPolicy`
  é obrigatória via `UrlPolicyParts` nomeada e `UrlPolicy::new(parts)` validado (`upload_ttl`/
  `download_ttl <= max_ttl`); sem TTL default nem `Default`. `max_size` do token nunca excede o
  teto do `StorageLimits`. `WallClock` não é `commons_auy::telemetry::Clock`: o primeiro mede
  tempo Unix para expiração; o segundo mede `elapsed_ns` monotônico para spans e não é injetado
  em `Storage` (ver [`04-padroes-e-commons.md`](04-padroes-e-commons.md)).
- **Sem `admin` no token de cliente**: o scanner lê quarentena pela porta `Storage::get` no
  servidor. Se uma operação humana precisar ver quarentena via HTTP, ela é rota autenticada do
  root, não uma claim de capability compartilhável.
- **Sem leitura de ambiente**: a chave de selagem e o relógio vêm do root por injeção; a lib não
  lê `STORAGE_SIGNING_KEY` nem chama `SystemTime::now()`. A descriptografia/validação é testada
  com `WallClock` fixo e `TokenCodec` fake determinístico; o codec AEAD concreto é construído no
  root com chave e RNG do sistema.

O serviço de links fica separado do repositório de bytes, porque exige chave/TTL/base pública:

```rust
#[derive(Clone)]
pub struct StorageUrls { /* Storage + WallClock + TokenCodec + UrlPolicy */ }

impl StorageUrls {
    pub fn new(
        storage: Storage,
        clock: Arc<dyn WallClock>,
        codec: Arc<dyn TokenCodec>,
        policy: UrlPolicy,
    ) -> Self;

    pub fn upload_url(&self, path: ObjectPath, opts: UploadOptions)
        -> Result<UploadUrl, Error>;
    pub async fn download_url(&self, path: &ObjectPath) -> Result<DownloadUrl, Error>;

    /// Abre token de upload: valida AEAD, versão, op=Put, exp, path e limites; não faz I/O.
    pub fn verify_upload(&self, token: &str) -> Result<UploadClaims, Error>;
    /// Abre token de leitura: valida AEAD, versão, op=Read, exp e path; não faz I/O.
    pub fn verify_download(&self, token: &str) -> Result<DownloadClaims, Error>;
}
```

- `upload_url` recebe `UploadOptions` (`UploadPrecondition` = `Unconditional|CreateOnly`, sem
  `Match`) e emite `op = Put`; claims levam path, `max_size`, `media_type`, `metadata`,
  `precondition`, `expected_size`, `expected_digest`, `exp`. É síncrono (só relógio/codec, sem
  I/O); `download_url` é assíncrono e só emite se `head` confirmar `Ready`; o handler HTTP
  recheca `Ready` no `GET`/`HEAD` (o objeto pode ter sido substituído/removido depois).
- `verify_upload`/`verify_download` devolvem claims tipadas distintas (`UploadClaims`/
  `DownloadClaims`), não um `UrlClaims` genérico que o root possa trocar de operação. Claims não
  carregam token/chave; são DTOs somente-leitura. Op errada, expirado, tamanho acima do teto ou
  token acima do limite falham antes de qualquer I/O.
- `TokenCodec` (selar/abrir AEAD) é a terceira costura pública (`seam = fake|swap`), ao lado de
  `StorageBackend` e `WallClock`, e exige ADR no mesmo diff. A porta trabalha com `TokenClaims`
  tipadas e não conhece chave nem RNG: `seal`/`open` devolvem token opaco/claims validadas; a
  implementação concreta (AEAD + nonce do sistema) vive no adaptador/root, e o teste injeta fake
  determinístico. O `TokenCodec` é o único ponto de criptografia; o núcleo nunca importa crate de
  AEAD nem gera aleatoriedade.

### 3.5 Fluxo de quarentena e antivírus

```text
PUT {upload_url}  ──>  valida token (op=Put, exp, path, max_size)
                        ──>  Storage::put  ──>  Quarantined
                                                     │
scanner (servidor) ──> Storage::quarantine(opts) ──> path + etag
                        ──> Storage::get(&path, GetOptions::full()) ──> BodyStream
                        ──> veredito do scanner
Clean      ──> Storage::promote(&path, &etag) ──> Ready
Infected   ──> Storage::delete(&path)          ──> ausente (fato em db/log)
```

Não há `ScanVerdict` no contrato do `storage-auy`: o scanner é uma porta do módulo de mídia/root,
e o storage só conhece bytes, ETag e transições. `promote`/`delete` são a "facilidade" para o
antivírus: leitura em stream do namespace de quarentena, veredito fora, transição atômica e
fencing por ETag. O root conecta o worker ao `Storage` e registra o fato em `db-auy`/`log-auy`.

### 3.6 HTTP e entrega

- Endpoint único no root/router: `PUT|GET|HEAD /_storage/{token}`. O handler chama
  `StorageUrls::verify_upload`/`verify_download` **antes** de qualquer I/O; `PUT` faz stream com
  limite via `Storage::put` e responde o recibo decidido pelo root; `GET`/`HEAD` só aceitam
  `Ready` (rechecado no handler); token inválido/expirado/op errado devolve erro nomeado sem
  detalhe interno. `storage-auy` não abre rota nem emite `Response`/headers.
- **A entrega de conteúdo de usuário é do `router-auy`/root.** O `router-auy` é dono de
  `DetectedType`, `nosniff`, CSP sandbox, `Content-Disposition`, condicional/range e sanitização
  de nome (`untrusted::serve_untrusted_stream`). O `storage-auy` não cria segundo
  emissor de headers nem confia no `media_type` declarado no upload; não existe feature
  `axum-adapter`/router de conveniência nesta crate.
- Em `PUT`, o nome original do cliente não vira `ObjectPath`; o servidor escolhe o path lógico
  (ou a chave é opaca). `Content-Type`/nome do cliente são dados, nunca chave nem header de
  resposta.

### 3.7 Erro

Um `enum Error` público, `#[non_exhaustive]`, `thiserror`, `Send + Sync + 'static`, com `code()`
estável no formato `storage.*` (validado contra `commons_auy::diagnostic::Code` por teste),
`source` encadeado, **sem** path/token/segredo/chave absoluta em `Display`/`Debug`/`hint`. O
`ObjectPath` lógico fica no contexto do chamador/auditoria do root, não no erro; `retryable()`
só é `true` para timeout, seguindo o padrão do projeto.

Variantes mínimas:

| Variante | `code` | Quando |
|---|---|---|
| `InvalidPath` | `storage.invalid_path` | `ObjectPath` inválido ou acima do limite |
| `NotFound` | `storage.not_found` | `head`/`get`/`promote` de path ausente |
| `StateConflict` | `storage.state_conflict` | `promote` fora de quarentena/ETag divergente |
| `PreconditionFailed` | `storage.precondition_failed` | `WritePrecondition::Match` divergiu ou `CreateOnly` colidiu |
| `InvalidRange` | `storage.invalid_range` | `ByteRange` vazio/overflow ou fora do objeto |
| `TooLarge` | `storage.too_large` | stream excedeu `max_size` |
| `IntegrityMismatch` | `storage.integrity_mismatch` | `expected_size`/`expected_digest` divergiu do stream |
| `UnsupportedCapability` | `storage.unsupported` | backend não suporta `WritePrecondition` não `Unconditional`/`range`/`digest`/operação |
| `Io` | `storage.io` | falha de backend, com `source` encadeado e sem path/credencial |
| `Timeout` | `storage.timeout` | deadline de backend; único `retryable = true` |
| `ConfigInvalid` | `storage.config_invalid` | limite/política/base pública inválidos no boot |
| `TokenInvalid` / `TokenExpired` / `WrongOperation` | `storage.token_*` | validação de URL antes do I/O |

`InvalidToken`/`TokenExpired`/`WrongOperation` podem morar no mesmo `Error` ou em um
`AccessError` do adaptador de links; a escolha será fechada no `MODULE.md`. O envelope HTTP/CLI
(`code, message, reproduce, hint, retryable`) é projeção do adaptador, não regra de negócio.

## 4. Encaixe nos padrões do projeto

| Regra | Como a superfície cumpre |
|---|---|
| Contrato sem I/O | `ObjectPath`, `ObjectInfo`, `ObjectState`, `PutOptions`/`WritePrecondition`, `UploadOptions`, `ListOptions`, `Error` e `StorageBackend`/`TokenCodec` são tipos/portas; nenhum framework HTTP ou SDK S3 no contrato |
| Caso de uso puro | validação de path, limite, estado e claims é pura; `Storage` chama portas injetadas; sem `now()`, `rand()`, `std::env` |
| Composition root | backend (disco/S3), relógio, chave de selagem, base URL e limites são construídos no root e injetados; config inválida falha no boot |
| Determinismo | `ObjectPath` canônico, `BTreeMap` para metadata, listagem ordenada; relógio (`WallClock`) e AEAD/nonce (`TokenCodec`) por porta; token não entra em golden |
| Fronteira de confiança | nenhum path/URL livre vindo do cliente; token AEAD vinculado a operação; operação consequente (`promote`/`delete`) com precondição e efeito nomeado |
| Sem ferramenta aberta | backend não é escolhido pelo chamador por request; path é tipo validado, não caminho de filesystem; credencial/chave só no root |
| Ergonomia (E1–E16) | uma entrada (`Storage::new`), um endpoint, uma forma de upload/download; default seguro (quarentena, TTL explícito e limitado, limite finito); erro cedo por newtype/capability; sem `Default` em configuração de segurança |
| Erro | `Error` `#[non_exhaustive]` com `code`/`source`; sem path/token/segredo em `Display`/`Debug`/envelope; `IntegrityMismatch` e `ConfigInvalid` explícitos |
| Costuras | `StorageBackend` (troca disk/S3/memory), `WallClock` (tempo de parede, distinto de `commons_auy::telemetry::Clock`), `TokenCodec` (terceira costura pública `fake|swap`, ADR no mesmo diff); orçamento declarado no `MODULE.md` |
| Commons e instrumentação | `commons-auy` é a única dependência de contrato compartilhado; `operation`/`diagnostic`/`telemetry` no storage, `agent`/`cache`/`semantic` no root/adaptador; `auy_trace!`/`auy_trace_result!` em toda função pública e interna com regra/I/O, alvos `auy-storage`/`auy-storage.internal`, sem subscriber na biblioteca; detalhes em [`04-padroes-e-commons.md`](04-padroes-e-commons.md) |
| Módulo e papéis | `contract` para tipos/portas; casos de uso por verbo; `disk`/`s3`/`memory`/`links` como mundo atrás de feature; extensões opcionais de digestão/at-rest em [`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md) (features off por padrão, sem novas costuras); HTTP fica no `router-auy`/root; provas colocalizadas por comportamento |
| Fronteira com outros módulos | `auth-auy` decide quem pede a URL; `router-auy` entrega conteúdo de usuário; `db-auy` guarda fatos; `log-auy` audita; `storage-auy` não importa nenhum deles |
| Protocolos agênticos | MCP/WebMCP/AG-UI/A2A ficam no adaptador/root; o storage expõe bytes, capabilities e quarentena, sem tipos de protocolo; detalhes em [`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md) |

## 5. Invariantes candidatas para o `MODULE.md`

| Invariante | Regra | Teste | Contraexemplo | Oráculo |
|---|---|---|---|---|
| `storage.path.single_identity` | `ObjectPath` é a única chave; normalizado, sem travessia, sem controle, limite de tamanho | `path_parse_rejects_traversal` | `../segredo`, `/abs`, `a//b`, `a\0b` aceitos | `derived` |
| `storage.put.quarantine` | Todo `put` termina `Quarantined`; nenhum byte novo é servível antes de `promote` | `put_is_never_ready` | `put` deixa objeto em `Ready` ou download de quarentena funciona | `derived` |
| `storage.state.precedence` | `head`/`list` e merge de áreas priorizam quarentena sobre ready e produzem um único item por path, em ordem lexical estrita | `put_exposes_quarantine_precedence_over_ready`, `list_merges_areas_with_quarantine_precedence` | quarentena existente é sombreada por ready ou `list` duplica path | `derived` |
| `storage.promote.observed` | `promote` exige ETag observado; troca concorrente falha sem efeito; retry idêntico é idempotente | `promote_rejects_stale_etag` | arquivo trocado entre `get` e `promote` é promovido | `derived` |
| `storage.quarantine.isolated` | Nenhuma URL de cliente lê `Quarantined`; não existe claim `admin` | `download_rejects_quarantined` | token de leitura comum acessa quarentena | `derived` |
| `storage.token.opaque` | Token é AEAD opaco, vinculado a op/path/exp/limite; método HTTP divergente falha antes de I/O | `token_does_not_leak_path`, `token_operation_mismatch_is_rejected` | token contém path legível ou PUT usa token de GET | `derived` |
| `storage.limits.bounded` | `max_size`, TTL, lista, metadata e token têm teto; excesso não deixa objeto parcial | `oversized_stream_leaves_no_object` | stream de 2 MiB com `max_size=1 KiB` grava objeto | `derived` |
| `storage.capability.explicit` | Backend sem `conditional_write`/`promote` observado/operação devolve `UnsupportedCapability`; `WritePrecondition` chega traduzido e nunca ambíguo | `put_conditional_write_requires_capability`, `promote_unsupported_without_conditional_write` | backend ignora `Match`/`CreateOnly`/ETag e sobrescreve | `derived` |
| `storage.config.explicit` | Limites, política (`UrlPolicy` privada via `UrlPolicyParts`), opções e capabilities sem `Default`; sem fallback de ambiente | UI `defaults_are_not_impl`/`policy_requires_new`/`url_policy_literal_is_private`/`put_options_missing_precondition` | `StorageLimits::default()`/`UrlPolicy::default()`/literal `UrlPolicy` ou `Storage::new(backend)` compila | `derived` |
| `storage.delivery.single_writer` | Headers de entrega de usuário só saem do `router-auy`; storage não usa `media_type` como autoridade | `content_type_from_upload_is_not_response` | upload declara `text/html` e storage responde inline | `derived` |

Cada operação pública e cada invariante acima tem um Contrato de Fronteira `boundary-contract/1`
(`MAIA-manifest/manifesto/04-contrato-e-cli.md` §1.1): `schema`, `unit`, `id`, `claim` normalizada,
`relations`, `oracle`/`oracle_ref`, `adoption`, forma (`form.input/output/deps`), limites
(`requires`, `ensures`, `rejects` com `effect: none`, `invariants`), evidência (`witness`,
`counterexample`, `counterexample_kind`) e julgamento (`ceiling`, `adr`, `revalidate_at`). O
`MODULE.md` nasce com `adoption: critical`, todos os campos obrigatórios (`id`, `token`, `name`,
`owner`, `summary`, `public`, `data`, `commands`, `read_first`, `invariants`), invariantes com
`oracle` e a lista fechada de `public.contracts`; o artefato derivado
`docs/ref/boundary-contracts.jsonl` nasce de `MODULE.md` via `tools/gen_boundaries.py` e é
conferido por `--check`/`repo gen --check`, nunca editado à mão. A lista de operações de
instrumentação obrigatórias (`required_ops`) fica em `tools/check_instrumentation.sh`, não em
`MODULE.md`; fixture `bad`/`good` e teste entram no mesmo diff.

## 6. Decisões adiadas (explícitas)

- **Upload direto para S3/RustFS:** só depois de medir banda; exige capability própria,
  observação/commit ou evento S3, e ADR. Não entra como `Target`/ticket agora.
- **Revogação de URL antes da expiração:** token AEAD é stateless; sem lista de revogação ou
  estado de sessão. TTL curto resolve o caso comum; revogação é requisito novo com ADR.
- **Multipart resumível:** não é requisito inicial; se entrar, vira capacidade declarada e prova
  própria. Range de leitura para `GET`/vídeo é avaliado como adendo web em
  [`01-web.md`](01-web.md) (`GetOptions`, condicional e `Range` de uma faixa).
- **Assinatura de conteúdo/antivírus embutido:** fora do storage; `Scanner` e veredito são
  módulo de mídia/root.
- **Assinatura de `Storage` como trait público aberto:** descartada nesta rodada; o trait aberto
  de baixo nível é `StorageBackend`, e a fachada `Storage` concentra as invariantes.

## 7. Próximo passo

1. Escolhas fechadas para a primeira implementação: nomes `ObjectPath`/`ObjectInfo` mantidos;
   `TokenCodec` é porta pública (terceira costura, ADR no mesmo diff); esta crate **não** expõe
   router nem handler HTTP — `router-auy`/root compõem as rotas e chamam `Storage`/`StorageUrls`.
   A sequência executável, os DoD e as provas de compilação estão em
   [plano de implementação](README.md).
2. Criar o `MODULE.md` com todos os campos obrigatórios (`id`, `token`, `name`, `owner`, `summary`,
 `public`, `data`, `commands`, `read_first`, `invariants`), `adoption: critical` e invariantes
 com `oracle`; gerar `docs/ref/boundary-contracts.jsonl` com os Contratos de Fronteira acima,
 incorporando os padrões, a instrumentação e o `commons-auy` de
 [`04-padroes-e-commons.md`](04-padroes-e-commons.md); declarar as costuras
 `StorageBackend`/`WallClock`/`TokenCodec` e as ADRs da porta de persistência e da terceira
 costura (`docs/adr/`).
3. Scaffold mínimo com `ObjectPath`, `ObjectState`, `ObjectInfo`, `Error` e `StorageBackend` +
   `MemoryBackend` fake; primeiro teste de contrato: `put` → `Quarantined`, `promote` com ETag
   correto → `Ready`, `GET` de quarentena recusado.

## 8. Uso na web e adendos

Contrato HTTP, rota estável do root, streaming de upload/download, `Range`/condicional, cache,
mídia/HTML, segurança de navegador e ajustes propostos à superfície estão em
[`01-web.md`](01-web.md); a superfície atual do router está em
[`02-router-0.3.0.md`](02-router-0.3.0.md); a fronteira de agentes e protocolos está em
[`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md); os padrões de projeto,
instrumentação e `commons-auy` estão em [`04-padroes-e-commons.md`](04-padroes-e-commons.md); e as
extensões opcionais de digestão/otimização/criptografia de assets estão em
[`05-digestao-e-otimizacao-de-assets.md`](05-digestao-e-otimizacao-de-assets.md).
