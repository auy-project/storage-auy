# Etapa 6 — integração web e projeção agêntica

**Status: rascunho.** plano de implementação; não é contrato. Depende das etapas 3–5. O `storage-auy`
**não** expõe router/handler HTTP: esta etapa fecha o contrato de uso no root/`router-auy` e a
projeção agêntica, com testes de contrato no storage e aceite no root/`_fire-test`.

As features opcionais da etapa 5 não mudam esta borda: com `digest-*`/`encrypt-at-rest`
desligadas o fluxo abaixo é o mesmo; com elas ligadas, o root enfileira/executa o `DigestWorker`
(fora do request), escolhe a variante derivada na rota/projeção e continua sendo o dono de fila,
lease, scanner, confirmação e headers. O `storage-auy` não ganha rota nem handler HTTP por causa
de digestão/criptografia. `DigestOutcome.presentation` é metadado puro: o root/template monta
`<picture>`/`srcset`/`sizes`/`width`/`height`, `<video>`/`<track>`, tabela responsiva e HTML
estático; nenhum HTML/`fetchpriority`/LCP/`alt`/`sizes` é decidido no storage/worker.

## 1. Fronteira de responsabilidade

| Papel | Dono | Não faz |
|---|---|---|
| `storage-auy` | tipos/portas, `Storage`, `StorageUrls`, tokens/claims, backends, streams, bytes/metadados | rota, `Response`, `IntoResponse`, `Content-Type` final, `nosniff`/CSP, `Cache-Control`, CORS, auth, confirmação humana, tool MCP |
| `router-auy 0.3.0` | rota tipada, `CsrfRoute::Capability`, `Ctx::body_stream` com `Budget`, condicional/range (`evaluate_conditional_representation`/`evaluate_range`), `Untrusted`/`serve_untrusted_stream`, headers de entrega | decidir quarentena/estado, ler token como autorização global, abrir path livre |
| root/composition | composition root, backend/conexão, chave/codec, relógio, `StorageLimits`/`UrlPolicy`, rotas `/media` e `/_storage`, auth/CSRF, rate limit/quota, scanner/worker, DB/log/auditoria, Caddy/edge, adapter agêntico | duplicar validação de path/token ou estado no handler |

- `storage-auy` não importa `router-auy`/`axum`/`commons_auy::agent`/`cache`/`semantic`; o root
  importa `router-auy 0.3.0` e o storage, e projeta headers/erros/estado.
- O `media_type` declarado no upload é dica de claims/metadado, nunca autoridade de resposta;
  `router_auy::untrusted::DetectedType::from_bytes` decide a allowlist e o `Content-Type` seguro.

## 2. Fluxo `PUT /_storage/{token}` (capability de upload)

1. **Admissão:** rota com `CsrfRoute::Capability` (sem cookie como autoridade); limite de corpo
   no edge/preflight (`Content-Length` cedo quando presente, `Budget`/`DefaultBodyLimit` no
   router) e TTL do token curto; `verify_upload(token)` **antes** de tocar no corpo (falha de
   token/op/exp/limite não faz I/O no storage).
2. **Claims:** `UploadClaims` fornecem `path` (nunca vem do cliente), `max_size` efetivo,
   `media_type`/`metadata`/`precondition`/`expected_size`/`expected_digest`. O root revalida
   contra `StorageLimits` e monta `PutOptions` com `WritePrecondition` mapeada de
   `UploadPrecondition`; `Match(Etag)` não existe em capability URL; substituição autenticada
   é rota separada do root.
3. **Stream:** `Ctx::body_stream()` (teto `Budget`, erros de frame) vira `Body::from_stream`;
   `Storage::put` limita `max_size` de novo, conta/hasheia e commita só no EOF; excesso/cancelamento
   não deixa parcial. Não usar `bytes()`/`collect()` para arquivo grande.
4. **Resposta:** status de aceite (`201`/`204` conforme contrato do root, não da biblioteca) com
   recibo mínimo (estado `Quarantined`, `etag`, `size`, `digest?`, sem path/bucket/credencial);
   `Cache-Control: no-store`, sem token no corpo/log; erro de token/op/exp/limite responde 404/400
   genérico sem oráculo; `TooLarge` → 413; `PreconditionFailed` → 412; `IntegrityMismatch` →
   400/422; `UnsupportedCapability` → 501/409 conforme política; `Io`/`Timeout` → 5xx sanitizado.
5. **Pós-upload:** scanner lê `Storage::quarantine(opts)` + `Storage::get(..., GetOptions::full())`,
   decide fora do storage e chama `Storage::promote(&path, &observed_etag)` ou `Storage::delete`;
   `promote`/`delete` são rotas administrativas/worker autenticadas, nunca tools livres do agente.

## 3. Fluxo `GET/HEAD /_storage/{token}` (capability de leitura)

1. `verify_download(token)` antes de I/O; `Storage::head(path)`; se `NotFound` ou
   `state != Ready` → 404 genérico (quarentena não revela existência). A rechecagem de `Ready`
   aqui cobre a corrida entre `download_url` e o request.
2. Condicional: `evaluate_conditional_representation(ctx.method(), ctx.headers(),
   meta.etag(), meta.last_modified())` → `304`/`412`/`Proceed`; `If-None-Match: *` só quando a
   existência já foi confirmada; `ETag` forte é o da representação completa (nunca do range).
3. Range: `evaluate_range(ctx.headers(), meta.etag(), meta.length())` →
   `416`/`206`/`200`; uma única faixa; multi-faixa/`If-Range` divergente cai para `200` completo;
   `GetOptions { range }` só é aberto depois da decisão; backend sem `range` →
   `UnsupportedCapability`, nunca `206` falso. `HEAD` não abre stream nem lê payload.
4. `Storage::get(path, opts)` entrega `BodyStream`; `serve_untrusted_stream` responde `200` sem
   buffer; para `206`/`304`/`416` o root monta a resposta com `Untrusted`/`headers()`/
   `apply_headers()` e o stream do intervalo. `Repr-Digest` só sai se `ObjectInfo.digest` existir;
   nunca recalcular lendo o objeto inteiro por request. `Content-Type`/`nosniff`/CSP
   `default-src 'none'; sandbox`/`Content-Disposition` explícita/`nosniff` vêm do `Untrusted`.
5. Headers: capability URL é `Cache-Control: no-store`; `Referrer-Policy: no-referrer`;
   `Cache-Control` público/immutable só para rota estável versionada (não para `/_storage/token`);
   CORS allowlist explícita (`Vary: Origin`, sem `*` com credenciais); `Vary`/`Accept-Ranges`/
   `Content-Range`/`ETag`/`Repr-Digest` coerentes com a resposta; nenhum header/valor livre do
   cliente. Por padrão não negociar por `Accept` (variante em URL estável); se houver negociação
   AVIF/WebP/Opus, `Vary: Accept` obrigatório e testado com cache. Headers de segurança
   (`nosniff`/CSP/`Referrer-Policy`/CORP) preservados em `200/206/304/416`; `HEAD` e `304` sem
   corpo; `416` com `Content-Range: bytes */size`. Com `EncryptedBackend`, `Content-Length`/range
   usam o tamanho plaintext autenticado; sem ele, não fingir length/range. HTML estático derivado
   tem CSP por classe testada em navegador (`default-src 'none'`, `script-src 'none'`,
   `form-action 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`, `sandbox`; `style-src`
   hash/`'self'`), `title`/`lang`/alt/ordem de leitura do conteúdo ou `unverified`.
6. Erros: envelope sanitizado (`code`/mensagem estável; sem `reproduce`/`hint`/path/token/backend
   message no HTTP público); `no-store` em erro/redirect; logs de acesso redigem
   `/_storage/{token}` no root e no Caddy; token nunca em span/RUM/erro.

## 4. Rota estável de mídia e edge

- `/media/{id}/{variant}` (root): autenticação por request, lookup DB/tenant, autorização e
  decisão de entrega; HTML/render tem URL cacheável e estável; devolve `302`/`307` para URL
  assinada curta ou faz proxy do stream (política do root); `Location` não é logado; nunca expõe
  `ObjectPath`/bucket/backend; `takedown`/purge/CDN são operados no root/`db-auy`/`log-auy`.
- Caddy/edge: HTTPS obrigatório, HSTS de 2 anos com `includeSubDomains`/preload somente após
  testar subdomínios; HTTP/2/HTTP/3; `Referrer-Policy: no-referrer` para `/_storage/*`; limites de
  corpo/timeout/rate limit como primeira barreira; **nenhum** `file_server` apontando para a raiz
  do storage; logs de acesso redigem/omitem token; `usercontent.<domínio>` sem cookie de sessão,
  com CORP/CSP corretas; compressão não cega a `Content-Length`/range; `Server-Timing`/RUM não
  registram token/path.

## 5. Projeção agêntica (root)

- Operações fechadas no root (nomes ilustrativos de [`03-agentes-e-protocolos.md`](03-agentes-e-protocolos.md)):
  `media.request_upload`, `media.get_status`, `media.request_download`, `media.delete`
  (consequente, `dry-run` + confirmação humana + ledger), `media.promote` (worker, fora do modelo).
  O modelo **não** recebe `ObjectPath`/bucket/backend/URL livre/credencial/header livre;
  `list_bucket`, `delete_any`, `scan_verdict` não existem como tool; listagem é paginada e
  limitada (`ListOptions`), sem bytes no protocolo de tool.
- `request_upload` devolve URL capability opaca de TTL curto + metadados de uso (`method`,
  `expires_at`, `max_size`, `reference`); `get_status` usa `Storage::head` + registro do root, sem
  bytes; `request_download` só emite URL/rota para `Ready`; `delete` é consequente e confirmado;
  `ObjectPath` é resolvido pelo servidor a partir da referência autorizada.
- MCP/WebMCP/AG-UI/A2A vivem no adapter/root com `commons_auy::agent`/`operation`/`diagnostic`;
  storage só expõe primitivos e spans `storage.*`; prompt/nome/metadata/conteúdo são dados não
  confiáveis, nunca instrução, path, URL ou autorização; `ConfirmationDecision` é dado, não
  autorização; token não entra em prompt/log/HTML cacheável; `Debug` de URL/claims é redigido.
- **Digestão opcional:** operações fechadas do root (`media.request_digest`,
  `media.get_digest_status` ilustrativos) aceitam só receita/opções declaradas, nunca binário,
  argumento, URL, provider ou `ObjectPath` livre. `DigestWorker::plan` é read-only; `execute` é
  consequente: root aplica auth/quota/lease/retry/auditoria e confirmação humana para provider
  pago/rede/trabalho expensivo; derivado segue `Quarantined` → scanner → `promote` observado.
  Se root/worker forem processos separados, schema protobuf (se usado) fica na fronteira do
  root, versionado/limitado/redigido; storage não importa proto/HTML/agent.
- `CacheClass::NoStore` para capability URL é decidido no root/router; storage não emite
  `Cache-Control`; `SemanticNode` e status são projeção do root.

## 6. Testes e aceite

**No storage (esta crate):** `tests/claims_contract.rs` prova que `UploadClaims` carrega todos os
campos necessários a `PutOptions` (path, `max_size` efetivo, metadata, media, `precondition`,
`expected_*`), `DownloadClaims` só path/exp, `verify_upload`/`verify_download` não chamam storage,
`download_url` só `Ready`, e `Error` não vaza token/path; já coberto na etapa 3, repetido aqui como
contrato de borda. `tests/range_contract.rs` cobre `ByteRange` half-open x `evaluate_range` do
router (conversão no root, sem dependência do storage em router).

**No root/`_fire-test` (repositório consumidor; executar quando integrado):**

1. `PUT` sem `Origin`/com `Origin` conforme política; token de upload não serve `GET/HEAD`;
   token expirado/op errada falha antes de I/O; corpo oversize/cancelado não deixa parcial.
2. `GET/HEAD/Range/If-None-Match/If-Range/If-Match` com 200/206/304/412/416; `HEAD`/304 sem corpo;
   `Content-Range`/`Repr-Digest`/`ETag` corretos; `Range` não bufferiza.
3. Quarentena/ausente responde 404 genérico; `download_url` de quarentena não emite; scanner
   promove com ETag observado e rejeita troca concorrente.
4. Logs/spans/erros/RUM/HTML sem token/path absoluto/credencial; Caddy sem `file_server` na raiz;
   headers `no-store`/`no-referrer`/CSP `sandbox`/`nosniff`/`Content-Disposition` presentes.
5. Adapter MCP simulado só expõe operações fechadas e resource link; `request_upload` não devolve
   `ObjectPath`/bucket/credencial; `delete` exige confirmação; `status` não lê bytes.
6. `cargo test`/`cargo clippy` do root e cenário `_fire-test` registrados em `docs/evidence`
   do root/fire-test; qualquer item não executado é `not_run` (não substitui gate do storage).
7. Consumo de `PresentationMetadata`: `<picture>` com AVIF/WebP + `srcset`/`sizes`/`width`/
   `height`, `fetchpriority="high"` só no LCP e nunca com `loading="lazy"`; `<video width height
   controls poster>` com `<track kind="captions" srclang label>`; `<audio loading="lazy"
   controls>`; tabela com `role="region"`/`aria-labelledby`/`tabindex="0"` e cabeçalhos;
   código sem JS, com contraste/rolagem testados. HTML derivado recebe CSP por classe e
   headers de segurança em `200/206/304/416`; `Vary: Accept` só se houver negociação; nenhum
   HTML/`sizes`/`alt`/LCP é gerado pelo storage/worker.
8. Se `digest` estiver ligado: job fora do request, `plan` read-only, `execute` com
   auth/quota/auditoria/confirmação quando provider pago/rede, resultado em quarentena e
   `promote` observado; sem binário/URL/provider/`ObjectPath` livre no protocolo de tool;
   protobuf (se root/worker separados) só na fronteira do root, com limites/redação testados.

## 7. DoD da etapa 6

1. Contrato de integração revisado contra o código real do `router-auy 0.3.0` (`policy.rs`,
   `untrusted.rs`, `context.rs`, `response.rs`, `CsrfRoute`/`Budget`) — citar paths/linhas no
   relatório; nenhuma cópia de `Response`/header no storage.
2. `tests/claims_contract.rs`/`range_contract.rs` verdes; `./tools/verify.sh` verde duas vezes;
   `cargo test --no-default-features --locked`/`cargo test --all-features --locked` verdes;
   `check_instrumentation.sh` sem ops HTTP no storage; `cargo public-api`/`docs/ref/api.txt` sem
   superfície HTTP (o storage continua sem router/handler).
3. Lista de aceite do root/`_fire-test` entregue com status `Ran|Skipped|Planned|Manual`; se o
   root ainda não consome a versão, `Planned`/`not_run` explícito e bloqueio de publicação até o
   aceite mínimo (PUT/GET/HEAD/range/quarentena/redação) ser executado.
4. **Teste de remoção:** desligar a rechecagem `Ready` no handler faz `download_rejects_quarantined`
   do root falhar; desligar `verify_*` antes do I/O faz o teste de token inválido tocar storage
   (deve falhar); desligar a redação de logs/headers falha o teste de vazamento. Reverter.
